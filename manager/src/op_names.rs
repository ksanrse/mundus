//! The operation names the Manager sends, checked against the kernel's
//! registry.
//!
//! The Manager talks to the Engine over `/v1/rpc`; the runtime answers some
//! operations itself and forwards the rest to the kernel verbatim, where an
//! unknown name is a deserialization error. A drifted name therefore fails at
//! runtime, quietly, behind the poller's keep-the-previous-answer fallback.
//! This test reads the names out of the call sites — the route table in
//! `data.rs`, the command map in `bridge.rs`, the poller in `engine.rs` — so
//! a call site is checked the moment it is written.
//!
//! The registry side is read out of the kernel source that defines the table
//! rather than imported from the kernel crate: the kernel pins
//! `ed25519-dalek =3.0.0-rc.0` while the Manager's NSH stack resolves `^3`,
//! and one build graph cannot hold both, so a crate dependency does not
//! resolve. Reading the table from its source checks the same lines the
//! kernel's own router test checks; a move of that file fails this crate's
//! build, and an empty parse fails the sentinels below.

/// Operations the Engine answers itself in the runtime's own dispatch
/// (runtime/src/ws_server/dispatch_standard.rs), never forwarded to the
/// kernel. That router is not visible from this crate, so the list is kept
/// here by hand; a name that is neither here nor in the kernel registry
/// fails the test below.
const ENGINE_LOCAL: &[&str] = &[
    "connectors.auth.check",
    "connectors.auth.oauth.begin",
    "connectors.auth.oauth.cancel",
    "connectors.auth.oauth.complete",
    "connectors.auth.set",
    "connectors.auth.status",
    "engine.autostart.get",
    "engine.autostart.set",
    "engine.settings.get",
    "engine.settings.set",
    "import.obsidian.cancel",
    "import.obsidian.run",
    "import.obsidian.scan",
    "import.obsidian.status",
    "import.obsidian.vaults",
    "manager.data.clean",
    "manager.data.storage",
    "manager.db_backups.create",
    "manager.db_backups.list",
    "manager.db_backups.restore",
    "updater.apply",
    "updater.check",
    "updater.download",
    "updater.install",
    "updater.skip",
    "updater.status",
];

const KERNEL_REQUEST_RS: &str =
    include_str!("../../core/crates/kernel/src/service/definitions/request/names.rs");

/// Every `"..."` literal in `source` as (start, end, content); escapes are
/// skipped so a quote inside a string does not end it early.
fn literals(source: &str) -> Vec<(usize, usize, &str)> {
    let bytes = source.as_bytes();
    let mut found = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'"' {
            let start = index + 1;
            let mut cursor = start;
            while cursor < bytes.len() && bytes[cursor] != b'"' {
                cursor += if bytes[cursor] == b'\\' { 2 } else { 1 };
            }
            if cursor < bytes.len() {
                found.push((index, cursor + 1, &source[start..cursor]));
                index = cursor + 1;
                continue;
            }
        }
        index += 1;
    }
    found
}

/// The text with all whitespace removed, so a call split over lines reads the
/// same as one on a single line.
fn squashed(text: &str) -> String {
    text.chars().filter(|c| !c.is_whitespace()).collect()
}

/// The kernel's operation table, parsed out of the `OPERATION_NAMES` slice
/// literal in the request definitions.
fn kernel_registry() -> Vec<String> {
    let declared = KERNEL_REQUEST_RS
        .find("const OPERATION_NAMES")
        .expect("the kernel request definitions declare their operation table");
    let table = &KERNEL_REQUEST_RS[declared..];
    let open = table.find("= &[").expect("the table is a slice literal");
    let close = table[open..].find("];").expect("the table literal closes");
    literals(&table[open..open + close])
        .into_iter()
        .map(|(_, _, content)| content.to_owned())
        .collect()
}

/// Operations sent as `.rpc("op", json!(..))` — the poller in `engine.rs`.
fn rpc_ops(source: &str) -> Vec<String> {
    literals(source)
        .iter()
        .filter(|(start, _, _)| source[..*start].trim_end().ends_with(".rpc("))
        .map(|(_, _, content)| (*content).to_owned())
        .collect()
}

/// Operations sent as `("key", "op", json!(..))` — the route table in
/// `data.rs` and the loader calls in `bridge.rs`. The operation is the second
/// literal of the pair; the pair must sit right before a `json!` argument to
/// count as a call.
fn call_ops(source: &str) -> Vec<String> {
    let found = literals(source);
    let mut ops = Vec::new();
    for pair in found.windows(2) {
        let between = squashed(&source[pair[0].1..pair[1].0]);
        let after = squashed(&source[pair[1].1..]);
        if between == "," && after.starts_with(",json!") {
            ops.push(pair[1].2.to_owned());
        }
    }
    ops
}

#[test]
fn every_operation_the_manager_sends_is_in_the_registry() {
    let registry = kernel_registry();
    for sentinel in ["sync.snapshot", "objects.list", "types.list"] {
        assert!(
            registry.iter().any(|op| op == sentinel),
            "kernel registry parse missed {sentinel:?}; update the parser"
        );
    }

    let poller = rpc_ops(include_str!("engine.rs"));
    let table = call_ops(include_str!("data.rs"));
    let commands = call_ops(include_str!("bridge.rs"));

    // Sentinels: if a call-site shape stops matching, extraction goes quiet
    // and the test must fail rather than pass vacuously.
    for (name, ops, sentinel) in [
        ("engine.rs .rpc( calls", &poller, "updater.status"),
        ("data.rs route table", &table, "manager.data.storage"),
        ("bridge.rs loader calls", &commands, "engine.settings.set"),
        ("bridge.rs loader calls", &commands, "sync.policy.set"),
        ("bridge.rs loader calls", &commands, "devices.disable"),
        ("data.rs route table", &table, "sync.policy.get"),
        ("data.rs route table", &table, "devices.snapshot"),
    ] {
        assert!(
            ops.iter().any(|op| op == sentinel),
            "{name} no longer extracted (missing {sentinel:?}); update the scanner"
        );
    }

    let sent = [poller, table, commands].concat();
    let drifted: Vec<&String> = sent
        .iter()
        .filter(|op| !registry.contains(op) && !ENGINE_LOCAL.contains(&op.as_str()))
        .collect();
    assert!(
        drifted.is_empty(),
        "operations the Manager sends that the kernel registry does not know: {drifted:?}"
    );
}

/// The node management call never goes to the Engine — the bridge dispatches
/// it to the local node's control API client — so it is not part of the
/// registry check above. The wiring is checked here instead: a renamed
/// command or a dropped dispatch fails the build, the same way a drifted
/// Engine op name does.
#[test]
fn the_node_status_command_reaches_the_node_client() {
    let bridge = include_str!("bridge.rs");
    assert!(
        bridge.contains("\"node.status\""),
        "bridge.rs no longer dispatches the node.status command"
    );
    assert!(
        bridge.contains("node::ask_status"),
        "bridge.rs no longer routes node.status to the node client"
    );
}

/// The remaining remote management commands (mgmt-ops contract v2) are wired
/// the same way: the bridge dispatches the node module's own command list to
/// the node client, and every listed command is mapped to a client method in
/// `node/ops.rs`. The list is parsed out of the source, so a command added to
/// it is checked the moment it is written.
#[test]
fn the_node_management_commands_reach_the_node_client() {
    let bridge = include_str!("bridge.rs");
    let ops = include_str!("node/ops.rs");
    assert!(
        bridge.contains("node::ask"),
        "bridge.rs no longer routes node management commands to the node client"
    );
    assert!(
        bridge.contains("node::COMMANDS"),
        "bridge.rs no longer dispatches the node module's command list"
    );

    let declared = ops
        .find("pub const COMMANDS")
        .expect("node/ops.rs declares the command list");
    let table = &ops[declared..];
    let open = table.find("= &[").expect("COMMANDS is a slice literal");
    let close = table[open..].find("];").expect("the list literal closes");
    let commands: Vec<&str> = literals(&table[open..open + close])
        .into_iter()
        .map(|(_, _, content)| content)
        .collect();
    // Sentinel: an empty or short parse must fail, not pass vacuously.
    assert!(
        commands.len() >= 12,
        "the COMMANDS parse missed entries: {commands:?}"
    );
    for command in commands {
        assert!(
            ops.contains(&format!("\"{command}\" =>")),
            "node/ops.rs lists {command} in COMMANDS but run() maps it to no client method"
        );
    }
}

/// The connector runtime commands (connectors.list / install / run, the
/// /v1/connectors routes of PR #385) are wired the same way as the node
/// management ones: the bridge dispatches the module's own command list to
/// the node client, and every listed command is mapped to a client method in
/// `connectors.rs`. The list is parsed out of the source, so a command added
/// to it is checked the moment it is written.
#[test]
fn the_connector_commands_reach_the_node_client() {
    let bridge = include_str!("bridge.rs");
    let connectors = include_str!("connectors.rs");
    assert!(
        bridge.contains("connectors::ask"),
        "bridge.rs no longer routes connector commands to the connectors module"
    );
    assert!(
        bridge.contains("connectors::COMMANDS"),
        "bridge.rs no longer dispatches the connectors module's command list"
    );

    let declared = connectors
        .find("pub const COMMANDS")
        .expect("connectors.rs declares the command list");
    let table = &connectors[declared..];
    let open = table.find("= &[").expect("COMMANDS is a slice literal");
    let close = table[open..].find("];").expect("the list literal closes");
    let commands: Vec<&str> = literals(&table[open..open + close])
        .into_iter()
        .map(|(_, _, content)| content)
        .collect();
    // Sentinel: an empty or short parse must fail, not pass vacuously.
    assert!(
        commands.len() >= 3,
        "the COMMANDS parse missed entries: {commands:?}"
    );
    for command in commands {
        assert!(
            connectors.contains(&format!("\"{command}\" =>")),
            "connectors.rs lists {command} in COMMANDS but run() maps it to no client method"
        );
    }
}

#[test]
fn the_obsidian_import_commands_reach_the_obsidian_module() {
    let bridge = include_str!("bridge.rs");
    let obsidian = include_str!("obsidian_import.rs");
    assert!(
        bridge.contains("obsidian_import::ask"),
        "bridge.rs no longer routes obsidian commands"
    );
    assert!(
        bridge.contains("obsidian_import::COMMANDS"),
        "bridge.rs no longer dispatches obsidian_import::COMMANDS"
    );
    let declared = obsidian
        .find("pub const COMMANDS")
        .expect("obsidian_import.rs declares COMMANDS");
    let table = &obsidian[declared..];
    let open = table.find("= &[").expect("COMMANDS is a slice literal");
    let close = table[open..].find("];").expect("COMMANDS closes");
    let commands: Vec<&str> = literals(&table[open..open + close])
        .into_iter()
        .map(|(_, _, content)| content)
        .collect();
    assert!(
        commands.len() >= 6,
        "obsidian COMMANDS parse missed entries"
    );
    for command in commands {
        assert!(
            obsidian.contains(&format!("\"{command}\" =>")),
            "obsidian_import.rs lists {command} in COMMANDS without handling it"
        );
    }
}
