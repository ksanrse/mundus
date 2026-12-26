//! Tests for the connector bridge commands: argument validation before
//! discovery, the wire shape of each route call against a loopback HTTP mock,
//! the answer envelope, and the error mapping. Temp dirs and ephemeral ports
//! only — no real profile is ever touched. The mock helpers are the node
//! tests' own (`crate::node::tests`), shared rather than duplicated.

use serde_json::json;

use super::remote::MAX_INPUT_TEXT_BYTES;
use super::*;
use crate::node::tests::{serve_once, squashed, token, wire_call, write_lock, TempDir};

#[test]
fn connector_commands_validate_their_arguments_before_discovery() {
    // No lock anywhere: a broken press must name the missing argument, not
    // the lock.
    let dir = TempDir::new("connectors-args");
    let client = NodeClient::new(Some(dir.path().to_path_buf()));

    let error = run("connectors.install", &json!({}), &client).expect_err("install without a path");
    assert!(error.contains("dist path"), "unexpected: {error}");

    let error =
        run("connectors.install", &json!({ "path": "  " }), &client).expect_err("a blank path");
    assert!(error.contains("dist path"), "unexpected: {error}");

    let error = run("connectors.run", &json!({}), &client).expect_err("run without an id");
    assert!(error.contains("connector id"), "unexpected: {error}");

    let error = run(
        "connectors.run",
        &json!({ "id": "hevy", "input": 42 }),
        &client,
    )
    .expect_err("a non-object input");
    assert!(
        error.contains("input must be an object"),
        "unexpected: {error}"
    );

    // Valid arguments pass validation and fail only at discovery: no lock.
    let error = run("connectors.list", &json!({}), &client).expect_err("no lock, not running");
    assert!(error.contains("not running"), "unexpected: {error}");

    let error =
        run("connectors.run", &json!({ "id": "hevy" }), &client).expect_err("no lock, not running");
    assert!(error.contains("not running"), "unexpected: {error}");
}

#[test]
fn an_unknown_connector_command_is_refused() {
    let dir = TempDir::new("connectors-unknown");
    let client = NodeClient::new(Some(dir.path().to_path_buf()));
    let error = run("connectors.bogus", &json!({}), &client).expect_err("unknown command");
    assert!(
        error.contains("unknown connector command"),
        "unexpected: {error}"
    );
}

#[test]
fn a_list_gets_the_route_without_a_body() {
    let (request, data) = wire_call(
        concat!(
            "{\"ok\":true,\"data\":{\"connectors\":[",
            "{\"id\":\"hevy\",\"version\":\"0.1.0\",\"name\":\"Hevy\"}]}}"
        ),
        |client| client.connectors_list(),
    );
    assert_eq!(data["connectors"][0]["id"], json!("hevy"));
    assert!(request.starts_with("GET /v1/connectors "), "{request}");
    // A GET carries no body: the capture ends at the header terminator.
    assert!(request.ends_with("\r\n\r\n"), "{request}");
    let lowered = request.to_ascii_lowercase();
    assert!(lowered.contains("authorization: bearer "), "{request}");
}

#[test]
fn an_install_posts_the_path() {
    let (request, data) = wire_call(
        "{\"ok\":true,\"data\":{\"id\":\"hevy\",\"version\":\"0.1.0\"}}",
        |client| client.connectors_install("C:/dist/hevy"),
    );
    assert_eq!(data["id"], json!("hevy"));
    assert!(
        request.starts_with("POST /v1/connectors/install "),
        "{request}"
    );
    let flat = squashed(&request);
    assert!(flat.contains("\"path\":\"C:/dist/hevy\""), "{request}");
}

#[test]
fn a_run_posts_the_id_and_input() {
    let (request, _) = wire_call("{\"ok\":true,\"data\":{\"result\":{}}}", |client| {
        client.connectors_run("hevy", json!({ "sample": true }))
    });
    assert!(request.starts_with("POST /v1/connectors/run "), "{request}");
    let flat = squashed(&request);
    assert!(flat.contains("\"id\":\"hevy\""), "{request}");
    assert!(flat.contains("\"input\":{\"sample\":true}"), "{request}");
}

#[test]
fn a_run_without_input_omits_the_field() {
    let (request, _) = wire_call("{\"ok\":true,\"data\":{\"result\":{}}}", |client| {
        client.connectors_run("hevy", Value::Null)
    });
    assert!(request.starts_with("POST /v1/connectors/run "), "{request}");
    let flat = squashed(&request);
    assert!(flat.contains("\"id\":\"hevy\""), "{request}");
    assert!(!flat.contains("\"input\""), "{request}");
}

#[test]
fn a_route_that_does_not_exist_yet_reads_as_an_old_node() {
    // The PR #385 routes are not merged yet: the dependency must surface as
    // the clear 404 message, never a panic or a silent success.
    let (port, _rx) = serve_once(404, "{\"ok\":false,\"error\":\"route not found\"}");
    let dir = TempDir::new("connectors-404");
    write_lock(dir.path(), port, &token());
    let client = NodeClient::new(Some(dir.path().to_path_buf()));

    let error = client.connectors_list().expect_err("no such route yet");
    assert!(error.contains("older version"), "unexpected: {error}");
}

#[test]
fn a_success_envelope_returns_the_route_data() {
    let value = json!({ "ok": true, "data": { "connectors": [] } });
    let data = interpret(200, &value).expect("a success interprets");
    assert_eq!(data["connectors"], json!([]));
}

#[test]
fn connector_errors_map_to_presentable_messages() {
    let rejected = json!({ "ok": false, "error": "invalid bearer token" });
    let error = interpret(401, &rejected).expect_err("401");
    assert!(error.contains("token"), "unexpected: {error}");

    let missing = json!({ "ok": false, "error": "route not found" });
    let error = interpret(404, &missing).expect_err("404");
    assert!(error.contains("older version"), "unexpected: {error}");

    // The connector routes answer plain messages, not relay codes: the
    // message survives word for word.
    let bad = json!({ "ok": false, "error": "path is required" });
    let error = interpret(400, &bad).expect_err("400");
    assert!(error.contains("path is required"), "unexpected: {error}");

    let weird = json!({ "ok": false, "error": "boom" });
    let error = interpret(500, &weird).expect_err("500");
    assert!(error.contains("HTTP 500"), "unexpected: {error}");
    assert!(error.contains("boom"), "unexpected: {error}");
}

#[test]
fn the_answer_envelope_carries_command_id_and_outcome() {
    let ok = envelope("connectors.run", "hevy", "", Ok(json!({ "result": 1 })));
    assert_eq!(ok["command"], json!("connectors.run"));
    assert_eq!(ok["id"], json!("hevy"));
    assert_eq!(ok["ok"], json!(true));
    assert_eq!(ok["data"]["result"], json!(1));
    assert!(ok.get("error").is_none(), "{ok}");
    assert!(ok.get("node").is_none(), "{ok}");

    let err = envelope("connectors.run", "hevy", "", Err("no reply".to_owned()));
    assert_eq!(err["command"], json!("connectors.run"));
    assert_eq!(err["id"], json!("hevy"));
    assert_eq!(err["ok"], json!(false));
    assert_eq!(err["error"], json!("no reply"));
    assert!(err.get("data").is_none(), "{err}");

    // No id named: the key is absent, not null — the UI matches on its
    // presence.
    let list = envelope("connectors.list", "", "", Ok(json!({ "connectors": [] })));
    assert!(list.get("id").is_none(), "{list}");

    // A remote ask carries its target node; a local one does not.
    let remote = envelope(
        "connectors.run",
        "hevy",
        "device-b",
        Ok(json!({ "ran": true })),
    );
    assert_eq!(remote["node"], json!("device-b"));
}

#[test]
fn the_answer_id_echoes_the_run_target_and_names_the_installed_id() {
    let installed = Ok(json!({ "id": "hevy", "version": "0.1.0" }));
    assert_eq!(answer_id("connectors.install", "", &installed), "hevy");
    assert_eq!(
        answer_id("connectors.run", "hevy", &Ok(json!({ "result": 1 }))),
        "hevy"
    );
    assert_eq!(answer_id("connectors.list", "", &Ok(json!({}))), "");
    // A failed install names nothing.
    assert_eq!(
        answer_id("connectors.install", "", &Err("boom".to_owned())),
        ""
    );
}

#[test]
fn a_remote_run_input_text_over_one_mib_is_refused_client_side() {
    // No lock anywhere: the refusal must name the limit, not the lock.
    let dir = TempDir::new("connectors-remote-size");
    let client = NodeClient::new(Some(dir.path().to_path_buf()));
    let ask = |text: String| {
        json!({
            "node": "device-b",
            "id": "hevy",
            "version": "0.1.0",
            "input": { "fileName": "data.csv", "text": text }
        })
    };

    let error = run(
        "connectors.run",
        &ask("x".repeat(MAX_INPUT_TEXT_BYTES + 1)),
        &client,
    )
    .expect_err("over the 1 MiB limit");
    assert!(error.contains("1 MiB"), "unexpected: {error}");

    // Exactly 1 MiB of raw text can never fit: the JSON wrapper pushes the
    // encoded HTTP body over the node's 1 MiB control-plane cap, so the
    // Manager refuses it locally with the HTTP limit named, not a bare 413.
    let error = run(
        "connectors.run",
        &ask("x".repeat(MAX_INPUT_TEXT_BYTES)),
        &client,
    )
    .expect_err("at the raw limit the encoded body is already over");
    assert!(error.contains("HTTP"), "unexpected: {error}");

    // A fitting large text still passes validation and fails only at
    // discovery.
    let error = run("connectors.run", &ask("x".repeat(900 * 1024)), &client)
        .expect_err("fitting size, no lock");
    assert!(error.contains("not running"), "unexpected: {error}");
}

#[test]
fn a_remote_run_input_shape_is_validated_client_side() {
    let dir = TempDir::new("connectors-remote-shape");
    let client = NodeClient::new(Some(dir.path().to_path_buf()));
    let ask = |input: Value| {
        let mut args = json!({ "node": "device-b", "id": "hevy", "version": "0.1.0" });
        args["input"] = input;
        args
    };

    let error = run("connectors.run", &ask(json!(42)), &client).expect_err("non-object input");
    assert!(error.contains("must be an object"), "unexpected: {error}");

    let error = run(
        "connectors.run",
        &ask(json!({ "fileName": 7, "text": "x" })),
        &client,
    )
    .expect_err("non-string fileName");
    assert!(
        error.contains("fileName must be a string"),
        "unexpected: {error}"
    );

    let error = run(
        "connectors.run",
        &ask(json!({ "fileName": "a.csv", "text": 7 })),
        &client,
    )
    .expect_err("non-string text");
    assert!(
        error.contains("text must be a string"),
        "unexpected: {error}"
    );
}
