//! End-to-end remote connector execution: two fully paired node hosts over
//! iroh loopback, the origin asking the TARGET to run a connector by
//! id+version of a package installed on the target beforehand. The result
//! returns to the origin; every refusal in the fail-closed matrix is
//! exercised against the real QuickJS-backed runtime.
//!
//! The remote DATA-INPUT contract (v2) lives in `remote_connector_input.rs`;
//! the shared paired-node harness lives in `remote_shared/`.

mod remote_shared;

use remote_shared::{
    pair, preinstall_official_package, write_fixture_package, TestNode, ECHO_SOURCE, NOSY_SOURCE,
};
use serde_json::json;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn remote_run_executes_on_the_paired_target_and_repeats() {
    let node_a = TestNode::open("device-a").await;
    let node_b = TestNode::open("device-b").await;
    // The fixture is installed on the TARGET only, beforehand — the local
    // install is the approval act.
    let package = write_fixture_package(&node_b, "echo", "0.1.0", ECHO_SOURCE, &["time.running"]);
    node_b.runtime.install(&package).expect("install echo on B");
    pair(&node_a, &node_b).await;

    let run = |version: &str| json!({ "connector_id": "echo", "connector_version": version });
    let first = node_a
        .node_op(&node_b, "connectors.run", run("0.1.0"))
        .await;
    assert_eq!(first["ok"], json!(true), "{first}");
    // The result payload is the connector's own main() output, produced on
    // the target: the input echoes back and the SDK call round-tripped
    // through the TARGET's kernel host.
    assert_eq!(first["payload"]["echo"], json!(null), "{first}");
    assert!(
        first["payload"].get("running").is_some(),
        "the SDK call must round-trip on the target: {first}"
    );
    // The origin never had the package installed — execution happened on
    // the target, not locally.
    assert_eq!(node_a.runtime.list()["connectors"], json!([]));

    // A repeat run works (fresh request id, fresh VM).
    let second = node_a
        .node_op(&node_b, "connectors.run", run("0.1.0"))
        .await;
    assert_eq!(second["ok"], json!(true), "{second}");
    assert!(second["payload"].get("running").is_some(), "{second}");

    node_a.shutdown().await;
    node_b.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn remote_run_refusals_fail_closed() {
    let node_a = TestNode::open("device-a").await;
    let node_b = TestNode::open("device-b").await;
    let stranger = TestNode::open("device-c").await;
    // echo is installed on BOTH nodes (a valid, self-consistent package on
    // the origin changes nothing about the target's trust decision);
    // origin-only exists ONLY on the origin; nosy is installed on the
    // target with an undeclared permission inside.
    let echo_a = write_fixture_package(&node_a, "echo", "0.1.0", ECHO_SOURCE, &["time.running"]);
    node_a.runtime.install(&echo_a).expect("install echo on A");
    let echo_b = write_fixture_package(&node_b, "echo", "0.1.0", ECHO_SOURCE, &["time.running"]);
    node_b.runtime.install(&echo_b).expect("install echo on B");
    let origin_only = write_fixture_package(
        &node_a,
        "origin-only",
        "0.1.0",
        ECHO_SOURCE,
        &["time.running"],
    );
    node_a
        .runtime
        .install(&origin_only)
        .expect("install origin-only on A");
    let nosy_b = write_fixture_package(&node_b, "nosy", "0.1.0", NOSY_SOURCE, &[]);
    node_b.runtime.install(&nosy_b).expect("install nosy on B");
    pair(&node_a, &node_b).await;
    stranger.start_sync().await;

    let run = |id: &str, version: &str| json!({ "connector_id": id, "connector_version": version });

    // Version mismatch: the target refuses rather than running what happens
    // to be installed.
    let mismatch = node_a
        .node_op(&node_b, "connectors.run", run("echo", "9.9.9"))
        .await;
    assert_eq!(mismatch["ok"], json!(false), "{mismatch}");
    assert_eq!(mismatch["error"], json!("target_error"), "{mismatch}");
    assert!(
        mismatch["message"]
            .as_str()
            .is_some_and(|message| message.contains("version mismatch")),
        "the refusal detail must reach the origin: {mismatch}"
    );

    // The security negative test: a package with a CORRECT self-consistent
    // hash that the target never installed is refused — a self-declared
    // hash is integrity, not authorization — and nothing on either node
    // changes.
    let target_list_before = node_b.runtime.list();
    let unknown = node_a
        .node_op(&node_b, "connectors.run", run("origin-only", "0.1.0"))
        .await;
    assert_eq!(unknown["ok"], json!(false), "{unknown}");
    assert!(
        unknown["message"]
            .as_str()
            .is_some_and(|message| message.contains("not installed")),
        "the refusal detail must reach the origin: {unknown}"
    );
    assert_eq!(
        node_b.runtime.list(),
        target_list_before,
        "a refused run must not touch the target's installs"
    );
    assert!(
        node_a.runtime.list()["connectors"]
            .as_array()
            .is_some_and(|list| list.iter().any(|c| c["id"] == json!("origin-only"))),
        "the origin's own install must be untouched"
    );

    // Undeclared permission: refused before the SDK call reaches the host.
    let nosy = node_a
        .node_op(&node_b, "connectors.run", run("nosy", "0.1.0"))
        .await;
    assert_eq!(nosy["ok"], json!(false), "{nosy}");
    assert!(
        nosy["message"]
            .as_str()
            .is_some_and(|message| message.contains("has not declared permission")),
        "the refusal detail must reach the origin: {nosy}"
    );

    // A stranger target fails closed at the origin precheck.
    let stranger_result = node_a
        .node_op(&stranger, "connectors.run", run("echo", "0.1.0"))
        .await;
    assert_eq!(stranger_result["ok"], json!(false), "{stranger_result}");
    assert_eq!(
        stranger_result["error"],
        json!("peer_offline"),
        "{stranger_result}"
    );

    // Parameters outside the operation matrix are refused origin-side.
    let bad_params = node_a
        .node_op(&node_b, "connectors.run", json!({ "connector_id": "echo" }))
        .await;
    assert_eq!(bad_params["ok"], json!(false), "{bad_params}");
    assert_eq!(bad_params["error"], json!("bad_request"), "{bad_params}");

    // Tampered local package on the target: refused at run time (done last
    // because it breaks echo on the target).
    let installed_entry = node_b
        .data_dir()
        .join("connectors")
        .join("echo")
        .join("entry.js");
    let mut bytes = std::fs::read(&installed_entry).expect("installed entry");
    bytes.extend_from_slice(b"// tampered\n");
    std::fs::write(&installed_entry, bytes).expect("tamper entry");
    let tampered = node_a
        .node_op(&node_b, "connectors.run", run("echo", "0.1.0"))
        .await;
    assert_eq!(tampered["ok"], json!(false), "{tampered}");
    assert!(
        tampered["message"]
            .as_str()
            .is_some_and(|message| message.contains("integrity mismatch")),
        "the refusal detail must reach the origin: {tampered}"
    );

    node_a.shutdown().await;
    node_b.shutdown().await;
    stranger.shutdown().await;
}

/// The activation path for bundled-official packages: a FRESH target node
/// has the official package pre-installed at bring-up (before sync starts),
/// and the origin activates it remotely by id+version only — no code bytes,
/// no paths over P2P. Unknown id and version mismatch are refused on the
/// same fresh target.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn remote_activate_of_preinstalled_official_package_on_fresh_target() {
    let node_a = TestNode::open("device-a").await;
    let node_b = TestNode::open("device-b").await;

    // Bring-up pre-install on the fresh target, before sync starts.
    let installed = preinstall_official_package(&node_b).expect("pre-install official package");
    assert_eq!(installed["id"], json!("hello"));
    assert_eq!(installed["version"], json!("0.1.0"));
    pair(&node_a, &node_b).await;

    // Activate remotely by id+version only; the result is the connector's
    // own main() output produced on the target, with the SDK call
    // round-tripping through the TARGET's kernel host.
    let activated = node_a
        .node_op(
            &node_b,
            "connectors.run",
            json!({ "connector_id": "hello", "connector_version": "0.1.0" }),
        )
        .await;
    assert_eq!(activated["ok"], json!(true), "{activated}");
    assert_eq!(
        activated["payload"]["hello"],
        json!("mundus"),
        "{activated}"
    );
    assert!(
        activated["payload"].get("running").is_some(),
        "the SDK call must round-trip on the target: {activated}"
    );
    // The origin never had the package — activation executed on the target.
    assert_eq!(node_a.runtime.list()["connectors"], json!([]));

    // Unknown id on the fresh target is refused.
    let unknown = node_a
        .node_op(
            &node_b,
            "connectors.run",
            json!({ "connector_id": "no-such-package", "connector_version": "0.1.0" }),
        )
        .await;
    assert_eq!(unknown["ok"], json!(false), "{unknown}");
    assert!(
        unknown["message"]
            .as_str()
            .is_some_and(|message| message.contains("not installed")),
        "the refusal detail must reach the origin: {unknown}"
    );

    // Version mismatch on the fresh target is refused.
    let mismatch = node_a
        .node_op(
            &node_b,
            "connectors.run",
            json!({ "connector_id": "hello", "connector_version": "9.9.9" }),
        )
        .await;
    assert_eq!(mismatch["ok"], json!(false), "{mismatch}");
    assert!(
        mismatch["message"]
            .as_str()
            .is_some_and(|message| message.contains("version mismatch")),
        "the refusal detail must reach the origin: {mismatch}"
    );

    node_a.shutdown().await;
    node_b.shutdown().await;
}
