//! Executor-bridge tests for the streaming-import ops
//! (`connectors.import.*`, contract v3): delegation to the host-wired
//! runtime, the unwired refusal and the fail-closed default on a runtime
//! without import support.

use super::*;
use crate::service::sync::mgmt_executor;
use ::domain::sync_contracts::wire::MgmtParamsWire;

/// A stub connector runtime recording the import requests it receives.
/// `run` is implemented minimally (the trait requires it); the import
/// methods answer canned contract-v3 shapes.
#[derive(Clone, Default)]
struct StubImportRuntime {
    calls: Arc<std::sync::Mutex<Vec<String>>>,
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
            Ok(json!({ "state": "receiving", "receivedBytes": 10, "nextSeq": 1 }))
        })
    }
}

/// A runtime that implements only `run` — the import methods fall back to
/// their fail-closed defaults.
#[derive(Clone, Default)]
struct RunOnlyRuntime;

impl crate::service::ConnectorRuntimeHost for RunOnlyRuntime {
    fn run(
        &self,
        _id: String,
        _version: String,
        _input: Option<Value>,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Value, String>> + Send>> {
        Box::pin(async { Ok(json!({ "ran": true })) })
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

fn session_params() -> MgmtParamsWire {
    MgmtParamsWire {
        import_id: Some("imp-1".to_string()),
        ..MgmtParamsWire::default()
    }
}

#[tokio::test]
async fn executor_delegates_import_ops_to_the_host_wired_runtime() {
    let fixture = service_fixture();
    let state = fixture.state.clone();
    initialize_test_database(&state, fixture.db_path().to_string_lossy().into_owned())
        .await
        .expect("initialize service database");
    let exec = mgmt_executor(Arc::clone(&state));

    // Unwired: every import op refuses instead of failing open.
    for (op, params) in [
        ("connectors.import.begin", begin_params()),
        ("connectors.import.finish", session_params()),
        ("connectors.import.cancel", session_params()),
        ("connectors.import.status", session_params()),
    ] {
        let error = exec(op.to_string(), params)
            .await
            .expect_err("an unwired runtime must refuse");
        assert!(error.contains("not wired"), "unexpected refusal: {error}");
    }

    // Wired: each op delegates with its exact params and the runtime's
    // result passes through as the response payload.
    let stub = StubImportRuntime::default();
    *state
        .connectors
        .lock()
        .unwrap_or_else(|error| error.into_inner()) = Some(Arc::new(stub.clone()));

    let begun = exec("connectors.import.begin".to_string(), begin_params())
        .await
        .expect("begin delegates");
    assert_eq!(begun["importId"], json!("imp-1"), "{begun}");
    assert_eq!(begun["windowBytes"], json!(262144), "{begun}");

    let chunked = exec(
        "connectors.import.chunk".to_string(),
        MgmtParamsWire {
            import_id: Some("imp-1".to_string()),
            seq: Some(0),
            text: Some("run,1500".to_string()),
            ..MgmtParamsWire::default()
        },
    )
    .await
    .expect("chunk delegates");
    assert_eq!(chunked["ack"], json!(0), "{chunked}");
    assert_eq!(chunked["receivedBytes"], json!(8), "{chunked}");

    let finished = exec("connectors.import.finish".to_string(), session_params())
        .await
        .expect("finish delegates");
    assert_eq!(finished["counts"]["rows"], json!(2), "{finished}");

    let cancelled = exec("connectors.import.cancel".to_string(), session_params())
        .await
        .expect("cancel delegates");
    assert_eq!(cancelled["cancelled"], json!(true), "{cancelled}");

    let status = exec("connectors.import.status".to_string(), session_params())
        .await
        .expect("status delegates");
    assert_eq!(status["state"], json!("receiving"), "{status}");
    assert_eq!(status["nextSeq"], json!(1), "{status}");

    assert_eq!(
        stub.calls.lock().expect("calls lock").as_slice(),
        &[
            "begin:importer:1.0.0:workouts.csv:1024".to_string(),
            "chunk:imp-1:0:8".to_string(),
            "finish:imp-1".to_string(),
            "cancel:imp-1".to_string(),
            "status:imp-1".to_string(),
        ]
    );
}

#[tokio::test]
async fn import_ops_fail_closed_on_a_runtime_without_import_support() {
    let fixture = service_fixture();
    let state = fixture.state.clone();
    initialize_test_database(&state, fixture.db_path().to_string_lossy().into_owned())
        .await
        .expect("initialize service database");
    let exec = mgmt_executor(Arc::clone(&state));
    *state
        .connectors
        .lock()
        .unwrap_or_else(|error| error.into_inner()) = Some(Arc::new(RunOnlyRuntime));

    // The trait's default import methods refuse — a host without streaming
    // import support never fails open.
    let error = exec("connectors.import.begin".to_string(), begin_params())
        .await
        .expect_err("the default import method must refuse");
    assert!(
        error.contains("not supported"),
        "unexpected refusal: {error}"
    );
    let error = exec("connectors.import.status".to_string(), session_params())
        .await
        .expect_err("the default import method must refuse");
    assert!(
        error.contains("not supported"),
        "unexpected refusal: {error}"
    );
}
