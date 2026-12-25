//! Tests for the node-control client: lock discovery, error mapping and the
//! not-running path. Temp dirs only — no real profile is ever touched.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::json;

use super::*;

/// A temp dir that removes itself, so a failed test leaves nothing behind.
struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let unique = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "mundus-manager-node-{name}-{}-{unique}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The token shape `auth::generate_token` mints: 64 hex characters.
fn token() -> String {
    "0123456789abcdef".repeat(4)
}

/// A lock record as the node writes it, with the port and token chosen here.
fn write_lock(dir: &Path, http_port: u16, auth_token: &str) {
    let lock = json!({
        "pid": 42,
        "http_port": http_port,
        "auth_token": auth_token,
        "device_id": "local-device",
        "transport": "iroh",
        "transport_public_key": Value::Null,
        "pairing_ticket": Value::Null,
        "started_at": "2026-12-24T00:00:00Z",
    });
    std::fs::write(dir.join(LOCK_FILE_NAME), lock.to_string()).expect("write lock");
}

#[test]
fn a_missing_lock_reads_as_not_running() {
    let dir = TempDir::new("missing");
    let error = NodeClient::new(Some(dir.path().to_path_buf()))
        .status("peer-device")
        .expect_err("no lock means not running");
    assert!(error.contains("not running"), "unexpected error: {error}");
}

#[test]
fn a_malformed_lock_is_reported() {
    let dir = TempDir::new("malformed");
    std::fs::write(dir.path().join(LOCK_FILE_NAME), b"not json").expect("write garbage");
    let error = NodeClient::new(Some(dir.path().to_path_buf()))
        .status("peer-device")
        .expect_err("malformed lock");
    assert!(error.contains("malformed"), "unexpected error: {error}");
}

#[test]
fn an_incompatible_lock_is_refused() {
    let dir = TempDir::new("incompatible");
    // A token that is not the 64-hex shape the node mints.
    write_lock(dir.path(), 1234, "short");
    let error = NodeClient::new(Some(dir.path().to_path_buf()))
        .status("peer-device")
        .expect_err("bad token");
    assert!(error.contains("incompatible"), "unexpected error: {error}");

    // Port 0 is never a listening port.
    write_lock(dir.path(), 0, &token());
    let error = NodeClient::new(Some(dir.path().to_path_buf()))
        .status("peer-device")
        .expect_err("port zero");
    assert!(error.contains("incompatible"), "unexpected error: {error}");
}

#[test]
fn a_valid_lock_is_read_back() {
    let dir = TempDir::new("valid");
    write_lock(dir.path(), 43117, &token());
    let lock = NodeClient::new(Some(dir.path().to_path_buf()))
        .lock()
        .expect("the lock reads");
    assert_eq!(lock.http_port, 43117);
    assert_eq!(lock.auth_token, token());
    assert_eq!(lock.device_id, "local-device");
}

#[test]
fn an_empty_node_id_is_refused_before_any_discovery() {
    // No lock anywhere: the refusal must name the missing id, not the lock.
    let dir = TempDir::new("empty-node");
    let error = NodeClient::new(Some(dir.path().to_path_buf()))
        .status("   ")
        .expect_err("empty node id");
    assert!(error.contains("device id"), "unexpected error: {error}");
}

#[test]
fn a_dead_port_reports_no_reply() {
    // A port that just stopped listening: the lock exists, the node does not.
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).expect("bind");
    let port = listener.local_addr().expect("local addr").port();
    drop(listener);

    let dir = TempDir::new("dead-port");
    write_lock(dir.path(), port, &token());
    let error = NodeClient::new(Some(dir.path().to_path_buf()))
        .status("peer-device")
        .expect_err("nothing listens on the port");
    assert!(
        error.contains("no reply from the local node"),
        "unexpected error: {error}"
    );
}

#[test]
fn a_success_envelope_returns_the_relayed_status() {
    let value = json!({
        "ok": true,
        "data": {
            "ok": true,
            "request_id": "abc",
            "target": "peer-device",
            "status": { "device_id": "peer-device", "version": "0.1.0" },
        },
    });
    let data = interpret(200, &value).expect("a success interprets");
    assert_eq!(data["target"], "peer-device");
    assert_eq!(data["status"]["version"], "0.1.0");
}

#[test]
fn remote_error_codes_map_to_presentable_messages() {
    for (status, code, expected) in [
        (403, "unauthorized", "refused the request"),
        (504, "peer_offline", "offline"),
        (504, "timeout", "did not answer in time"),
        (502, "capability_missing", "does not support"),
        (400, "unknown_operation", "does not know"),
        (400, "bad_request", "rejected the request"),
        (502, "target_error", "failed the request"),
    ] {
        let value = json!({ "ok": false, "error": format!("{code}: peer words") });
        let error = interpret(status, &value).expect_err("a remote error");
        assert!(
            error.contains(expected),
            "code {code} mapped to {error:?}, expected it to contain {expected:?}"
        );
    }
}

#[test]
fn an_unknown_code_keeps_the_peers_own_message() {
    // 502 is a status the route maps remote codes to, so the fallback inside
    // the code mapping is what answers, not the generic HTTP arm.
    let value = json!({ "ok": false, "error": "something_new: peer words" });
    let error = interpret(502, &value).expect_err("an unknown code");
    assert!(error.contains("peer words"), "unexpected error: {error}");
}

#[test]
fn local_failures_have_their_own_wording() {
    let rejected = json!({ "ok": false, "error": "invalid bearer token" });
    let error = interpret(401, &rejected).expect_err("401");
    assert!(error.contains("token"), "unexpected error: {error}");

    let missing = json!({ "ok": false, "error": "route not found" });
    let error = interpret(404, &missing).expect_err("404");
    assert!(error.contains("older version"), "unexpected error: {error}");

    let weird = json!({ "ok": false, "error": "boom" });
    let error = interpret(500, &weird).expect_err("500");
    assert!(error.contains("HTTP 500"), "unexpected error: {error}");
}

#[test]
fn the_error_code_splits_from_the_message() {
    assert_eq!(
        split_code("peer_offline: sync is not running"),
        ("peer_offline", "sync is not running")
    );
    // No separator: the whole string is both code and message.
    assert_eq!(split_code("boom"), ("boom", "boom"));
}
