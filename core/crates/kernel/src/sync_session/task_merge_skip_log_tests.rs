#![allow(clippy::unwrap_used)]

//! Tests for the rate-limited task-merge skip logging in
//! `SyncSession::pump_task_merge_batch`: the gate emits one line naming
//! every unmet condition, repeats inside the window are suppressed, and no
//! secret material reaches the log.

use std::sync::{Arc, Mutex as StdMutex};

use super::*;
use crate::sync_server::sync_server_tests::tests::MemBackend;
use ::domain::sync_contracts::sync_log;

static LOG_CAPTURED: StdMutex<Vec<String>> = StdMutex::new(Vec::new());

fn capture_log(_level: sync_log::Level, line: &str) {
    LOG_CAPTURED.lock().unwrap().push(line.to_owned());
}

struct StubTransport;

#[async_trait::async_trait]
impl SyncTransport for StubTransport {
    async fn start(&self, _event_tx: mpsc::UnboundedSender<TransportEvent>) -> Result<(), String> {
        Ok(())
    }

    fn send(&self, _message: LanSyncMessage) -> Result<(), String> {
        Ok(())
    }

    async fn stop(&self) {}
}

fn session(auth_secret: Option<String>) -> Arc<SyncSession> {
    let backend = Arc::new(MemBackend::new());
    let storage = backend as Arc<dyn SyncRuntimeStorage>;
    SyncSession::with_transport(
        storage,
        SyncSessionConfig {
            relay_url: String::new(),
            relay_api_key: None,
            space_id: "space".into(),
            device_id: "local".into(),
            device_name: "Local".into(),
            auth_secret,
        },
        Arc::new(StubTransport),
    )
}

async fn insert_peer(
    session: &SyncSession,
    device_id: &str,
    authenticated: bool,
    capabilities: &[ProtocolCapability],
) {
    let negotiated = NegotiatedProtocol {
        version: 1,
        capabilities: capabilities.iter().copied().collect(),
    };
    session.peers.lock().await.insert(
        device_id.to_string(),
        SyncPeerState {
            device_name: "Peer".into(),
            platform: None,
            app_version: None,
            authenticated,
            negotiated_protocol: Some(negotiated),
        },
    );
}

#[tokio::test]
async fn gate_logs_unmet_conditions_and_rate_limits_repeats() {
    let session = session(Some("canary-auth-secret-7f3a9c".into()));
    // Authenticated peer with the capability negotiated; the relay
    // transport has no registry coordinator, so the registry is not ready.
    insert_peer(
        &session,
        "peer",
        true,
        &[
            ProtocolCapability::RegistryHistoryV1,
            ProtocolCapability::TaskMergeBootstrapV2,
        ],
    )
    .await;

    let previous = sync_log::swap_sink(capture_log);
    session.pump_task_merge_batch("peer").await.unwrap();
    session.pump_task_merge_batch("peer").await.unwrap();
    sync_log::swap_sink(previous);

    let lines = LOG_CAPTURED.lock().unwrap();
    assert_eq!(lines.len(), 1, "the repeat inside the window is suppressed");
    let line = &lines[0];
    assert!(line.starts_with("[SyncSession]"));
    assert!(line.contains("reasons=registry_not_ready"));
    assert!(!line.contains("not_authenticated"));
    assert!(!line.contains("task_merge_bootstrap_v2_not_negotiated"));
    assert!(!line.contains("canary-auth-secret-7f3a9c"));
}

#[tokio::test]
async fn gate_logs_all_unmet_conditions_together() {
    let session = session(None);
    insert_peer(&session, "peer", false, &[]).await;

    let previous = sync_log::swap_sink(capture_log);
    session.pump_task_merge_batch("peer").await.unwrap();
    sync_log::swap_sink(previous);

    let lines = LOG_CAPTURED.lock().unwrap();
    assert_eq!(lines.len(), 1);
    let line = &lines[0];
    assert!(line.contains("not_authenticated"));
    assert!(line.contains("registry_not_ready"));
    assert!(line.contains("task_merge_bootstrap_v2_not_negotiated"));
}
