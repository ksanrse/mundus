use super::*;

fn body(value: Value) -> Value {
    value
}

#[test]
fn every_route_maps_to_its_wire_op() {
    let expected = [
        ("/v1/node/sync/start", NodeOp::SyncStart, "sync.start"),
        ("/v1/node/sync/stop", NodeOp::SyncStop, "sync.stop"),
        ("/v1/node/sync/pause", NodeOp::SyncPause, "sync.pause"),
        ("/v1/node/sync/resume", NodeOp::SyncResume, "sync.resume"),
        ("/v1/node/policy/get", NodeOp::PolicyGet, "sync.policy.get"),
        ("/v1/node/policy/set", NodeOp::PolicySet, "sync.policy.set"),
        ("/v1/node/peers", NodeOp::Peers, "sync.peers"),
        ("/v1/node/revoke", NodeOp::Revoke, "sync.pair.decline"),
        (
            "/v1/node/devices/disable",
            NodeOp::DeviceDisable,
            "devices.disable",
        ),
        ("/v1/node/diag/summary", NodeOp::DiagSummary, "diag.summary"),
        ("/v1/node/diag/storage", NodeOp::DiagStorage, "diag.storage"),
        (
            "/v1/node/diag/conflicts",
            NodeOp::DiagConflicts,
            "diag.conflicts",
        ),
        (
            "/v1/node/connectors/run",
            NodeOp::ConnectorsRun,
            "connectors.run",
        ),
    ];
    assert_eq!(ROUTES.len(), expected.len());
    for (path, op, wire) in expected {
        assert_eq!(route_for_path(path), Some(op), "{path}");
        assert_eq!(op.wire_op(), wire, "{path}");
    }
    assert_eq!(route_for_path("/v1/node/status"), None);
    assert_eq!(route_for_path("/v1/nope"), None);
}

#[test]
fn unknown_top_level_fields_are_refused() {
    let error = build_params(NodeOp::Peers, &body(json!({"node": "b", "smuggled": true})))
        .expect_err("smuggled field refused");
    assert_eq!(error.0, StatusCode::BAD_REQUEST);
    assert!(error.1.contains("unknown field 'smuggled'"), "{}", error.1);
}

#[test]
fn required_fields_are_enforced_per_operation() {
    for (op, field) in [
        (NodeOp::Revoke, "device_id"),
        (NodeOp::DeviceDisable, "device_id"),
        (NodeOp::PolicySet, "policy"),
        (NodeOp::DiagConflicts, "object_id"),
    ] {
        let error = build_params(op, &body(json!({"node": "b"})))
            .expect_err("missing required field refused");
        assert_eq!(error.0, StatusCode::BAD_REQUEST);
        assert!(error.1.contains(field), "{}: {}", op.wire_op(), error.1);
    }
    // Operations without required fields accept a bare node body.
    assert!(build_params(NodeOp::SyncStart, &body(json!({"node": "b"}))).is_ok());
    assert!(build_params(NodeOp::DiagSummary, &body(json!({"node": "b"}))).is_ok());
}

#[test]
fn bag_fields_pass_through_verbatim_and_nulls_drop() {
    let params = build_params(
        NodeOp::DiagSummary,
        &body(json!({
            "node": "b",
            "bindings": [{"binding_id": "b1"}],
            "range_start": "2026-01-01",
            "range_end": null
        })),
    )
    .expect("summary params build");
    assert_eq!(params["bindings"][0]["binding_id"], "b1");
    assert_eq!(params["range_start"], "2026-01-01");
    assert!(params.get("range_end").is_none(), "null drops out");
    assert!(params.get("node").is_none(), "node is not a bag field");
}

#[test]
fn wrong_types_are_refused_as_client_errors() {
    let error = build_params(NodeOp::Revoke, &body(json!({"node": "b", "device_id": 42})))
        .expect_err("non-string device_id refused");
    assert_eq!(error.0, StatusCode::BAD_REQUEST);
    let error = build_params(
        NodeOp::DiagSummary,
        &body(json!({"node": "b", "bindings": "not-an-array"})),
    )
    .expect_err("non-array bindings refused");
    assert_eq!(error.0, StatusCode::BAD_REQUEST);
}

#[test]
fn policy_set_validates_the_document_shape() {
    let good = json!({
        "node": "b",
        "policy": {"profile_id": "p", "name": "N", "active": true, "rules": []}
    });
    assert!(build_params(NodeOp::PolicySet, &body(good)).is_ok());
    for bad in [
        json!({"node": "b", "policy": {"name": "N", "active": true}}),
        json!({"node": "b", "policy": {"profile_id": "p", "name": "N"}}),
        json!({"node": "b", "policy": {"profile_id": "p", "name": "N", "active": "yes"}}),
        json!({
            "node": "b",
            "policy": {"profile_id": "p", "name": "N", "active": true, "rules": {}}
        }),
        json!({"node": "b", "policy": "not-an-object"}),
    ] {
        let error =
            build_params(NodeOp::PolicySet, &body(bad)).expect_err("malformed policy refused");
        assert_eq!(error.0, StatusCode::BAD_REQUEST);
    }
}

#[test]
fn non_object_bodies_are_refused() {
    let error = build_params(NodeOp::Peers, &body(json!(["not", "an", "object"])))
        .expect_err("array body refused");
    assert_eq!(error.0, StatusCode::BAD_REQUEST);
}

#[test]
fn connectors_run_relays_data_input_verbatim() {
    let params = build_params(
        NodeOp::ConnectorsRun,
        &body(json!({
            "node": "b",
            "id": "importer",
            "version": "1.0.0",
            "input": { "fileName": "workouts.csv", "text": "run,1500" }
        })),
    )
    .expect("connectors.run params build");
    assert_eq!(params["connector_id"], "importer");
    assert_eq!(params["connector_version"], "1.0.0");
    assert_eq!(
        params["input"],
        json!({ "fileName": "workouts.csv", "text": "run,1500" }),
        "the data input passes through verbatim"
    );
    // Without input the activation/availability shape still builds.
    let bare = build_params(
        NodeOp::ConnectorsRun,
        &body(json!({ "node": "b", "id": "importer", "version": "1.0.0" })),
    )
    .expect("bare connectors.run params build");
    assert!(bare.get("input").is_none());
}

#[test]
fn connectors_run_input_shape_and_limit_are_enforced_at_the_route() {
    // A non-object input is a wrong-type client error.
    let error = build_params(
        NodeOp::ConnectorsRun,
        &body(json!({
            "node": "b", "id": "importer", "version": "1.0.0", "input": "text"
        })),
    )
    .expect_err("non-object input refused");
    assert_eq!(error.0, StatusCode::BAD_REQUEST);
    // Malformed shapes are refused with a clear message before any relay.
    for bad in [
        json!({ "text": "x" }),
        json!({ "fileName": "", "text": "x" }),
        json!({ "fileName": "a.csv" }),
        json!({ "fileName": "a.csv", "text": 42 }),
    ] {
        let error = build_params(
            NodeOp::ConnectorsRun,
            &body(json!({
                "node": "b", "id": "importer", "version": "1.0.0", "input": bad
            })),
        )
        .expect_err("malformed input refused");
        assert_eq!(error.0, StatusCode::BAD_REQUEST);
        assert!(error.1.contains("connectors.run input"), "{}", error.1);
    }
    // Over the 1 MiB text limit the origin refuses fail-fast, naming the
    // limit — no oversized frame is ever sent.
    let over_limit = json!({
        "node": "b",
        "id": "importer",
        "version": "1.0.0",
        "input": {
            "fileName": "big.csv",
            "text": "x".repeat(
                domain::sync_contracts::wire::CONNECTOR_RUN_INPUT_TEXT_LIMIT_BYTES + 1
            )
        }
    });
    let error = build_params(NodeOp::ConnectorsRun, &body(over_limit))
        .expect_err("over-limit input refused");
    assert_eq!(error.0, StatusCode::BAD_REQUEST);
    assert!(error.1.contains("1 MiB limit"), "{}", error.1);
}
