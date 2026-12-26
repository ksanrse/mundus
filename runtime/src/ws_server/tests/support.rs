use super::*;
pub(super) async fn production_ws_fixture() -> (
    tempfile::TempDir,
    Arc<crate::mundus_core_host::MundusCoreHost>,
    WsServer,
) {
    let dir = tempfile::tempdir().unwrap();

    let mundus_core = Arc::new(
        crate::mundus_core_host::MundusCoreHost::open(&dir.path().join("ark.db").to_string_lossy())
            .await
            .unwrap(),
    );
    let ws = WsServer::bind(
        mundus_core.clone(),
        "test-token".repeat(8),
        dir.path().to_path_buf(),
        Arc::new(crate::app_index::AppIndex::new(dir.path(), dir.path().join("icons")).unwrap()),
        Arc::new(crate::file_index::FileIndex::new_disabled(dir.path()).unwrap()),
        Arc::new(crate::usage_tracker::UsageTrackerDiagnosticsState::default()),
        Arc::new(crate::protocol_usage::ProtocolUsageStore::open(dir.path()).unwrap()),
        "00000000-0000-4000-8000-000000000001".into(),
    )
    .await
    .unwrap();
    (dir, mundus_core, ws)
}

pub(super) async fn shutdown_test_mundus_core(
    mundus_core: Arc<crate::mundus_core_host::MundusCoreHost>,
) {
    let mundus_core = Arc::try_unwrap(mundus_core)
        .unwrap_or_else(|_| panic!("test still owns MundusCoreHost handles"));
    mundus_core
        .shutdown(std::time::Instant::now() + std::time::Duration::from_secs(30))
        .await
        .unwrap();
}

pub(super) async fn authenticated_socket(
    port: u16,
    token: &str,
) -> tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>> {
    let (mut socket, _) = tokio_tungstenite::connect_async(format!("ws://127.0.0.1:{port}"))
        .await
        .unwrap();
    socket
        .send(Message::Text(
            serde_json::json!({
                "kind": "hello",
                "apiVersion": API_VERSION,
                "token": token,
                "pid": std::process::id(),
            })
            .to_string()
            .into(),
        ))
        .await
        .unwrap();
    assert!(socket
        .next()
        .await
        .unwrap()
        .unwrap()
        .to_text()
        .unwrap()
        .contains("hello_ok"));
    socket
}
