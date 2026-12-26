use std::path::Path;

use engine_base::lock_file::{
    write_engine_atomic, EngineLockFile, ENGINE_LOCK_FILE_FORMAT_VERSION, ENGINE_LOCK_FILE_NAME,
};
use engine_base::protocol_version::ProtocolVersion;
use mundus_node::lock::{LockGuard, ServerLockFile};
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

use super::resolve::resolve_target_in;
use super::{
    adapt_node_op_envelope, adapt_node_status_envelope, build_engine_http_request, build_rpc_body,
    engine_get, engine_post_raw, LocalTarget, TargetResolution,
};

fn server_lock(pid: u32, port: u16) -> ServerLockFile {
    ServerLockFile {
        pid,
        http_port: port,
        auth_token: "srv-tok".to_string(),
        device_id: "dev-srv".to_string(),
        transport: "iroh".to_string(),
        transport_public_key: None,
        pairing_ticket: None,
        started_at: "2026-12-26T00:00:00Z".to_string(),
    }
}

fn engine_lock(pid: u32, port: u16) -> EngineLockFile {
    EngineLockFile {
        format_version: ENGINE_LOCK_FILE_FORMAT_VERSION,
        api_version: ProtocolVersion::CURRENT,
        pid,
        http_port: port,
        ws_port: port.saturating_add(1),
        auth_token: "eng-tok".to_string(),
        started_at: "2026-12-26T00:00:00Z".to_string(),
        correlation_id: "corr-1".to_string(),
        engine_version: "0.12.1".to_string(),
        source_commit: "deadbeef".to_string(),
    }
}

fn write_server(dir: &Path, pid: u32, port: u16) {
    let mut guard = LockGuard::new(dir);
    guard
        .write(&server_lock(pid, port))
        .expect("write server lock");
    std::mem::forget(guard);
}

fn write_engine(dir: &Path, pid: u32, port: u16) {
    write_engine_atomic(&dir.join(ENGINE_LOCK_FILE_NAME), &engine_lock(pid, port))
        .expect("write engine lock");
}

#[test]
fn explicit_dir_prefers_server_then_engine_and_skips_fallbacks() {
    let explicit_dir = tempfile::tempdir().expect("explicit");
    let fallback_dir = tempfile::tempdir().expect("fallback");
    let live_pid = std::process::id();

    // Fallback has live engine, explicit is empty -> NotRunning (no fallback used).
    write_engine(fallback_dir.path(), live_pid, 4100);
    let res = resolve_target_in(
        explicit_dir.path(),
        true,
        &[fallback_dir.path().to_path_buf()],
    )
    .expect("resolve");
    assert!(matches!(res, TargetResolution::NotRunning { .. }));

    // Explicit has engine lock -> Engine.
    write_engine(explicit_dir.path(), live_pid, 4200);
    let res = resolve_target_in(
        explicit_dir.path(),
        true,
        &[fallback_dir.path().to_path_buf()],
    )
    .expect("resolve");
    assert!(matches!(
        res,
        TargetResolution::Found(LocalTarget::Engine { ref lock, .. }) if lock.http_port == 4200
    ));

    // Explicit has both server and engine -> Server wins.
    write_server(explicit_dir.path(), live_pid, 4300);
    let res = resolve_target_in(
        explicit_dir.path(),
        true,
        &[fallback_dir.path().to_path_buf()],
    )
    .expect("resolve");
    assert!(matches!(
        res,
        TargetResolution::Found(LocalTarget::Server(ref lock)) if lock.http_port == 4300
    ));
}

#[test]
fn default_dir_prefers_server_and_falls_back_to_desktop_engine() {
    let server_dir = tempfile::tempdir().expect("server dir");
    let desktop_dir = tempfile::tempdir().expect("desktop dir");
    let live_pid = std::process::id();

    write_engine(desktop_dir.path(), live_pid, 5100);
    let res = resolve_target_in(
        server_dir.path(),
        false,
        &[desktop_dir.path().to_path_buf()],
    )
    .expect("resolve");
    assert!(matches!(
        res,
        TargetResolution::Found(LocalTarget::Engine { ref lock, .. }) if lock.http_port == 5100
    ));

    // Live server lock beats desktop engine fallback.
    write_server(server_dir.path(), live_pid, 5200);
    let res = resolve_target_in(
        server_dir.path(),
        false,
        &[desktop_dir.path().to_path_buf()],
    )
    .expect("resolve");
    assert!(matches!(
        res,
        TargetResolution::Found(LocalTarget::Server(ref lock)) if lock.http_port == 5200
    ));
}

#[test]
fn stale_desktop_engine_lock_is_ignored() {
    let server_dir = tempfile::tempdir().expect("server dir");
    let desktop_dir = tempfile::tempdir().expect("desktop dir");
    write_engine(desktop_dir.path(), 0x7FFF_FFFF, 5100);

    let res = resolve_target_in(
        server_dir.path(),
        false,
        &[desktop_dir.path().to_path_buf()],
    )
    .expect("resolve");
    assert!(matches!(res, TargetResolution::NotRunning { .. }));
}

#[test]
fn formats_engine_headers_and_rpc_body() {
    let body = build_rpc_body("sync.peers", &json!({ "extra": 1 }));
    assert_eq!(body["operation"], "sync.peers");
    assert_eq!(body["extra"], 1);

    let req = build_engine_http_request("POST", "/v1/rpc", "secret-tok", 4242, Some(&body));
    assert!(req.starts_with("POST /v1/rpc HTTP/1.1\r\n"));
    assert!(req.contains("Authorization: Bearer secret-tok\r\n"));
    assert!(req.contains("x-kosmos-client-pid: 4242\r\n"));
    assert!(req.contains("x-kosmos-api-version: 1.0.0\r\n"));
    assert!(req.contains("x-client-class: mundus-cli\r\n"));
}

#[test]
fn adapts_node_status_and_node_op_envelopes() {
    let (code, ok_status) = adapt_node_status_envelope(json!({ "ok": true, "uptime": 10 }));
    assert_eq!(code, 200);
    assert_eq!(ok_status["ok"], true);
    assert_eq!(ok_status["data"]["uptime"], 10);

    let (code, err_status) = adapt_node_status_envelope(
        json!({ "ok": false, "error": "peer_offline", "message": "gone" }),
    );
    assert_eq!(code, 504);
    assert_eq!(err_status["ok"], false);
    assert_eq!(err_status["error"], "peer_offline: gone");

    let (code, ok_op) =
        adapt_node_op_envelope(json!({ "ok": true, "payload": { "accepted": true } }));
    assert_eq!(code, 200);
    assert_eq!(ok_op["data"]["accepted"], true);

    let (code, err_op) = adapt_node_op_envelope(
        json!({ "ok": false, "error": "unauthorized", "message": "denied" }),
    );
    assert_eq!(code, 403);
    assert_eq!(err_op["error"], "unauthorized: denied");
}

async fn spawn_mock_engine(reply: Value) -> (u16, tokio::task::JoinHandle<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let port = listener.local_addr().expect("addr").port();
    let handle = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.expect("accept");
        let mut buf = vec![0u8; 4096];
        let n = socket.read(&mut buf).await.expect("read");
        let captured = String::from_utf8_lossy(&buf[..n]).to_string();
        let body = reply.to_string();
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        socket.write_all(resp.as_bytes()).await.expect("write");
        captured
    });
    (port, handle)
}

#[tokio::test]
async fn engine_get_peers_and_post_raw_node_op_roundtrip() {
    let dir = tempfile::tempdir().expect("dir");
    let (port, handle) = spawn_mock_engine(json!({
        "ok": true,
        "data": [{ "device_id": "dev-b", "device_name": "Laptop" }]
    }))
    .await;
    let lock = engine_lock(std::process::id(), port);
    let peers = engine_get(&lock, dir.path(), "/v1/sync/peers")
        .await
        .expect("peers");
    assert_eq!(peers[0]["device_id"], "dev-b");
    let captured = handle.await.expect("join");
    assert!(captured.contains("POST /v1/rpc HTTP/1.1"));
    assert!(captured.contains("\"operation\":\"sync.peers\""));

    let (port2, handle2) = spawn_mock_engine(json!({
        "ok": true,
        "data": { "ok": true, "payload": { "accepted": true } }
    }))
    .await;
    let lock2 = engine_lock(std::process::id(), port2);
    let (status, val) = engine_post_raw(&lock2, "/v1/node/sync/pause", &json!({ "node": "dev-b" }))
        .await
        .expect("pause");
    assert_eq!(status, 200);
    assert_eq!(val["data"]["accepted"], true);
    let captured2 = handle2.await.expect("join2");
    assert!(captured2.contains("\"operation\":\"sync.node.op\""));
    assert!(captured2.contains("\"op\":\"sync.pause\""));
    assert!(captured2.contains("\"node\":\"dev-b\""));
}
