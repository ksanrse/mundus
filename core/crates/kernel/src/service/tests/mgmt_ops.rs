//! Management origin API (`sync.node.op`) and the target-side executor
//! bridge (`service/sync/mgmt/executor.rs`): request surface, fail-fast
//! envelopes, and the wrapped-handler mapping.

use super::*;
use crate::service::sync::mgmt_executor;
use ::domain::sync_contracts::wire::{MgmtParamsWire, MgmtPolicySetWire, SyncPolicyRuleWire};

fn policy_params(filter: Value) -> MgmtParamsWire {
    MgmtParamsWire {
        policy: Some(MgmtPolicySetWire {
            profile_id: "phone".to_string(),
            name: "Phone".to_string(),
            active: true,
            expected_revision: None,
            rules: vec![SyncPolicyRuleWire {
                resource_kind: "type".to_string(),
                resource_id: "core.note".to_string(),
                mode: ::domain::selective_sync::SyncMode::Full,
                filter,
            }],
        }),
        ..MgmtParamsWire::default()
    }
}

#[test]
fn sync_node_op_request_decodes_with_closed_params() {
    let request = serde_json::from_value::<Request>(json!({
        "operation": "sync.node.op",
        "node": "device-b",
        "op": "sync.policy.set",
        "params": {
            "policy": {
                "profile_id": "phone",
                "name": "Phone",
                "active": true,
                "expected_revision": 2,
                "rules": [{
                    "resourceKind": "type",
                    "resourceId": "core.note",
                    "mode": "full",
                    "filter": {"version": 1}
                }]
            }
        }
    }))
    .expect("sync.node.op decodes");
    let Request::NodeOp { node, op, params } = request else {
        panic!("expected NodeOp, got {request:?}");
    };
    assert_eq!(node, "device-b");
    assert_eq!(op, "sync.policy.set");
    let policy = params.policy.expect("policy params decode");
    assert_eq!(policy.profile_id, "phone");
    assert_eq!(policy.expected_revision, Some(2));
    assert_eq!(policy.rules.len(), 1);
}

#[test]
fn sync_node_op_request_rejects_fields_outside_the_closed_surface() {
    // The params bag is closed: unknown fields fail deserialization.
    assert!(serde_json::from_value::<Request>(json!({
        "operation": "sync.node.op",
        "node": "device-b",
        "op": "status",
        "params": {"smuggled": true}
    }))
    .is_err());
    // Top-level parameter names are allowlisted per operation as well.
    let mut envelope = serde_json::Map::new();
    envelope.insert("node".to_string(), json!("device-b"));
    envelope.insert("op".to_string(), json!("status"));
    envelope.insert("bogus".to_string(), json!(1));
    assert!(
        crate::service::definitions::reject_unknown_parameters("sync.node.op", &envelope).is_err()
    );
}

#[tokio::test]
async fn node_op_without_sync_running_answers_peer_offline() {
    let fixture = service_fixture();
    let state = fixture.state.clone();
    initialize_test_database(&state, fixture.db_path().to_string_lossy().into_owned())
        .await
        .expect("initialize service database");

    let envelope = handle_node_op(
        &state,
        "device-b".to_string(),
        "status",
        MgmtParamsWire::default(),
    )
    .await
    .expect("the handler always answers with an envelope");
    assert_eq!(envelope["ok"], json!(false));
    assert_eq!(envelope["error"], json!("peer_offline"));

    // The backward-compatible status entry point answers the same way.
    let envelope = handle_node_status(&state, "device-b".to_string(), None)
        .await
        .expect("the handler always answers with an envelope");
    assert_eq!(envelope["ok"], json!(false));
    assert_eq!(envelope["error"], json!("peer_offline"));
}

#[tokio::test]
async fn node_op_fail_fast_refusals_happen_before_any_frame_is_sent() {
    let fixture = service_fixture();
    let state = fixture.state.clone();
    initialize_test_database(&state, fixture.db_path().to_string_lossy().into_owned())
        .await
        .expect("initialize service database");
    let captured = setup_sync_with_capturing_transport(&state).await;

    // An operation outside the allowlist...
    let envelope = handle_node_op(
        &state,
        "device-b".to_string(),
        "reboot",
        MgmtParamsWire::default(),
    )
    .await
    .expect("envelope");
    assert_eq!(envelope["error"], json!("unknown_operation"));

    // ...parameters outside the operation matrix...
    let envelope = handle_node_op(
        &state,
        "device-b".to_string(),
        "status",
        MgmtParamsWire {
            device_id: Some("device-c".to_string()),
            ..MgmtParamsWire::default()
        },
    )
    .await
    .expect("envelope");
    assert_eq!(envelope["error"], json!("bad_request"));

    // ...and a known operation against an unknown target fails closed at the
    // precheck — all without a single frame on the wire.
    let envelope = handle_node_op(
        &state,
        "device-b".to_string(),
        "sync.peers",
        MgmtParamsWire::default(),
    )
    .await
    .expect("envelope");
    assert_eq!(envelope["error"], json!("peer_offline"));

    assert!(
        captured.lock().await.is_empty(),
        "no management frame may be sent for a refused request"
    );
    handle_request(&state, Request::StopSync).await.unwrap();
}

#[tokio::test]
async fn executor_wraps_the_policy_handlers_with_local_validation() {
    let fixture = service_fixture();
    let state = fixture.state.clone();
    initialize_test_database(&state, fixture.db_path().to_string_lossy().into_owned())
        .await
        .expect("initialize service database");
    get_db_handle(&state)
        .expect("db handle")
        .set_local_sync_key_value(
            crate::db::CommandContext::engine(),
            crate::db::DEVICE_REGISTRY_LOCAL_DEVICE_ID_KEY.into(),
            "device-b".into(),
        )
        .await
        .expect("local device id");
    let exec = mgmt_executor(Arc::clone(&state));

    let set = exec(
        "sync.policy.set".to_string(),
        policy_params(json!({
            "version": 1,
            "where": {"exists": {"field": "title", "value": true}}
        })),
    )
    .await
    .expect("policy set wraps the local handler");
    assert_eq!(set["profileId"], json!("phone"));

    let get = exec("sync.policy.get".to_string(), MgmtParamsWire::default())
        .await
        .expect("policy get wraps the local handler");
    assert_eq!(get["profileId"], json!("phone"));
    assert_eq!(get["deviceId"], json!("device-b"));

    // Validation is the local op's: an unparseable filter is refused...
    assert!(
        exec("sync.policy.set".to_string(), policy_params(json!("nope")))
            .await
            .is_err()
    );
    // ...and so is an excessive rule count.
    let mut many = policy_params(json!({"version": 1}));
    if let Some(policy) = many.policy.as_mut() {
        policy.rules = (0..300)
            .map(|index| SyncPolicyRuleWire {
                resource_kind: "type".to_string(),
                resource_id: format!("core.note.{index}"),
                mode: ::domain::selective_sync::SyncMode::Full,
                filter: json!({"version": 1}),
            })
            .collect();
    }
    assert!(exec("sync.policy.set".to_string(), many).await.is_err());
}

#[tokio::test]
async fn executor_wraps_the_diagnostics_reads() {
    let fixture = service_fixture();
    let state = fixture.state.clone();
    initialize_test_database(&state, fixture.db_path().to_string_lossy().into_owned())
        .await
        .expect("initialize service database");
    let exec = mgmt_executor(Arc::clone(&state));

    let storage = exec("diag.storage".to_string(), MgmtParamsWire::default())
        .await
        .expect("storage breakdown wraps the local handler");
    assert!(
        storage.is_array() || storage.is_object(),
        "unexpected breakdown shape: {storage}"
    );

    let summary = exec(
        "diag.summary".to_string(),
        MgmtParamsWire {
            bindings: Some(vec![::domain::types::UsageTimeBinding {
                binding_id: "b1".to_string(),
                binding_name: "Game".to_string(),
                match_type: "process".to_string(),
                match_value: "game.exe".to_string(),
            }]),
            ..MgmtParamsWire::default()
        },
    )
    .await
    .expect("diag summary composes the read-only handlers");
    assert!(summary.get("usage_summary").is_some());
    assert!(summary.get("running_time").is_some());

    // The bridge refuses defensively what the parameter matrix already
    // refuses on the wire, and unknown operations have no binding.
    assert!(
        exec("diag.conflicts".to_string(), MgmtParamsWire::default())
            .await
            .is_err()
    );
    assert!(exec("reboot".to_string(), MgmtParamsWire::default())
        .await
        .is_err());
}

#[tokio::test]
async fn executor_wraps_the_device_revocation_handlers() {
    let fixture = service_fixture();
    let state = fixture.state.clone();
    initialize_test_database(&state, fixture.db_path().to_string_lossy().into_owned())
        .await
        .expect("initialize service database");
    get_db_handle(&state)
        .expect("db handle")
        .set_local_sync_key_value(
            crate::db::CommandContext::engine(),
            crate::db::DEVICE_REGISTRY_LOCAL_DEVICE_ID_KEY.into(),
            "device-b".into(),
        )
        .await
        .expect("local device id");
    get_db_handle(&state)
        .expect("db handle")
        .enroll_paired_device(
            crate::db::CommandContext::engine(),
            crate::db::EnrollPairedDeviceCommand::new(
                "device-b".into(),
                "device-c".into(),
                ::net::iroh::SecretKey::generate().public().to_string(),
            ),
        )
        .await
        .expect("enroll the disable target");
    let exec = mgmt_executor(Arc::clone(&state));

    // A missing or malformed device id never reaches the handler.
    assert!(
        exec("devices.disable".to_string(), MgmtParamsWire::default())
            .await
            .is_err()
    );
    assert!(exec(
        "devices.disable".to_string(),
        MgmtParamsWire {
            device_id: Some("  padded  ".to_string()),
            ..MgmtParamsWire::default()
        }
    )
    .await
    .is_err());

    // A valid id appends the registry disable event through the local handler.
    let event = exec(
        "devices.disable".to_string(),
        MgmtParamsWire {
            device_id: Some("device-c".to_string()),
            ..MgmtParamsWire::default()
        },
    )
    .await
    .expect("disable wraps the registry handler");
    assert!(event.is_object(), "expected a registry event, got {event}");

    // Decline reaches the wrapped handler, which refuses without a pending
    // pairing (no sync runtime in this fixture).
    assert!(exec(
        "sync.pair.decline".to_string(),
        MgmtParamsWire {
            device_id: Some("device-c".to_string()),
            ..MgmtParamsWire::default()
        }
    )
    .await
    .is_err());
}

/// One recorded run request: the id, the version and the optional data input.
type RecordedCall = (String, String, Option<Value>);

/// A stub connector runtime recording the requests it receives — proves the
/// executor seam without pulling the JS runtime into the kernel tests.
#[derive(Clone, Default)]
struct StubConnectors {
    calls: Arc<std::sync::Mutex<Vec<RecordedCall>>>,
}

impl crate::service::ConnectorRuntimeHost for StubConnectors {
    fn run(
        &self,
        id: String,
        version: String,
        input: Option<Value>,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Value, String>> + Send>> {
        let calls = Arc::clone(&self.calls);
        Box::pin(async move {
            calls
                .lock()
                .expect("calls lock")
                .push((id.clone(), version.clone(), input));
            Ok(json!({ "ran": id, "version": version }))
        })
    }
}

fn connector_params(id: &str, version: &str) -> MgmtParamsWire {
    MgmtParamsWire {
        connector_id: Some(id.to_string()),
        connector_version: Some(version.to_string()),
        ..MgmtParamsWire::default()
    }
}

#[tokio::test]
async fn executor_delegates_connector_run_to_the_host_wired_runtime() {
    let fixture = service_fixture();
    let state = fixture.state.clone();
    initialize_test_database(&state, fixture.db_path().to_string_lossy().into_owned())
        .await
        .expect("initialize service database");
    let exec = mgmt_executor(Arc::clone(&state));

    // Unwired: the target refuses the operation instead of failing open.
    let error = exec(
        "connectors.run".to_string(),
        connector_params("hello", "0.1.0"),
    )
    .await
    .expect_err("an unwired runtime must refuse");
    assert!(error.contains("not wired"), "unexpected refusal: {error}");

    // Wired: the host runtime receives exactly the id+version pair and its
    // result passes through as the response payload.
    let stub = StubConnectors::default();
    *state
        .connectors
        .lock()
        .unwrap_or_else(|error| error.into_inner()) = Some(Arc::new(stub.clone()));
    let value = exec(
        "connectors.run".to_string(),
        connector_params("hello", "0.1.0"),
    )
    .await
    .expect("the wired runtime executes");
    assert_eq!(value, json!({ "ran": "hello", "version": "0.1.0" }));
    assert_eq!(
        stub.calls.lock().expect("calls lock").as_slice(),
        &[("hello".to_string(), "0.1.0".to_string(), None)]
    );

    // The optional data input is forwarded to the host runtime verbatim.
    let input = json!({ "fileName": "workouts.csv", "text": "run,1500" });
    let value = exec(
        "connectors.run".to_string(),
        MgmtParamsWire {
            input: Some(input.clone()),
            ..connector_params("hello", "0.1.0")
        },
    )
    .await
    .expect("the wired runtime executes with input");
    assert_eq!(value, json!({ "ran": "hello", "version": "0.1.0" }));
    assert_eq!(
        stub.calls.lock().expect("calls lock").as_slice(),
        &[
            ("hello".to_string(), "0.1.0".to_string(), None),
            ("hello".to_string(), "0.1.0".to_string(), Some(input))
        ]
    );

    // The bridge still refuses what the parameter matrix refuses on the
    // wire, and unknown operations have no binding.
    assert!(
        exec("connectors.run".to_string(), MgmtParamsWire::default())
            .await
            .is_err()
    );
    assert!(exec(
        "connectors.install".to_string(),
        connector_params("hello", "0.1.0")
    )
    .await
    .is_err());
}
