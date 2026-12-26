use std::io::Cursor;
use std::path::PathBuf;

use engine_base::lock_file::{EngineLockFile, ENGINE_LOCK_FILE_FORMAT_VERSION};
use engine_base::protocol_version::ProtocolVersion;
use serde_json::json;

use super::tty::{decode_key, Key};
use super::{extract_peers, format_menu, parse_action, resolve_peer_choice, MenuAction, PeerEntry};
use crate::engine_client::LocalTarget;

#[test]
fn parses_letter_and_number_actions() {
    assert_eq!(parse_action("s"), Some(MenuAction::Status));
    assert_eq!(parse_action("S"), Some(MenuAction::Status));
    assert_eq!(parse_action("2"), Some(MenuAction::Peers));
    assert_eq!(parse_action("u"), Some(MenuAction::PauseSync));
    assert_eq!(parse_action("m"), Some(MenuAction::ResumeSync));
    assert_eq!(parse_action("quit"), Some(MenuAction::Quit));
    assert_eq!(parse_action("unknown"), None);
}

#[test]
fn resolves_peer_by_index_or_device_id() {
    let peers = extract_peers(&json!([
        { "device_id": "dev-1", "device_name": "Desktop" },
        { "device_id": "dev-2" }
    ]));
    assert_eq!(peers.len(), 2);
    assert_eq!(peers[1].device_name, "unnamed");
    assert_eq!(resolve_peer_choice("1", &peers).as_deref(), Some("dev-1"));
    assert_eq!(resolve_peer_choice("2", &peers).as_deref(), Some("dev-2"));
    assert_eq!(
        resolve_peer_choice("dev-9", &peers).as_deref(),
        Some("dev-9")
    );
    assert_eq!(resolve_peer_choice("   ", &peers), None);
}

#[test]
fn formats_menu_with_target_and_peers() {
    let target = LocalTarget::Engine {
        lock: EngineLockFile {
            format_version: ENGINE_LOCK_FILE_FORMAT_VERSION,
            api_version: ProtocolVersion::CURRENT,
            pid: 9001,
            http_port: 45123,
            ws_port: 45124,
            auth_token: "tok".to_string(),
            started_at: "2026-12-26T00:00:00Z".to_string(),
            correlation_id: "c".to_string(),
            engine_version: "0.12.1".to_string(),
            source_commit: "abc".to_string(),
        },
        data_dir: PathBuf::from("/tmp/mundus"),
    };
    let peers = vec![PeerEntry {
        device_id: "dev-a".to_string(),
        device_name: "Home Server".to_string(),
    }];
    let rendered = format_menu(&target, &peers);
    assert!(rendered.contains("mundus-engine (pid 9001, port 45123)"));
    assert!(rendered.contains("[1] Home Server (dev-a)"));
    assert!(rendered.contains("[q] Quit"));
}

#[test]
fn decodes_ansi_arrows_enter_quit_and_escape() {
    let decode = |bytes: &[u8]| decode_key(&mut Cursor::new(bytes)).ok().flatten();
    assert_eq!(decode(b"\x1b[A"), Some(Key::Up));
    assert_eq!(decode(b"\x1b[B"), Some(Key::Down));
    assert_eq!(decode(b"\x1bOA"), Some(Key::Up));
    assert_eq!(decode(b"\x1bOB"), Some(Key::Down));
    assert_eq!(decode(b"k"), Some(Key::Up));
    assert_eq!(decode(b"j"), Some(Key::Down));
    assert_eq!(decode(b"\r"), Some(Key::Enter));
    assert_eq!(decode(b"\n"), Some(Key::Enter));
    assert_eq!(decode(b"q"), Some(Key::Quit));
    assert_eq!(decode(b"\x1b"), Some(Key::Back));
    assert_eq!(decode(b"x"), Some(Key::Char('x')));
    assert_eq!(decode(b""), None);
}
