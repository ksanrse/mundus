//! Tests for the REMOTE connector run (the PR #387 relay route, contract v2
//! input): the exact relay route/method/body against a loopback HTTP mock —
//! with and without the `{fileName, text}` input — the honest refusals for
//! the unsupported remote list/install, and the relay error mapping that
//! keeps the target's own words (permission and size refusals included).
//! Temp dirs and ephemeral ports only — no real profile is ever touched.
//! The mock helpers are the node tests' own (`crate::node::tests`).

use serde_json::json;

use super::remote::interpret_relay;
use super::*;
use crate::node::tests::{serve_once, squashed, token, wire_call, write_lock, TempDir};

#[test]
fn a_remote_run_without_input_posts_the_relay_route() {
    // Through run(), so the routing (node set -> relay) is tested together
    // with the wire shape. No input: the availability check — the target's
    // `main` receives `undefined` and answers ready/status, never an import.
    let (request, data) = wire_call("{\"ok\":true,\"data\":{\"status\":\"ready\"}}", |client| {
        run(
            "connectors.run",
            &json!({ "node": "device-b", "id": "hevy", "version": "0.1.0" }),
            client,
        )
    });
    assert_eq!(data["status"], json!("ready"));
    assert!(
        request.starts_with("POST /v1/node/connectors/run "),
        "{request}"
    );
    let flat = squashed(&request);
    assert!(flat.contains("\"node\":\"device-b\""), "{request}");
    assert!(flat.contains("\"id\":\"hevy\""), "{request}");
    assert!(flat.contains("\"version\":\"0.1.0\""), "{request}");
    // No code, no paths, no input cross P2P on an availability check.
    assert!(!flat.contains("\"input\""), "{request}");
    assert!(!flat.contains("\"path\""), "{request}");
    let lowered = request.to_ascii_lowercase();
    assert!(lowered.contains("authorization: bearer "), "{request}");
}

#[test]
fn a_remote_run_relays_the_input_verbatim() {
    // Contract v2: with input, a REAL import on the target — the {fileName,
    // text} object crosses P2P as data text only, unchanged.
    let input = json!({ "fileName": "workouts.csv", "text": "date,km\n2026-01-01,5.2" });
    let args = json!({
        "node": "device-b",
        "id": "hevy",
        "version": "0.1.0",
        "input": input.clone()
    });
    let (request, _) = wire_call("{\"ok\":true,\"data\":{\"imported\":1}}", |client| {
        run("connectors.run", &args, client)
    });
    assert!(
        request.starts_with("POST /v1/node/connectors/run "),
        "{request}"
    );
    // The body parses back to exactly what the page sent: verbatim relay.
    let body = &request[request.find("\r\n\r\n").expect("header end") + 4..];
    let parsed: Value = serde_json::from_str(body).expect("the request body is json");
    assert_eq!(parsed["input"], input);
    assert_eq!(parsed["node"], json!("device-b"));
    assert_eq!(parsed["id"], json!("hevy"));
    assert_eq!(parsed["version"], json!("0.1.0"));
    // Data text only: no code, no paths.
    let flat = squashed(&request);
    assert!(!flat.contains("\"path\""), "{request}");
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

    // Contract v2 refusals from the target pre-host, verbatim: the permission
    // check (exactly like a local run) and the input size limit.
    let permission = json!({
        "ok": false,
        "error": "target_error: entry has not declared permission objects.upsert"
    });
    let error = interpret_relay(502, &permission).expect_err("permission refusal");
    assert!(
        error.contains("has not declared permission objects.upsert"),
        "unexpected: {error}"
    );

    let size = json!({
        "ok": false,
        "error": "bad_request: input text exceeds the 1 MiB limit"
    });
    let error = interpret_relay(400, &size).expect_err("size refusal");
    assert_eq!(error, "bad_request: input text exceeds the 1 MiB limit");
}

#[test]
fn a_target_permission_refusal_propagates_verbatim_on_the_wire() {
    // End to end through the mock, with an input-carrying import ask: the
    // target pre-host's permission refusal reaches the caller word for word.
    let reply = concat!(
        "{\"ok\":false,",
        "\"error\":\"target_error: entry has not declared permission objects.upsert\"}"
    );
    let (port, _rx) = serve_once(403, reply);
    let dir = TempDir::new("connectors-relay-403");
    write_lock(dir.path(), port, &token());
    let client = NodeClient::new(Some(dir.path().to_path_buf()));

    let error = client
        .connectors_run_remote(
            "device-b",
            "hevy",
            "0.1.0",
            json!({ "fileName": "workouts.csv", "text": "date,km\n1,5.2" }),
        )
        .expect_err("the target refuses the permission");
    assert!(
        error.contains("has not declared permission objects.upsert"),
        "unexpected: {error}"
    );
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
        .connectors_run_remote("device-b", "hevy", "0.1.0", Value::Null)
        .expect_err("the relay answers peer_offline");
    assert!(error.contains("device-b is offline"), "unexpected: {error}");
}

#[test]
fn a_remote_run_whose_escaped_body_exceeds_the_http_cap_is_refused_client_side() {
    // JSON escaping inflates the encoded body beyond the raw text length:
    // a control character becomes \uXXXX (6x). 200 KiB of them is well
    // under the raw 1 MiB text limit yet encodes to ~1.2 MiB, over the
    // node's 1 MiB HTTP body cap (control.rs MAX_BODY_BYTES). The Manager
    // refuses locally, naming the HTTP limit, before any discovery or
    // frame — no lock anywhere, so the refusal must not name the lock.
    let dir = TempDir::new("connectors-remote-escaped-body");
    let client = NodeClient::new(Some(dir.path().to_path_buf()));
    let text = "\u{1}".repeat(200 * 1024);

    let error = client
        .connectors_run_remote(
            "device-b",
            "hevy",
            "0.1.0",
            json!({ "fileName": "data.csv", "text": text }),
        )
        .expect_err("the escaped body is over the HTTP cap");
    assert!(error.contains("HTTP"), "unexpected: {error}");
    assert!(error.contains("1 MiB"), "unexpected: {error}");
}
