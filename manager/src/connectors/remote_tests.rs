//! Tests for the REMOTE connector run (the PR #387 relay route): the exact
//! relay route/method/body against a loopback HTTP mock, client-side
//! validation before discovery, the honest refusals for the unsupported
//! remote list/install, and the relay error mapping that keeps the target's
//! own words. Temp dirs and ephemeral ports only — no real profile is ever
//! touched. The mock helpers are the node tests' own (`crate::node::tests`).

use serde_json::json;

use super::*;
use crate::node::tests::{serve_once, squashed, token, wire_call, write_lock, TempDir};

#[test]
fn a_remote_run_posts_the_relay_route_with_node_id_and_version() {
    // Through run(), so the routing (node set -> relay) is tested together
    // with the wire shape.
    let (request, data) = wire_call("{\"ok\":true,\"data\":{\"ran\":\"hevy\"}}", |client| {
        run(
            "connectors.run",
            &json!({ "node": "device-b", "id": "hevy", "version": "0.1.0" }),
            client,
        )
    });
    assert_eq!(data["ran"], json!("hevy"));
    assert!(
        request.starts_with("POST /v1/node/connectors/run "),
        "{request}"
    );
    let flat = squashed(&request);
    assert!(flat.contains("\"node\":\"device-b\""), "{request}");
    assert!(flat.contains("\"id\":\"hevy\""), "{request}");
    assert!(flat.contains("\"version\":\"0.1.0\""), "{request}");
    // No code, no paths, no input cross P2P: the closed relay contract
    // takes only node, id, version.
    assert!(!flat.contains("\"input\""), "{request}");
    assert!(!flat.contains("\"path\""), "{request}");
    let lowered = request.to_ascii_lowercase();
    assert!(lowered.contains("authorization: bearer "), "{request}");
}

#[test]
fn a_local_run_ignores_version_when_no_node_is_set() {
    // Node absent -> the local route, current behavior: {id, input?}, no
    // version field even when the page sent one.
    let (request, _) = wire_call("{\"ok\":true,\"data\":{\"result\":{}}}", |client| {
        run(
            "connectors.run",
            &json!({ "id": "hevy", "input": { "sample": true }, "version": "0.1.0" }),
            client,
        )
    });
    assert!(request.starts_with("POST /v1/connectors/run "), "{request}");
    let flat = squashed(&request);
    assert!(flat.contains("\"id\":\"hevy\""), "{request}");
    assert!(flat.contains("\"input\":{"), "{request}");
    assert!(!flat.contains("\"version\""), "{request}");
    assert!(!flat.contains("\"node\""), "{request}");
}

#[test]
fn a_remote_run_validates_before_discovery() {
    // No lock anywhere: a broken press must name the missing argument, not
    // the lock.
    let dir = TempDir::new("connectors-remote-args");
    let client = NodeClient::new(Some(dir.path().to_path_buf()));

    // Version is REQUIRED for a remote run: the target resolves only an
    // exact installed version.
    let error = run(
        "connectors.run",
        &json!({ "node": "device-b", "id": "hevy" }),
        &client,
    )
    .expect_err("remote run without a version");
    assert!(error.contains("version"), "unexpected: {error}");

    let error = run(
        "connectors.run",
        &json!({ "node": "device-b", "version": "0.1.0" }),
        &client,
    )
    .expect_err("remote run without an id");
    assert!(error.contains("connector id"), "unexpected: {error}");

    // A blank node is no node: the local path, which fails at discovery.
    let error = run(
        "connectors.run",
        &json!({ "node": "  ", "id": "hevy", "version": "0.1.0" }),
        &client,
    )
    .expect_err("a blank node reads as local");
    assert!(error.contains("not running"), "unexpected: {error}");

    // Valid remote arguments pass validation and fail only at discovery.
    let error = run(
        "connectors.run",
        &json!({ "node": "device-b", "id": "hevy", "version": "0.1.0" }),
        &client,
    )
    .expect_err("no lock, not running");
    assert!(error.contains("not running"), "unexpected: {error}");
}

#[test]
fn a_remote_run_with_input_is_refused_client_side() {
    // The relay route's closed body contract takes no input; silently
    // dropping the page's input would be dishonest.
    let dir = TempDir::new("connectors-remote-input");
    let client = NodeClient::new(Some(dir.path().to_path_buf()));
    let error = run(
        "connectors.run",
        &json!({
            "node": "device-b",
            "id": "hevy",
            "version": "0.1.0",
            "input": { "sample": true }
        }),
        &client,
    )
    .expect_err("remote run with an input");
    assert!(error.contains("carries no input"), "unexpected: {error}");
}

#[test]
fn unsupported_remote_list_and_install_are_refused_client_side() {
    // Gaps, said honestly: the relay carries run only, and dist paths never
    // cross P2P. Neither may silently answer with a local result.
    let dir = TempDir::new("connectors-remote-gaps");
    let client = NodeClient::new(Some(dir.path().to_path_buf()));

    let error =
        run("connectors.list", &json!({ "node": "device-b" }), &client).expect_err("remote list");
    assert!(
        error.contains("remote connector list"),
        "unexpected: {error}"
    );

    let error = run(
        "connectors.install",
        &json!({ "node": "device-b", "path": "C:/dist/hevy" }),
        &client,
    )
    .expect_err("remote install");
    assert!(error.contains("remote install"), "unexpected: {error}");
}

#[test]
fn relay_errors_keep_the_targets_own_words() {
    let ok = json!({ "ok": true, "data": { "ran": "hevy" } });
    assert_eq!(
        interpret_relay(200, &ok).expect("success")["ran"],
        json!("hevy")
    );

    let rejected = json!({ "ok": false, "error": "invalid bearer token" });
    let error = interpret_relay(401, &rejected).expect_err("401");
    assert!(error.contains("token"), "unexpected: {error}");

    let missing = json!({ "ok": false, "error": "route not found" });
    let error = interpret_relay(404, &missing).expect_err("404");
    assert!(error.contains("older version"), "unexpected: {error}");

    // A route-level 400 answers a plain message.
    let bad = json!({ "ok": false, "error": "connector_version is required" });
    let error = interpret_relay(400, &bad).expect_err("400");
    assert_eq!(error, "connector_version is required");

    // Relayed failures answer "code: message" under mgmt_http_status; the
    // target's detail survives word for word (peer_offline -> 504,
    // target_error -> 502, unauthorized -> 403).
    let offline = json!({ "ok": false, "error": "peer_offline: device-b did not answer" });
    let error = interpret_relay(504, &offline).expect_err("504");
    assert!(
        error.contains("device-b did not answer"),
        "unexpected: {error}"
    );

    let refused = json!({
        "ok": false,
        "error": "target_error: connector ghost 0.1.0 is not installed on this node"
    });
    let error = interpret_relay(502, &refused).expect_err("502");
    assert!(
        error.contains("not installed on this node"),
        "unexpected: {error}"
    );

    let unauthorized = json!({ "ok": false, "error": "unauthorized: pairing refused" });
    let error = interpret_relay(403, &unauthorized).expect_err("403");
    assert!(error.contains("pairing refused"), "unexpected: {error}");
}

#[test]
fn a_remote_run_failure_propagates_the_target_message_on_the_wire() {
    // End to end through the mock: a 504 relay answer becomes the target's
    // words, never a panic or a generic local failure.
    let (port, _rx) = serve_once(
        504,
        "{\"ok\":false,\"error\":\"peer_offline: device-b is offline\"}",
    );
    let dir = TempDir::new("connectors-relay-504");
    write_lock(dir.path(), port, &token());
    let client = NodeClient::new(Some(dir.path().to_path_buf()));

    let error = client
        .connectors_run_remote("device-b", "hevy", "0.1.0")
        .expect_err("the relay answers peer_offline");
    assert!(error.contains("device-b is offline"), "unexpected: {error}");
}
