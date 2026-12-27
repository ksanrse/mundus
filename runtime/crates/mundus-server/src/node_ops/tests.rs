use super::*;

fn parse_args(argv: &[&str]) -> Result<Option<Command>, String> {
    let mut positionals = Vec::new();
    let mut values: HashMap<&str, String> = HashMap::new();
    let mut index = 0;
    while index < argv.len() {
        let argument = argv[index];
        if let Some(name) = argument.strip_prefix("--") {
            let key: &'static str = match name {
                "node" => "--node",
                "policy-file" => "--policy-file",
                "object-id" => "--object-id",
                "unit" => "--unit",
                "bind" => "--bind",
                other => panic!("unexpected flag --{other}"),
            };
            values.insert(key, argv[index + 1].to_string());
            index += 2;
        } else {
            positionals.push(argument.to_string());
            index += 1;
        }
    }
    parse(&positionals, &mut values, &HashMap::new(), None)
}

#[test]
fn non_management_positionals_fall_through() {
    assert!(parse_args(&["status"]).expect("parses").is_none());
    assert!(parse_args(&["peers"]).expect("parses").is_none());
    assert!(parse_args(&[]).expect("parses").is_none());
}

#[test]
fn sync_start_stop_pause_and_resume_parse_with_node() {
    for word in ["start", "stop", "pause", "resume"] {
        let parsed = parse_args(&["sync", word, "--node", "device-b"]).expect("parses");
        let node = match (word, parsed) {
            ("start", Some(Command::SyncStart(_, node))) => node,
            ("stop", Some(Command::SyncStop(_, node))) => node,
            ("pause", Some(Command::SyncPause(_, node))) => node,
            ("resume", Some(Command::SyncResume(_, node))) => node,
            (word, other) => panic!("expected sync {word}, got {other:?}"),
        };
        assert_eq!(node, "device-b", "sync {word}");
    }
}

#[test]
fn management_commands_require_node_and_reject_extra() {
    assert!(parse_args(&["sync", "start"]).is_err());
    assert!(parse_args(&["sync", "bogus", "--node", "b"]).is_err());
    assert!(parse_args(&["policy", "get", "--node", "b", "--bind", "lan"]).is_err());
    assert!(parse_args(&["diag", "--node", "b"]).is_err());
    assert!(parse_args(&["revoke", "--node", "b"]).is_err());
    assert!(parse_args(&["device", "disable", "--node", "b"]).is_err());
}

#[test]
fn policy_set_requires_the_policy_file() {
    assert!(parse_args(&["policy", "set", "--node", "b"]).is_err());
    match parse_args(&[
        "policy",
        "set",
        "--node",
        "b",
        "--policy-file",
        "/tmp/p.json",
    ])
    .expect("parses")
    {
        Some(Command::PolicySet(_, node, file)) => {
            assert_eq!(node, "b");
            assert_eq!(file.to_str(), Some("/tmp/p.json"));
        }
        other => panic!("expected policy set, got {other:?}"),
    }
}

#[test]
fn revoke_and_device_disable_take_a_positional_device() {
    match parse_args(&["revoke", "device-x", "--node", "b"]).expect("parses") {
        Some(Command::Revoke(_, node, device)) => {
            assert_eq!(node, "b");
            assert_eq!(device, "device-x");
        }
        other => panic!("expected revoke, got {other:?}"),
    }
    match parse_args(&["device", "disable", "device-x", "--node", "b"]).expect("parses") {
        Some(Command::DeviceDisable(_, node, device)) => {
            assert_eq!(node, "b");
            assert_eq!(device, "device-x");
        }
        other => panic!("expected device disable, got {other:?}"),
    }
}

#[test]
fn diag_requires_object_id_and_takes_an_optional_unit() {
    match parse_args(&["diag", "--node", "b", "--object-id", "obj-1"]).expect("parses") {
        Some(Command::Diag(_, node, object_id, unit)) => {
            assert_eq!(node, "b");
            assert_eq!(object_id, "obj-1");
            assert_eq!(unit, None);
        }
        other => panic!("expected diag, got {other:?}"),
    }
    match parse_args(&[
        "diag",
        "--node",
        "b",
        "--object-id",
        "obj-1",
        "--unit",
        "title",
    ])
    .expect("parses")
    {
        Some(Command::Diag(_, _, _, unit)) => assert_eq!(unit.as_deref(), Some("title")),
        other => panic!("expected diag, got {other:?}"),
    }
}

#[test]
fn policy_file_must_be_a_json_object() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("policy.json");
    std::fs::write(&path, "[1, 2]").expect("write policy file");
    assert!(read_policy_file(&path).is_err());
    std::fs::write(&path, "{not json").expect("write policy file");
    assert!(read_policy_file(&path).is_err());
    std::fs::write(&path, "{\"profile_id\": \"p\"}").expect("write policy file");
    assert!(read_policy_file(&path).is_ok());
    assert!(read_policy_file(&dir.path().join("missing.json")).is_err());
}
