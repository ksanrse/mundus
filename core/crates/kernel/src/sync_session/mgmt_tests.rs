use std::time::Instant;

use tokio::sync::oneshot;

use super::ops::MGMT_OPERATIONS;
use super::*;

fn pending_map_with(request_id: &str, target: &str, now: Instant) -> MgmtPendingMap {
    let mut map = MgmtPendingMap::default();
    let (reply, _rx) = oneshot::channel();
    map.insert(request_id.to_string(), target.to_string(), reply, now);
    map
}

fn status_result() -> MgmtResultWire {
    MgmtResultWire {
        ok: true,
        status: Some(MgmtStatusWire {
            device_id: "device-b".to_string(),
            device_name: "B".to_string(),
            running: true,
            peers: vec![],
            paused: false,
        }),
        payload: None,
        error: None,
        message: None,
    }
}

#[test]
fn allowlist_accepts_the_documented_operations_only() {
    for operation in MGMT_OPERATIONS {
        assert!(mgmt_operation_allowed(operation), "{operation}");
    }
    assert!(!mgmt_operation_allowed("reboot"));
    assert!(!mgmt_operation_allowed(""));
    assert!(!mgmt_operation_allowed("status "));
    assert!(!mgmt_operation_allowed("sync.start "));
    // The hold fault injection stays closed without the test gate.
    assert!(!mgmt_operation_allowed(MGMT_HOLD_OPERATION));
}

#[test]
fn parameter_matrix_refuses_fields_an_operation_does_not_accept() {
    let with_device_id = MgmtParamsWire {
        device_id: Some("device-b".to_string()),
        ..MgmtParamsWire::default()
    };
    // `status` accepts no parameters at all.
    assert!(validate_mgmt_params("status", &MgmtParamsWire::default()).is_ok());
    assert!(validate_mgmt_params("status", &with_device_id).is_err());
    // `sync.peers` accepts no parameters either.
    assert!(validate_mgmt_params("sync.peers", &with_device_id).is_err());
    // The reserved per-peer policy selector is refused until the wrapped
    // kernel operations support it.
    let with_peer = MgmtParamsWire {
        peer_device_id: Some("device-c".to_string()),
        ..MgmtParamsWire::default()
    };
    assert!(validate_mgmt_params("sync.policy.get", &with_peer).is_err());
    assert!(validate_mgmt_params("sync.policy.set", &with_peer).is_err());
}

#[test]
fn parameter_matrix_enforces_required_fields() {
    // `sync.pair.decline` and `devices.disable` require a device id.
    assert!(validate_mgmt_params("sync.pair.decline", &MgmtParamsWire::default()).is_err());
    assert!(validate_mgmt_params("devices.disable", &MgmtParamsWire::default()).is_err());
    let with_device_id = MgmtParamsWire {
        device_id: Some("device-b".to_string()),
        ..MgmtParamsWire::default()
    };
    assert!(validate_mgmt_params("sync.pair.decline", &with_device_id).is_ok());
    assert!(validate_mgmt_params("devices.disable", &with_device_id).is_ok());
    // `sync.policy.set` requires the policy payload.
    assert!(validate_mgmt_params("sync.policy.set", &MgmtParamsWire::default()).is_err());
    // `diag.conflicts` requires the object id; the unit is optional.
    assert!(validate_mgmt_params("diag.conflicts", &MgmtParamsWire::default()).is_err());
    let with_object = MgmtParamsWire {
        object_id: Some("object-1".to_string()),
        ..MgmtParamsWire::default()
    };
    assert!(validate_mgmt_params("diag.conflicts", &with_object).is_ok());
    // `diag.summary` takes only optional range/binding parameters.
    assert!(validate_mgmt_params("diag.summary", &MgmtParamsWire::default()).is_ok());
    assert!(validate_mgmt_params("diag.summary", &with_device_id).is_err());
}

#[test]
fn parameter_matrix_rejects_malformed_device_ids() {
    let bad = MgmtParamsWire {
        device_id: Some("  padded  ".to_string()),
        ..MgmtParamsWire::default()
    };
    assert!(validate_mgmt_params("devices.disable", &bad).is_err());
    assert!(validate_mgmt_params("sync.pair.decline", &bad).is_err());
}

#[test]
fn pause_and_resume_accept_no_parameters() {
    for operation in ["sync.pause", "sync.resume"] {
        assert!(validate_mgmt_params(operation, &MgmtParamsWire::default()).is_ok());
        assert!(validate_mgmt_params(
            operation,
            &MgmtParamsWire {
                device_id: Some("device-c".to_string()),
                ..MgmtParamsWire::default()
            }
        )
        .is_err());
    }
}

#[test]
fn pending_map_expires_entries_past_the_deadline() {
    let now = Instant::now();
    let mut map = pending_map_with("req-1", "device-b", now);
    assert_eq!(map.len(), 1);

    // Before the deadline the entry survives a purge.
    map.purge_expired(now + MGMT_DEADLINE - Duration::from_millis(1));
    assert_eq!(map.len(), 1);

    // At the deadline it is dropped; the waiter sees the cancellation.
    map.purge_expired(now + MGMT_DEADLINE);
    assert_eq!(map.len(), 0);
}

#[test]
fn pending_map_insert_purges_expired_entries() {
    let now = Instant::now();
    let mut map = pending_map_with("req-old", "device-b", now);
    let (reply, _rx) = oneshot::channel();
    map.insert(
        "req-new".to_string(),
        "device-c".to_string(),
        reply,
        now + MGMT_DEADLINE,
    );
    assert_eq!(map.len(), 1);
    assert!(map.remove("req-old").is_none());
    assert!(map.remove("req-new").is_some());
}

#[test]
fn disconnect_fails_only_the_pending_requests_for_that_target() {
    let now = Instant::now();
    let mut map = MgmtPendingMap::default();
    let (reply_b, mut rx_b) = oneshot::channel();
    map.insert("req-1".to_string(), "device-b".to_string(), reply_b, now);
    let (reply_c, _rx_c) = oneshot::channel();
    map.insert("req-2".to_string(), "device-c".to_string(), reply_c, now);

    assert_eq!(map.fail_target("device-b"), 1);
    assert_eq!(map.len(), 1);
    // The failed waiter receives an explicit peer_offline result...
    let Ok(result) = rx_b.try_recv() else {
        panic!("the failed pending entry must answer peer_offline");
    };
    assert_eq!(result.error.as_deref(), Some("peer_offline"));
    assert!(!result.ok);
    // ...and the other target's entry is untouched.
    assert!(map.remove("req-2").is_some());
}

#[test]
fn duplicate_request_id_returns_the_cached_response() {
    let now = Instant::now();
    let mut cache = MgmtResponseCache::default();
    let result = status_result();
    assert!(cache.get("device-a", "req-1", now).is_none());
    cache.insert("device-a", "req-1", result.clone(), now);

    // The same (origin, request_id) is answered from the cache...
    assert_eq!(cache.get("device-a", "req-1", now), Some(result.clone()));
    // ...but a different origin or request id is not.
    assert!(cache.get("device-c", "req-1", now).is_none());
    assert!(cache.get("device-a", "req-2", now).is_none());
}

#[test]
fn response_cache_entries_expire() {
    let now = Instant::now();
    let mut cache = MgmtResponseCache::default();
    let result = MgmtResultWire {
        ok: false,
        status: None,
        payload: None,
        error: Some("unauthorized".to_string()),
        message: None,
    };
    cache.insert("device-a", "req-1", result, now);
    assert_eq!(cache.len(), 1);
    assert!(cache
        .get("device-a", "req-1", now + MGMT_CACHE_TTL)
        .is_none());
    assert_eq!(cache.len(), 0);
}

#[test]
fn outcome_maps_wire_results_to_stable_error_codes() {
    let ok = MgmtOutcome::from_result("req-1".to_string(), "device-b", status_result());
    let MgmtOutcome::Ok { result, .. } = ok else {
        panic!("an ok result must map to MgmtOutcome::Ok");
    };
    assert_eq!(
        result
            .status
            .as_ref()
            .map(|status| status.device_id.as_str()),
        Some("device-b")
    );

    // An ok result carries its payload through untouched.
    let payload = MgmtOutcome::from_result(
        "req-2".to_string(),
        "device-b",
        MgmtResultWire {
            ok: true,
            status: None,
            payload: Some(serde_json::json!({"accepted": true})),
            error: None,
            message: None,
        },
    );
    let MgmtOutcome::Ok { result, .. } = payload else {
        panic!("an ok result must map to MgmtOutcome::Ok");
    };
    assert_eq!(result.payload, Some(serde_json::json!({"accepted": true})));

    // A peer cannot inject arbitrary error codes into the control envelope.
    let bogus = MgmtOutcome::from_result(
        "req-3".to_string(),
        "device-b",
        MgmtResultWire {
            ok: false,
            status: None,
            payload: None,
            error: Some("rm -rf /".to_string()),
            message: None,
        },
    );
    assert!(matches!(
        bogus,
        MgmtOutcome::Err {
            code: "target_error",
            ..
        }
    ));

    let known = MgmtOutcome::from_result(
        "req-4".to_string(),
        "device-b",
        MgmtResultWire {
            ok: false,
            status: None,
            payload: None,
            error: Some("unauthorized".to_string()),
            message: None,
        },
    );
    assert!(matches!(
        known,
        MgmtOutcome::Err {
            code: "unauthorized",
            ..
        }
    ));
}

#[test]
fn outcome_envelope_carries_status_and_payload_keys() {
    let ok = MgmtOutcome::from_result("req-1".to_string(), "device-b", status_result());
    let envelope = ok.into_json();
    assert_eq!(envelope["ok"], serde_json::json!(true));
    assert_eq!(envelope["request_id"], serde_json::json!("req-1"));
    assert_eq!(envelope["target"], serde_json::json!("device-b"));
    assert_eq!(
        envelope["status"]["device_id"],
        serde_json::json!("device-b")
    );
    assert!(envelope.get("payload").is_none());

    let with_payload = MgmtOutcome::from_result(
        "req-2".to_string(),
        "device-b",
        MgmtResultWire {
            ok: true,
            status: None,
            payload: Some(serde_json::json!(["device-a"])),
            error: None,
            message: None,
        },
    );
    let envelope = with_payload.into_json();
    assert_eq!(envelope["payload"], serde_json::json!(["device-a"]));
    assert!(envelope.get("status").is_none());

    let err = MgmtOutcome::err("bad_request", None, "nope".to_string()).into_json();
    assert_eq!(err["ok"], serde_json::json!(false));
    assert_eq!(err["error"], serde_json::json!("bad_request"));
}

#[test]
fn parameter_matrix_enforces_the_connector_run_contract() {
    // `connectors.run` requires the id+version pair and accepts nothing else.
    assert!(validate_mgmt_params("connectors.run", &MgmtParamsWire::default()).is_err());
    let id_only = MgmtParamsWire {
        connector_id: Some("hello".to_string()),
        ..MgmtParamsWire::default()
    };
    assert!(validate_mgmt_params("connectors.run", &id_only).is_err());
    let both = MgmtParamsWire {
        connector_id: Some("hello".to_string()),
        connector_version: Some("0.1.0".to_string()),
        ..MgmtParamsWire::default()
    };
    assert!(validate_mgmt_params("connectors.run", &both).is_ok());
    // Fields other operations carry are refused here...
    let smuggled = MgmtParamsWire {
        device_id: Some("device-b".to_string()),
        ..both.clone()
    };
    assert!(validate_mgmt_params("connectors.run", &smuggled).is_err());
    // ...and the connector fields are refused on other operations.
    assert!(validate_mgmt_params("status", &both).is_err());
    assert!(validate_mgmt_params("sync.peers", &both).is_err());
    // The id is joined onto the target's install dir: it must be a single
    // safe path component, so traversal shapes fail as bad_request on both
    // sides before any handler runs.
    for bad_id in ["../etc", "..", ".", "Hello", "a/b", "a\\b", ""] {
        let params = MgmtParamsWire {
            connector_id: Some(bad_id.to_string()),
            connector_version: Some("0.1.0".to_string()),
            ..MgmtParamsWire::default()
        };
        assert!(
            validate_mgmt_params("connectors.run", &params).is_err(),
            "connector_id {bad_id:?} must be refused"
        );
    }
    let empty_version = MgmtParamsWire {
        connector_id: Some("hello".to_string()),
        connector_version: Some(String::new()),
        ..MgmtParamsWire::default()
    };
    assert!(validate_mgmt_params("connectors.run", &empty_version).is_err());
}

#[test]
fn parameter_matrix_enforces_the_connector_run_input_contract() {
    let base = || MgmtParamsWire {
        connector_id: Some("hello".to_string()),
        connector_version: Some("0.1.0".to_string()),
        ..MgmtParamsWire::default()
    };
    // A well-formed data input is accepted on connectors.run...
    let with_input = MgmtParamsWire {
        input: Some(serde_json::json!({"fileName": "a.csv", "text": "x"})),
        ..base()
    };
    assert!(validate_mgmt_params("connectors.run", &with_input).is_ok());
    // ...and refused on every other operation.
    assert!(validate_mgmt_params("status", &with_input).is_err());
    assert!(validate_mgmt_params("sync.peers", &with_input).is_err());
    // Malformed shapes fail as bad_request on both sides of the channel.
    for bad in [
        serde_json::json!("not-an-object"),
        serde_json::json!({"text": "x"}),
        serde_json::json!({"fileName": "", "text": "x"}),
        serde_json::json!({"fileName": "a.csv"}),
        serde_json::json!({"fileName": "a.csv", "text": 42}),
    ] {
        let params = MgmtParamsWire {
            input: Some(bad.clone()),
            ..base()
        };
        assert!(
            validate_mgmt_params("connectors.run", &params).is_err(),
            "input {bad} must be refused"
        );
    }
    // The 1 MiB text limit: exactly at the limit passes, one byte over is
    // refused with a clear message naming the limit.
    let at_limit = MgmtParamsWire {
        input: Some(serde_json::json!({
            "fileName": "big.csv",
            "text": "x".repeat(::domain::sync_contracts::wire::CONNECTOR_RUN_INPUT_TEXT_LIMIT_BYTES)
        })),
        ..base()
    };
    assert!(validate_mgmt_params("connectors.run", &at_limit).is_ok());
    let over_limit = MgmtParamsWire {
        input: Some(serde_json::json!({
            "fileName": "big.csv",
            "text": "x".repeat(
                ::domain::sync_contracts::wire::CONNECTOR_RUN_INPUT_TEXT_LIMIT_BYTES + 1
            )
        })),
        ..base()
    };
    let error =
        validate_mgmt_params("connectors.run", &over_limit).expect_err("over-limit input refused");
    assert!(error.contains("1 MiB limit"), "{error}");
}
