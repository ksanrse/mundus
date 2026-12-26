//! End-to-end `connectors.import.*` over the management channel between two
//! fully paired services on iroh loopback, with a stub host runtime on the
//! target (the real QuickJS-backed streaming runtime is exercised in the
//! mundus-node integration tests; here the wire path, the parameter matrix
//! and the fail-closed refusals are what matter).

use super::*;
use ::domain::sync_contracts::wire::MgmtParamsWire;

/// The mgmt_v1 capability is only negotiated on HMAC-authenticated offers,
/// so both endpoints run with a shared auth secret — the same arrangement
/// the other mgmt pairing tests use.
const MGMT_TEST_SECRET: &str = "connectors-import-test-secret";

fn secret_iroh_params(device_id: &str, name: &str) -> StartSyncParams {
    StartSyncParams {
        auth_secret: Some(MGMT_TEST_SECRET.to_string()),
        ..iroh_params(device_id, name, None)
    }
}

/// One recorded import request, as a compact string for assertions.
type RecordedCall = String;

/// A stub connector runtime: answers the import ops with canned
/// contract-v3 shapes and records every call; refuses the import id
/// `ghost` the way the real runtime refuses an unknown session.
#[derive(Clone, Default)]
struct StubImportRuntime {
    calls: Arc<std::sync::Mutex<Vec<RecordedCall>>>,
}

impl crate::service::ConnectorRuntimeHost for StubImportRuntime {
    fn run(
        &self,
        _id: String,
        _version: String,
        _input: Option<Value>,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Value, String>> + Send>> {
        Box::pin(async { Ok(json!({ "ran": true })) })
    }

    fn import_begin(
        &self,
        id: String,
        version: String,
        file_name: String,
        total_bytes: u64,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Value, String>> + Send>> {
        let calls = Arc::clone(&self.calls);
        Box::pin(async move {
            calls
                .lock()
                .expect("calls lock")
                .push(format!("begin:{id}:{version}:{file_name}:{total_bytes}"));
            Ok(json!({ "importId": "imp-1", "windowBytes": 262144 }))
        })
    }

    fn import_chunk(
        &self,
        import_id: String,
        seq: u64,
        text: String,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Value, String>> + Send>> {
        let calls = Arc::clone(&self.calls);
        Box::pin(async move {
            calls
                .lock()
                .expect("calls lock")
                .push(format!("chunk:{import_id}:{seq}:{}", text.len()));
            if import_id == "ghost" {
                return Err("import session \"ghost\" is not found".to_string());
            }
            Ok(json!({ "ack": seq, "receivedBytes": text.len() }))
        })
    }

    fn import_finish(
        &self,
        import_id: String,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Value, String>> + Send>> {
        let calls = Arc::clone(&self.calls);
        Box::pin(async move {
            calls
                .lock()
                .expect("calls lock")
                .push(format!("finish:{import_id}"));
            Ok(json!({ "ok": true, "counts": { "rows": 2 }, "items": [] }))
        })
    }

    fn import_cancel(
        &self,
        import_id: String,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Value, String>> + Send>> {
        let calls = Arc::clone(&self.calls);
        Box::pin(async move {
            calls
                .lock()
                .expect("calls lock")
                .push(format!("cancel:{import_id}"));
            Ok(json!({ "cancelled": true }))
        })
    }

    fn import_status(
        &self,
        import_id: String,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Value, String>> + Send>> {
        let calls = Arc::clone(&self.calls);
        Box::pin(async move {
            calls
                .lock()
                .expect("calls lock")
                .push(format!("status:{import_id}"));
            Ok(json!({ "state": "receiving", "receivedBytes": 8, "nextSeq": 1 }))
        })
    }
}

fn begin_params() -> MgmtParamsWire {
    MgmtParamsWire {
        connector_id: Some("importer".to_string()),
        connector_version: Some("1.0.0".to_string()),
        file_name: Some("workouts.csv".to_string()),
        total_bytes: Some(1024),
        ..MgmtParamsWire::default()
    }
}

fn chunk_params(import_id: &str, seq: u64, text: &str) -> MgmtParamsWire {
    MgmtParamsWire {
        import_id: Some(import_id.to_string()),
        seq: Some(seq),
        text: Some(text.to_string()),
        ..MgmtParamsWire::default()
    }
}

fn session_params(import_id: &str) -> MgmtParamsWire {
    MgmtParamsWire {
        import_id: Some(import_id.to_string()),
        ..MgmtParamsWire::default()
    }
}

/// Pair two services and wire the stub runtime on the target.
async fn paired_with_stub() -> (ServiceFixture, ServiceFixture, StubImportRuntime) {
    let fixture_a = service_fixture();
    let fixture_b = service_fixture();
    let state_a = fixture_a.state.clone();
    let state_b = fixture_b.state.clone();
    init_device(&state_a, &fixture_a.dir).await;
    init_device(&state_b, &fixture_b.dir).await;
    for (state, device_id, name) in [
        (&state_a, "device-a", "Device A"),
        (&state_b, "device-b", "Device B"),
    ] {
        handle_request(
            state,
            Request::StartSync(secret_iroh_params(device_id, name)),
        )
        .await
        .expect("start iroh sync with the mgmt secret");
    }
    let ticket = ticket_of(&state_a).await;
    let reply = handle_request(
        &state_b,
        Request::ConnectWithPairingCode {
            pairing_code: ticket,
            bind: SyncBind::Loopback,
        },
    )
    .await
    .expect("connect_with_pairing_code must not fail while consent is pending");
    assert_eq!(reply["status"].as_str(), Some("pending"));
    wait_until("A sees B's consent request", async || {
        pending_request(&snapshot(&state_a).await, "device-b").is_some()
    })
    .await;
    handle_request(
        &state_a,
        Request::AcceptPairing {
            device_id: "device-b".into(),
        },
    )
    .await
    .expect("accept existing Iroh peer");
    wait_until("both devices online", async || {
        peer_online(&snapshot(&state_a).await, "device-b")
            && peer_online(&snapshot(&state_b).await, "device-a")
    })
    .await;
    wait_until("registry admission ready both ways", async || {
        registry_ready_for(&state_a, "device-b").await
            && registry_ready_for(&state_b, "device-a").await
    })
    .await;
    let stub = StubImportRuntime::default();
    *state_b
        .connectors
        .lock()
        .unwrap_or_else(|error| error.into_inner()) = Some(Arc::new(stub.clone()));
    (fixture_a, fixture_b, stub)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn remote_import_ops_delegate_to_the_target_and_answer() {
    let (fixture_a, fixture_b, stub) = paired_with_stub().await;
    let state_a = fixture_a.state.clone();
    let state_b = fixture_b.state.clone();

    let op = |op: &str, params: MgmtParamsWire| Request::NodeOp {
        node: "device-b".to_string(),
        op: op.to_string(),
        params,
    };

    // begin → the target issues the session id and the window size.
    let begun = handle_request(&state_a, op("connectors.import.begin", begin_params()))
        .await
        .expect("begin envelope");
    assert_eq!(begun["ok"], json!(true), "{begun}");
    assert_eq!(begun["payload"]["importId"], json!("imp-1"), "{begun}");
    assert_eq!(begun["payload"]["windowBytes"], json!(262144), "{begun}");

    // chunk → the window is applied on the target and acked.
    let chunked = handle_request(
        &state_a,
        op(
            "connectors.import.chunk",
            chunk_params("imp-1", 0, "run,1500"),
        ),
    )
    .await
    .expect("chunk envelope");
    assert_eq!(chunked["ok"], json!(true), "{chunked}");
    assert_eq!(chunked["payload"]["ack"], json!(0), "{chunked}");
    assert_eq!(chunked["payload"]["receivedBytes"], json!(8), "{chunked}");

    // status → resume coordinates for the manager.
    let status = handle_request(
        &state_a,
        op("connectors.import.status", session_params("imp-1")),
    )
    .await
    .expect("status envelope");
    assert_eq!(status["ok"], json!(true), "{status}");
    assert_eq!(status["payload"]["nextSeq"], json!(1), "{status}");

    // finish → the entry result passes through.
    let finished = handle_request(
        &state_a,
        op("connectors.import.finish", session_params("imp-1")),
    )
    .await
    .expect("finish envelope");
    assert_eq!(finished["ok"], json!(true), "{finished}");
    assert_eq!(
        finished["payload"]["counts"]["rows"],
        json!(2),
        "{finished}"
    );

    // cancel → the session is aborted on the target.
    let cancelled = handle_request(
        &state_a,
        op("connectors.import.cancel", session_params("imp-1")),
    )
    .await
    .expect("cancel envelope");
    assert_eq!(cancelled["ok"], json!(true), "{cancelled}");
    assert_eq!(
        cancelled["payload"]["cancelled"],
        json!(true),
        "{cancelled}"
    );

    assert_eq!(
        stub.calls.lock().expect("calls lock").as_slice(),
        &[
            "begin:importer:1.0.0:workouts.csv:1024".to_string(),
            "chunk:imp-1:0:8".to_string(),
            "status:imp-1".to_string(),
            "finish:imp-1".to_string(),
            "cancel:imp-1".to_string(),
        ]
    );

    handle_request(&state_a, Request::StopSync).await.unwrap();
    handle_request(&state_b, Request::StopSync).await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn remote_import_refusals_fail_closed() {
    let (fixture_a, fixture_b, stub) = paired_with_stub().await;
    let state_a = fixture_a.state.clone();
    let state_b = fixture_b.state.clone();

    let op = |op: &str, params: MgmtParamsWire| Request::NodeOp {
        node: "device-b".to_string(),
        op: op.to_string(),
        params,
    };

    // The target's refusal detail rides back next to the stable code.
    let ghost = handle_request(
        &state_a,
        op("connectors.import.chunk", chunk_params("ghost", 0, "x")),
    )
    .await
    .expect("ghost envelope");
    assert_eq!(ghost["ok"], json!(false), "{ghost}");
    assert_eq!(ghost["error"], json!("target_error"), "{ghost}");
    assert!(
        ghost["message"]
            .as_str()
            .is_some_and(|message| message.contains("not found")),
        "the target's refusal detail must reach the origin: {ghost}"
    );

    // Over the 256 KiB window the origin refuses fail-fast with
    // bad_request — no frame is sent, the target never sees it.
    let over_window = handle_request(
        &state_a,
        op(
            "connectors.import.chunk",
            chunk_params(
                "imp-1",
                0,
                &"x".repeat(::domain::sync_contracts::wire::CONNECTOR_IMPORT_WINDOW_BYTES + 1),
            ),
        ),
    )
    .await
    .expect("over-window envelope");
    assert_eq!(over_window["ok"], json!(false), "{over_window}");
    assert_eq!(over_window["error"], json!("bad_request"), "{over_window}");
    assert!(
        over_window["message"]
            .as_str()
            .is_some_and(|message| message.contains("256 KiB window")),
        "the refusal names the window: {over_window}"
    );

    // Over the 512 MiB spool cap at begin: refused the same way.
    let over_cap = handle_request(
        &state_a,
        op(
            "connectors.import.begin",
            MgmtParamsWire {
                total_bytes: Some(
                    ::domain::sync_contracts::wire::CONNECTOR_IMPORT_TOTAL_BYTES_CAP + 1,
                ),
                ..begin_params()
            },
        ),
    )
    .await
    .expect("over-cap envelope");
    assert_eq!(over_cap["ok"], json!(false), "{over_cap}");
    assert_eq!(over_cap["error"], json!("bad_request"), "{over_cap}");

    // A stranger target fails closed at the origin precheck.
    let stranger = handle_request(
        &state_a,
        Request::NodeOp {
            node: "device-c".to_string(),
            op: "connectors.import.begin".to_string(),
            params: begin_params(),
        },
    )
    .await
    .expect("stranger envelope");
    assert_eq!(stranger["ok"], json!(false), "{stranger}");
    assert_eq!(stranger["error"], json!("peer_offline"), "{stranger}");

    // Only the ghost chunk reached the target's runtime.
    assert_eq!(
        stub.calls.lock().expect("calls lock").as_slice(),
        &["chunk:ghost:0:1".to_string()]
    );

    handle_request(&state_a, Request::StopSync).await.unwrap();
    handle_request(&state_b, Request::StopSync).await.unwrap();
}
