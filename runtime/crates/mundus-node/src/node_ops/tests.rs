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
        (
            "/v1/node/connectors/import/begin",
            NodeOp::ImportBegin,
            "connectors.import.begin",
        ),
        (
            "/v1/node/connectors/import/chunk",
            NodeOp::ImportChunk,
            "connectors.import.chunk",
        ),
        (
            "/v1/node/connectors/import/finish",
            NodeOp::ImportFinish,
            "connectors.import.finish",
        ),
        (
            "/v1/node/connectors/import/cancel",
            NodeOp::ImportCancel,
            "connectors.import.cancel",
        ),
        (
            "/v1/node/connectors/import/status",
            NodeOp::ImportStatus,
            "connectors.import.status",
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

#[test]
fn import_routes_normalize_the_manager_body_shape() {
    // begin: the manager's camelCase body normalizes onto the wire names.
    let params = build_params(
        NodeOp::ImportBegin,
        &body(json!({
            "node": "b",
            "id": "importer",
            "version": "1.0.0",
            "fileName": "workouts.csv",
            "totalBytes": 1048576
        })),
    )
    .expect("import begin params build");
    assert_eq!(params["connector_id"], "importer");
    assert_eq!(params["connector_version"], "1.0.0");
    assert_eq!(params["file_name"], "workouts.csv");
    assert_eq!(params["total_bytes"], json!(1048576));

    // chunk: importId normalizes; seq and text pass through.
    let params = build_params(
        NodeOp::ImportChunk,
        &body(json!({
            "node": "b",
            "importId": "imp-1",
            "seq": 3,
            "text": "run,1500\n"
        })),
    )
    .expect("import chunk params build");
    assert_eq!(params["import_id"], "imp-1");
    assert_eq!(params["seq"], json!(3));
    assert_eq!(params["text"], "run,1500\n");

    // finish/cancel/status carry only the import id.
    for op in [
        NodeOp::ImportFinish,
        NodeOp::ImportCancel,
        NodeOp::ImportStatus,
    ] {
        let params = build_params(op, &body(json!({ "node": "b", "importId": "imp-1" })))
            .expect("session op params build");
        assert_eq!(params["import_id"], "imp-1");
        assert!(params.get("seq").is_none());
    }
}

#[test]
fn import_routes_enforce_required_fields_and_types() {
    // Missing required fields are client errors before any relay.
    for (op, body_value) in [
        (
            NodeOp::ImportBegin,
            json!({ "node": "b", "id": "importer" }),
        ),
        (
            NodeOp::ImportChunk,
            json!({ "node": "b", "importId": "imp-1" }),
        ),
        (NodeOp::ImportFinish, json!({ "node": "b" })),
        (NodeOp::ImportCancel, json!({ "node": "b" })),
        (NodeOp::ImportStatus, json!({ "node": "b" })),
    ] {
        let error = build_params(op, &body(body_value)).expect_err("missing field refused");
        assert_eq!(error.0, StatusCode::BAD_REQUEST);
    }
    // Wrong types: numeric fields must be non-negative integers, text a
    // string.
    let error = build_params(
        NodeOp::ImportChunk,
        &body(json!({ "node": "b", "importId": "imp-1", "seq": "0", "text": "x" })),
    )
    .expect_err("a string seq is refused");
    assert_eq!(error.0, StatusCode::BAD_REQUEST);
    let error = build_params(
        NodeOp::ImportBegin,
        &body(json!({
            "node": "b", "id": "i", "version": "1.0.0",
            "fileName": "a.csv", "totalBytes": "big"
        })),
    )
    .expect_err("a string totalBytes is refused");
    assert_eq!(error.0, StatusCode::BAD_REQUEST);
}

#[test]
fn import_routes_fail_fast_on_limits_and_shapes() {
    // Over the 256 KiB window: refused at the route, naming the window.
    let over_window = build_params(
        NodeOp::ImportChunk,
        &body(json!({
            "node": "b",
            "importId": "imp-1",
            "seq": 0,
            "text": "x".repeat(
                domain::sync_contracts::wire::CONNECTOR_IMPORT_WINDOW_BYTES + 1
            )
        })),
    )
    .expect_err("over-window text refused");
    assert_eq!(over_window.0, StatusCode::BAD_REQUEST);
    assert!(
        over_window.1.contains("256 KiB window"),
        "{}",
        over_window.1
    );

    // Over the 512 MiB spool cap at begin.
    let over_cap = build_params(
        NodeOp::ImportBegin,
        &body(json!({
            "node": "b",
            "id": "importer",
            "version": "1.0.0",
            "fileName": "big.csv",
            "totalBytes": domain::sync_contracts::wire::CONNECTOR_IMPORT_TOTAL_BYTES_CAP + 1
        })),
    )
    .expect_err("over-cap totalBytes refused");
    assert_eq!(over_cap.0, StatusCode::BAD_REQUEST);
    assert!(over_cap.1.contains("512 MiB spool cap"), "{}", over_cap.1);

    // A path-like file name or import id is refused as a client error.
    let path_name = build_params(
        NodeOp::ImportBegin,
        &body(json!({
            "node": "b", "id": "importer", "version": "1.0.0",
            "fileName": "../etc/passwd", "totalBytes": 10
        })),
    )
    .expect_err("a path-like fileName refused");
    assert_eq!(path_name.0, StatusCode::BAD_REQUEST);
    let bad_id = build_params(
        NodeOp::ImportStatus,
        &body(json!({ "node": "b", "importId": "../escape" })),
    )
    .expect_err("a path-like importId refused");
    assert_eq!(bad_id.0, StatusCode::BAD_REQUEST);

    // Exactly at the window and cap passes the route gate.
    assert!(build_params(
        NodeOp::ImportChunk,
        &body(json!({
            "node": "b",
            "importId": "imp-1",
            "seq": 0,
            "text": "x".repeat(domain::sync_contracts::wire::CONNECTOR_IMPORT_WINDOW_BYTES)
        })),
    )
    .is_ok());
}
