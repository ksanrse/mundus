use mundus_node::config::{BindChoice, NodeConfig};

use super::{parse, Command};

fn args(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| (*value).to_string()).collect()
}

fn run_config(values: &[&str]) -> NodeConfig {
    match parse(&args(values)).expect("config parses") {
        Command::Run(config) => config,
        other => panic!("expected run command, got {other:?}"),
    }
}

#[test]
fn bare_invocation_runs_with_auto_bind() {
    let config = run_config(&[]);
    assert_eq!(config.bind, BindChoice::Auto);
    assert!(config.control_addr.ip().is_loopback());
    assert!(!config.test_ops);
    assert_eq!(config.log_level, "info");
}

#[test]
fn explicit_run_subcommand_and_flags_parse() {
    let config = run_config(&[
        "run",
        "--data-dir",
        "/tmp/mundus-server-test",
        "--bind",
        "loopback",
        "--device-id",
        "device-a",
        "--device-name",
        "A",
        "--control-addr",
        "127.0.0.1:0",
        "--test-ops",
        "--log-level",
        "debug",
    ]);
    assert_eq!(config.bind, BindChoice::Loopback);
    assert_eq!(config.data_dir.to_str(), Some("/tmp/mundus-server-test"));
    assert_eq!(config.device_id.as_deref(), Some("device-a"));
    assert!(config.test_ops);
    assert_eq!(config.log_level, "debug");
}

#[test]
fn status_stop_and_pair_parse_with_data_dir() {
    for (argv, expected) in [
        (&["status", "--data-dir", "/tmp/d"][..], "status"),
        (&["stop", "--data-dir", "/tmp/d"][..], "stop"),
    ] {
        match parse(&args(argv)).expect("client command parses") {
            Command::Status(target, node) if expected == "status" => {
                assert_eq!(target.data_dir.to_str(), Some("/tmp/d"));
                assert_eq!(node, None);
            }
            Command::Stop(target) if expected == "stop" => {
                assert_eq!(target.data_dir.to_str(), Some("/tmp/d"));
            }
            other => panic!("expected {expected}, got {other:?}"),
        }
    }
    match parse(&args(&[
        "pair",
        "--code-file",
        "/tmp/code.txt",
        "--data-dir",
        "/tmp/d",
    ]))
    .expect("pair parses")
    {
        Command::Pair(target, code_file) => {
            assert_eq!(target.data_dir.to_str(), Some("/tmp/d"));
            assert_eq!(code_file.to_str(), Some("/tmp/code.txt"));
        }
        other => panic!("expected pair, got {other:?}"),
    }
}

#[test]
fn status_node_flag_parses_and_is_refused_elsewhere() {
    match parse(&args(&[
        "status",
        "--node",
        "device-b",
        "--data-dir",
        "/tmp/d",
    ]))
    .expect("status --node parses")
    {
        Command::Status(target, node) => {
            assert_eq!(target.data_dir.to_str(), Some("/tmp/d"));
            assert_eq!(node.as_deref(), Some("device-b"));
        }
        other => panic!("expected status, got {other:?}"),
    }
    assert!(parse(&args(&["stop", "--node", "device-b"])).is_err());
    assert!(parse(&args(&[
        "pair",
        "--code-file",
        "/tmp/c",
        "--node",
        "device-b"
    ]))
    .is_err());
    assert!(parse(&args(&["status", "--node"])).is_err());
}

#[test]
fn peers_parses_with_data_dir_and_refuses_other_flags() {
    match parse(&args(&["peers", "--data-dir", "/tmp/d"])).expect("peers parses") {
        Command::Peers(target) => {
            assert_eq!(target.data_dir.to_str(), Some("/tmp/d"));
        }
        other => panic!("expected peers, got {other:?}"),
    }
    assert!(parse(&args(&["peers", "--node", "device-b"])).is_err());
    assert!(parse(&args(&["peers", "--code-file", "/tmp/c"])).is_err());
    assert!(parse(&args(&["peers", "--test-ops"])).is_err());
    assert!(parse(&args(&["peers", "--bind", "lan"])).is_err());
    assert!(parse(&args(&["peers", "extra"])).is_err());
}

#[test]
fn pair_requires_code_file_and_rejects_run_flags() {
    assert!(parse(&args(&["pair"])).is_err());
    assert!(parse(&args(&["pair", "--code-file", "/tmp/c", "--test-ops"])).is_err());
    assert!(parse(&args(&["status", "--bind", "lan"])).is_err());
    assert!(parse(&args(&["status", "--code-file", "/tmp/c"])).is_err());
    assert!(parse(&args(&["run", "--code-file", "/tmp/c"])).is_err());
}

#[test]
fn removed_secret_and_transport_flags_are_unknown() {
    // No secret-in-argv paths and no transport choice remain: iroh only.
    for argv in [
        &["--auth-secret", "s"][..],
        &["--transport", "other"][..],
        &["--relay", "https://relay.example"][..],
    ] {
        assert!(parse(&args(argv)).is_err(), "accepted {argv:?}");
    }
}

#[test]
fn rejects_non_loopback_control_bad_bind_and_duplicates() {
    assert!(parse(&args(&["--control-addr", "0.0.0.0:0"])).is_err());
    assert!(parse(&args(&["--bind", "public"])).is_err());
    assert!(parse(&args(&["--data-dir", "/tmp/a", "--data-dir", "/tmp/b"])).is_err());
    assert!(parse(&args(&["--test-ops", "--test-ops"])).is_err());
    assert!(parse(&args(&["bogus"])).is_err());
}

#[test]
fn help_wins_from_any_position() {
    assert!(matches!(parse(&args(&["--help"])), Ok(Command::Help)));
    assert!(matches!(
        parse(&args(&["status", "--help"])),
        Ok(Command::Help)
    ));
}
