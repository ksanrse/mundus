// Target-side flow tests for the management protocol: the
// validate-execute-answer path through the wired executor bridge.
// Kept in a separate file to stay under the source-size limit.

use std::time::Instant;

use super::*;

// ---------------------------------------------------------------------------
// Target-side flow: validate-execute-answer through the wired executor.
// ---------------------------------------------------------------------------

use std::collections::BTreeSet;

use crate::db::SqliteStorageBackend;

fn authorized_mgmt_peer() -> SyncPeerState {
    SyncPeerState {
        device_name: "Origin".to_string(),
        platform: None,
        app_version: None,
        authenticated: true,
        negotiated_protocol: Some(NegotiatedProtocol {
            version: 1,
            capabilities: BTreeSet::from([ProtocolCapability::MgmtV1]),
        }),
    }
}

struct TargetFixture {
    session: Arc<SyncSession>,
    backend: Arc<SqliteStorageBackend>,
    // Field order is teardown order: the session and backend drop before the
    // temp dir, and `teardown` closes the SQLite actor before either drops.
    _database: ::store::test_support::TestDatabase,
}

impl TargetFixture {
    async fn new(device_id: &str) -> Self {
        let database = ::store::test_support::TestDatabase::create().expect("test database");
        let backend = Arc::new(
            SqliteStorageBackend::open_for_test(database.path().to_string_lossy().into_owned())
                .await
                .expect("open test storage"),
        );
        backend.set_device_id(device_id).unwrap();
        let session = SyncSession::new(
            backend.clone(),
            SyncSessionConfig {
                relay_url: String::new(),
                relay_api_key: None,
                space_id: "test-space".to_string(),
                device_id: device_id.to_string(),
                device_name: "Target".to_string(),
                auth_secret: None,
            },
        );
        Self {
            session,
            backend,
            _database: database,
        }
    }

    fn authorize(&self, from: &str) -> &Self {
        self.session
            .peers
            .try_lock()
            .expect("no concurrent peer lock")
            .insert(from.to_string(), authorized_mgmt_peer());
        self
    }

    async fn teardown(self) {
        self.backend
            .shutdown_for_test(Instant::now() + Duration::from_secs(5))
            .await
            .expect("storage shutdown");
    }
}

type RecordedCalls = Arc<Mutex<Vec<(String, MgmtParamsWire)>>>;

fn recording_executor(calls: RecordedCalls) -> MgmtExecutorCallback {
    Arc::new(move |operation: String, params: MgmtParamsWire| {
        let calls = Arc::clone(&calls);
        Box::pin(async move {
            calls.lock().await.push((operation, params));
            Ok(json!({ "executed": true }))
        })
    })
}

async fn deliver_request(
    session: &SyncSession,
    from: &str,
    request_id: &str,
    operation: &str,
    params: MgmtParamsWire,
) {
    session
        .handle_mgmt_request(
            from,
            request_id.to_string(),
            session.config.device_id.clone(),
            from.to_string(),
            operation.to_string(),
            params,
            unix_ms_now() + 60_000,
        )
        .await;
}

#[tokio::test]
async fn target_executes_an_allowlisted_operation_through_the_wired_executor() {
    let fixture = TargetFixture::new("device-b").await;
    fixture.authorize("device-a");
    let calls: RecordedCalls = Arc::new(Mutex::new(Vec::new()));
    fixture
        .session
        .set_mgmt_executor(recording_executor(Arc::clone(&calls)))
        .await;

    deliver_request(
        &fixture.session,
        "device-a",
        "req-1",
        "sync.peers",
        MgmtParamsWire::default(),
    )
    .await;

    let calls = calls.lock().await;
    assert_eq!(calls.len(), 1, "the wrapped handler must run exactly once");
    assert_eq!(calls[0].0, "sync.peers");
    drop(calls);
    // The successful result is cached for idempotent re-answers.
    let cached = fixture
        .session
        .mgmt_cache
        .lock()
        .await
        .get("device-a", "req-1", Instant::now());
    assert_eq!(
        cached.and_then(|result| result.payload),
        Some(json!({ "executed": true }))
    );
    fixture.teardown().await;
}

#[tokio::test]
async fn target_refuses_an_unauthorized_sender_before_executing() {
    let fixture = TargetFixture::new("device-b").await;
    let calls: RecordedCalls = Arc::new(Mutex::new(Vec::new()));
    fixture
        .session
        .set_mgmt_executor(recording_executor(Arc::clone(&calls)))
        .await;

    deliver_request(
        &fixture.session,
        "stranger",
        "req-1",
        "sync.peers",
        MgmtParamsWire::default(),
    )
    .await;

    assert!(calls.lock().await.is_empty());
    assert!(fixture
        .session
        .mgmt_cache
        .lock()
        .await
        .get("stranger", "req-1", Instant::now())
        .is_none());
    fixture.teardown().await;
}

#[tokio::test]
async fn target_refuses_operations_outside_the_allowlist() {
    let fixture = TargetFixture::new("device-b").await;
    fixture.authorize("device-a");
    let calls: RecordedCalls = Arc::new(Mutex::new(Vec::new()));
    fixture
        .session
        .set_mgmt_executor(recording_executor(Arc::clone(&calls)))
        .await;

    deliver_request(
        &fixture.session,
        "device-a",
        "req-1",
        "reboot",
        MgmtParamsWire::default(),
    )
    .await;

    assert!(calls.lock().await.is_empty());
    fixture.teardown().await;
}

#[tokio::test]
async fn target_refuses_parameters_outside_the_operation_matrix() {
    let fixture = TargetFixture::new("device-b").await;
    fixture.authorize("device-a");
    let calls: RecordedCalls = Arc::new(Mutex::new(Vec::new()));
    fixture
        .session
        .set_mgmt_executor(recording_executor(Arc::clone(&calls)))
        .await;

    // `devices.disable` without its required device_id...
    deliver_request(
        &fixture.session,
        "device-a",
        "req-1",
        "devices.disable",
        MgmtParamsWire::default(),
    )
    .await;
    // ...and `status` with a smuggled device_id are both refused.
    deliver_request(
        &fixture.session,
        "device-a",
        "req-2",
        "status",
        MgmtParamsWire {
            device_id: Some("device-c".to_string()),
            ..MgmtParamsWire::default()
        },
    )
    .await;

    assert!(calls.lock().await.is_empty());
    fixture.teardown().await;
}

#[tokio::test]
async fn target_answers_a_duplicate_request_id_from_the_cache_without_reexecuting() {
    let fixture = TargetFixture::new("device-b").await;
    fixture.authorize("device-a");
    let calls: RecordedCalls = Arc::new(Mutex::new(Vec::new()));
    fixture
        .session
        .set_mgmt_executor(recording_executor(Arc::clone(&calls)))
        .await;

    for _ in 0..2 {
        deliver_request(
            &fixture.session,
            "device-a",
            "req-dup",
            "sync.peers",
            MgmtParamsWire::default(),
        )
        .await;
    }

    assert_eq!(
        calls.lock().await.len(),
        1,
        "a duplicate request_id must not re-execute the operation"
    );
    fixture.teardown().await;
}

#[tokio::test]
async fn target_acknowledges_lifecycle_operations_then_executes_detached() {
    let fixture = TargetFixture::new("device-b").await;
    fixture.authorize("device-a");
    let calls: RecordedCalls = Arc::new(Mutex::new(Vec::new()));
    fixture
        .session
        .set_mgmt_executor(recording_executor(Arc::clone(&calls)))
        .await;

    deliver_request(
        &fixture.session,
        "device-a",
        "req-1",
        "sync.stop",
        MgmtParamsWire::default(),
    )
    .await;

    // The acknowledgement is cached before the detached execution runs.
    let cached = fixture
        .session
        .mgmt_cache
        .lock()
        .await
        .get("device-a", "req-1", Instant::now());
    assert_eq!(
        cached.and_then(|result| result.payload),
        Some(json!({ "accepted": true }))
    );

    // The detached task runs the executor shortly after the acknowledgement.
    let deadline = Instant::now() + Duration::from_secs(5);
    while calls.lock().await.is_empty() && Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let calls = calls.lock().await;
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].0, "sync.stop");
    drop(calls);
    fixture.teardown().await;
}

#[tokio::test]
async fn target_refuses_execution_when_no_executor_is_wired() {
    let fixture = TargetFixture::new("device-b").await;
    fixture.authorize("device-a");

    deliver_request(
        &fixture.session,
        "device-a",
        "req-1",
        "sync.peers",
        MgmtParamsWire::default(),
    )
    .await;

    // The refusal is not cached: wiring an executor later must not replay it.
    assert!(fixture
        .session
        .mgmt_cache
        .lock()
        .await
        .get("device-a", "req-1", Instant::now())
        .is_none());
    fixture.teardown().await;
}

/// Pause freezes the data plane while the management channel keeps answering;
/// resume unfreezes it. The outbound gate is observable here: without a
/// transport session a live broadcast fails, so a paused session returning
/// `Ok` proves the gate actually suppressed the send.
#[tokio::test]
async fn pause_freezes_the_data_plane_while_management_keeps_answering() {
    let fixture = TargetFixture::new("device-b").await;
    fixture.authorize("device-a");
    let session = &fixture.session;

    let entity = || SyncEntity {
        entity_type: "object".to_string(),
        id: "obj-1".to_string(),
        data: serde_json::Map::new(),
        hlc: "2026-10-09T00:00:00.000Z:000001:device-b".to_string(),
        deleted: None,
        origin_device_id: None,
        origin_seq: None,
    };

    // Sanity: with the data plane running and no transport session, a live
    // broadcast fails — the gate below is what changes this to `Ok`.
    assert!(session.broadcast_live_change(entity()).await.is_err());

    deliver_request(
        session,
        "device-a",
        "req-pause",
        "sync.pause",
        MgmtParamsWire::default(),
    )
    .await;
    assert!(session.data_plane_paused());
    let cached = session
        .mgmt_cache
        .lock()
        .await
        .get("device-a", "req-pause", Instant::now());
    assert_eq!(
        cached.and_then(|result| result.payload),
        Some(json!({ "paused": true }))
    );

    // Outbound data sends are suppressed while paused...
    assert!(session.broadcast_live_change(entity()).await.is_ok());

    // ...but the management channel keeps answering on the same session, and
    // status reports the pause.
    deliver_request(
        session,
        "device-a",
        "req-status",
        "status",
        MgmtParamsWire::default(),
    )
    .await;
    let cached = session
        .mgmt_cache
        .lock()
        .await
        .get("device-a", "req-status", Instant::now());
    let status = cached
        .and_then(|result| result.status)
        .expect("status answer while paused");
    assert!(status.paused);
    assert!(status.running);

    deliver_request(
        session,
        "device-a",
        "req-resume",
        "sync.resume",
        MgmtParamsWire::default(),
    )
    .await;
    assert!(!session.data_plane_paused());
    let cached = session
        .mgmt_cache
        .lock()
        .await
        .get("device-a", "req-resume", Instant::now());
    assert_eq!(
        cached.and_then(|result| result.payload),
        Some(json!({ "resumed": true }))
    );

    // The gate is open again: the same broadcast fails without a transport.
    assert!(session.broadcast_live_change(entity()).await.is_err());

    deliver_request(
        session,
        "device-a",
        "req-status-2",
        "status",
        MgmtParamsWire::default(),
    )
    .await;
    let cached = session
        .mgmt_cache
        .lock()
        .await
        .get("device-a", "req-status-2", Instant::now());
    let status = cached
        .and_then(|result| result.status)
        .expect("status answer after resume");
    assert!(!status.paused);

    fixture.teardown().await;
}
