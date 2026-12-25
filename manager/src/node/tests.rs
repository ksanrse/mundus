//! Tests for the node-control client: lock discovery, error mapping and the
//! not-running path. Temp dirs only — no real profile is ever touched.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use serde_json::json;

use super::ops::run;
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

// --- The remote management operations (mgmt-ops contract v2) ---

/// A one-shot loopback HTTP server: captures the one request it receives and
/// answers a canned status + envelope, so a test asserts the exact path and
/// body a client method sends. Headless, ephemeral port, `Connection: close`.
fn serve_once(status: u16, reply: &str) -> (u16, std::sync::mpsc::Receiver<String>) {
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).expect("bind");
    let port = listener.local_addr().expect("local addr").port();
    let (tx, rx) = std::sync::mpsc::channel();
    let reply = reply.to_owned();
    std::thread::spawn(move || {
        let Ok((mut stream, _)) = listener.accept() else {
            return;
        };
        let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
        let mut received = Vec::new();
        let mut chunk = [0u8; 4096];
        loop {
            match stream.read(&mut chunk) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    received.extend_from_slice(&chunk[..n]);
                    if request_complete(&received) {
                        break;
                    }
                }
            }
        }
        let _ = tx.send(String::from_utf8_lossy(&received).into_owned());
        let reason = if status == 200 { "OK" } else { "Not Found" };
        let body = reply.as_bytes();
        let head = format!(
            "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\n\
             Content-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        );
        let _ = stream.write_all(head.as_bytes());
        let _ = stream.write_all(body);
    });
    (port, rx)
}

/// Whether a captured request is complete: the headers ended and the
/// announced content length has arrived.
fn request_complete(received: &[u8]) -> bool {
    let text = String::from_utf8_lossy(received);
    let Some(head_end) = text.find("\r\n\r\n") else {
        return false;
    };
    let announced = text[..head_end]
        .lines()
        .find_map(|line| {
            let (name, value) = line.split_once(':')?;
            name.trim()
                .eq_ignore_ascii_case("content-length")
                .then(|| value.trim().parse::<usize>().ok())
                .flatten()
        })
        .unwrap_or(0);
    received.len() >= head_end + 4 + announced
}

/// The text with all whitespace removed: ureq pretty-prints the json body, so
/// a body assertion compares the squashed request.
fn squashed(text: &str) -> String {
    text.chars().filter(|c| !c.is_whitespace()).collect()
}

#[test]
fn every_management_command_refuses_an_empty_node_id_before_discovery() {
    let dir = TempDir::new("ops-empty-node");
    let client = NodeClient::new(Some(dir.path().to_path_buf()));
    for &command in COMMANDS {
        let error = run(command, &json!({ "id": "  " }), &client).expect_err(command);
        assert!(
            error.contains("device id"),
            "{command} answered unexpectedly: {error}"
        );
    }
}

#[test]
fn management_commands_validate_their_arguments_before_discovery() {
    let dir = TempDir::new("ops-args");
    let client = NodeClient::new(Some(dir.path().to_path_buf()));

    let error = run("node.revoke", &json!({ "id": "peer" }), &client)
        .expect_err("revoke without a device id");
    assert!(
        error.contains("a device id is required"),
        "unexpected: {error}"
    );

    let error = run("node.device.disable", &json!({ "id": "peer" }), &client)
        .expect_err("disable without a device id");
    assert!(
        error.contains("a device id is required"),
        "unexpected: {error}"
    );

    let error = run(
        "node.policy.set",
        &json!({ "id": "peer", "name": "work" }),
        &client,
    )
    .expect_err("policy set without a peer");
    assert!(error.contains("peer_device_id"), "unexpected: {error}");

    let error = run(
        "node.policy.get",
        &json!({ "id": "peer", "peer_device_id": 42 }),
        &client,
    )
    .expect_err("a non-string peer id");
    assert!(error.contains("peer_device_id"), "unexpected: {error}");

    // Valid arguments pass validation and fail only at discovery: no lock.
    let error =
        run("node.peers", &json!({ "id": "peer" }), &client).expect_err("no lock, not running");
    assert!(error.contains("not running"), "unexpected: {error}");
}

#[test]
fn an_unknown_management_command_is_refused() {
    let dir = TempDir::new("ops-unknown");
    let client = NodeClient::new(Some(dir.path().to_path_buf()));
    let error = run("node.bogus", &json!({ "id": "peer" }), &client).expect_err("unknown command");
    assert!(
        error.contains("unknown node management command"),
        "unexpected: {error}"
    );
}

#[test]
fn a_management_call_posts_its_route_and_body() {
    let (port, rx) = serve_once(200, "{\"ok\":true,\"data\":{\"accepted\":true}}");
    let dir = TempDir::new("ops-wire");
    write_lock(dir.path(), port, &token());
    let client = NodeClient::new(Some(dir.path().to_path_buf()));

    let data = client.sync_start("peer-device").expect("the relay answers");
    assert_eq!(data["accepted"], json!(true));

    let request = rx
        .recv_timeout(Duration::from_secs(10))
        .expect("the request arrived");
    assert!(
        request.starts_with("POST /v1/node/sync/start "),
        "unexpected request line: {request}"
    );
    assert!(
        squashed(&request).contains("\"node\":\"peer-device\""),
        "the body must address the target node: {request}"
    );
    assert!(
        request
            .to_ascii_lowercase()
            .contains("authorization: bearer "),
        "the lock's bearer token must be sent: {request}"
    );
}

#[test]
fn sync_pause_and_resume_post_their_routes() {
    // Owner directive (verified pos 220): pause/resume keep the management
    // channel up; the routes mirror sync start/stop.
    let (port, rx) = serve_once(200, "{\"ok\":true,\"data\":{}}");
    let dir = TempDir::new("ops-pause-wire");
    write_lock(dir.path(), port, &token());
    let client = NodeClient::new(Some(dir.path().to_path_buf()));

    client.sync_pause("peer-device").expect("the relay answers");
    let request = rx
        .recv_timeout(Duration::from_secs(10))
        .expect("the request arrived");
    assert!(
        request.starts_with("POST /v1/node/sync/pause "),
        "unexpected: {request}"
    );
    assert!(
        squashed(&request).contains("\"node\":\"peer-device\""),
        "unexpected: {request}"
    );

    let (port, rx) = serve_once(200, "{\"ok\":true,\"data\":{}}");
    let dir = TempDir::new("ops-resume-wire");
    write_lock(dir.path(), port, &token());
    let client = NodeClient::new(Some(dir.path().to_path_buf()));

    client
        .sync_resume("peer-device")
        .expect("the relay answers");
    let request = rx
        .recv_timeout(Duration::from_secs(10))
        .expect("the request arrived");
    assert!(
        request.starts_with("POST /v1/node/sync/resume "),
        "unexpected: {request}"
    );
    assert!(
        squashed(&request).contains("\"node\":\"peer-device\""),
        "unexpected: {request}"
    );
}

#[test]
fn a_revocation_posts_the_device_id() {
    let (port, rx) = serve_once(200, "{\"ok\":true,\"data\":{}}");
    let dir = TempDir::new("ops-revoke-wire");
    write_lock(dir.path(), port, &token());
    let client = NodeClient::new(Some(dir.path().to_path_buf()));

    client
        .revoke("peer-device", "dev-2")
        .expect("the relay answers");
    let request = rx
        .recv_timeout(Duration::from_secs(10))
        .expect("the request arrived");
    assert!(
        request.starts_with("POST /v1/node/revoke "),
        "unexpected: {request}"
    );
    assert!(
        squashed(&request).contains("\"device_id\":\"dev-2\""),
        "unexpected: {request}"
    );
}

#[test]
fn a_policy_set_passes_the_fields_through() {
    let (port, rx) = serve_once(200, "{\"ok\":true,\"data\":{}}");
    let dir = TempDir::new("ops-policy-wire");
    write_lock(dir.path(), port, &token());
    let client = NodeClient::new(Some(dir.path().to_path_buf()));

    client
        .policy_set(
            "peer-device",
            json!({ "peer_device_id": "dev-2", "name": "work" }),
        )
        .expect("the relay answers");
    let request = rx
        .recv_timeout(Duration::from_secs(10))
        .expect("the request arrived");
    assert!(
        request.starts_with("POST /v1/node/policy/set "),
        "unexpected: {request}"
    );
    assert!(
        squashed(&request).contains("\"peer_device_id\":\"dev-2\""),
        "unexpected: {request}"
    );
    assert!(
        squashed(&request).contains("\"name\":\"work\""),
        "unexpected: {request}"
    );
}

#[test]
fn a_route_that_does_not_exist_yet_reads_as_an_old_node() {
    // The Ops-Node routes are not merged yet: the dependency must surface as
    // the clear 404 message, never a panic or a silent success.
    let (port, _rx) = serve_once(404, "{\"ok\":false,\"error\":\"route not found\"}");
    let dir = TempDir::new("ops-404");
    write_lock(dir.path(), port, &token());
    let client = NodeClient::new(Some(dir.path().to_path_buf()));

    let error = client.peers("peer-device").expect_err("no such route yet");
    assert!(error.contains("older version"), "unexpected: {error}");
}
