//! Tests for the streaming-import wire ops and the chunked window reader
//! (contract v3): each op's exact route/method/body against the loopback
//! mock, the 256 KiB chunk cap, and the reader's UTF-8-safe windowing over
//! byte sources and real temp files. Temp dirs and ephemeral ports only.

use serde_json::json;

use super::import::{WindowReader, DEFAULT_WINDOW_BYTES};
use super::remote::MAX_WINDOW_BYTES;
use super::*;
use crate::node::tests::{token, wire_call, write_lock, TempDir};

#[test]
fn import_begin_posts_the_route_and_body() {
    let (request, data) = wire_call(
        "{\"ok\":true,\"data\":{\"importId\":\"imp-1\",\"windowBytes\":262144}}",
        |client| client.import_begin("device-b", "hevy", "0.1.0", "workouts.csv", 12_345),
    );
    assert_eq!(data["importId"], json!("imp-1"));
    assert_eq!(data["windowBytes"], json!(262144));
    assert!(
        request.starts_with("POST /v1/node/connectors/import/begin "),
        "{request}"
    );
    let body = &request[request.find("\r\n\r\n").expect("header end") + 4..];
    let parsed: Value = serde_json::from_str(body).expect("the request body is json");
    assert_eq!(parsed["node"], json!("device-b"));
    assert_eq!(parsed["id"], json!("hevy"));
    assert_eq!(parsed["version"], json!("0.1.0"));
    assert_eq!(parsed["fileName"], json!("workouts.csv"));
    assert_eq!(parsed["totalBytes"], json!(12_345));
}

#[test]
fn import_chunk_posts_one_window_per_request() {
    let (request, data) = wire_call(
        "{\"ok\":true,\"data\":{\"ack\":7,\"receivedBytes\":1792}}",
        |client| client.import_chunk("device-b", "imp-1", 7, "date,km\n2026-01-01,5.2"),
    );
    assert_eq!(data["ack"], json!(7));
    assert_eq!(data["receivedBytes"], json!(1792));
    assert!(
        request.starts_with("POST /v1/node/connectors/import/chunk "),
        "{request}"
    );
    let body = &request[request.find("\r\n\r\n").expect("header end") + 4..];
    let parsed: Value = serde_json::from_str(body).expect("the request body is json");
    assert_eq!(parsed["node"], json!("device-b"));
    assert_eq!(parsed["importId"], json!("imp-1"));
    assert_eq!(parsed["seq"], json!(7));
    assert_eq!(parsed["text"], json!("date,km\n2026-01-01,5.2"));
}

#[test]
fn import_chunk_over_the_window_cap_is_refused_client_side() {
    let dir = TempDir::new("import-chunk-cap");
    write_lock(dir.path(), 1, &token());
    let client = NodeClient::new(Some(dir.path().to_path_buf()));
    let over = "x".repeat(MAX_WINDOW_BYTES + 1);
    let error = client
        .import_chunk("device-b", "imp-1", 0, &over)
        .expect_err("over the 256 KiB window");
    assert!(error.contains("256 KiB"), "unexpected: {error}");
}

#[test]
fn import_chunk_whose_escaped_body_exceeds_the_http_cap_is_refused_client_side() {
    // A window within the 256 KiB raw cap can still encode over the node's
    // 1 MiB HTTP body cap when escaping inflates it (a control character
    // becomes \uXXXX, 6x). The Manager refuses locally, naming the HTTP
    // limit, instead of letting the node answer a bare 413. No lock
    // anywhere: the refusal must name the limit, not the lock.
    let dir = TempDir::new("import-chunk-http-cap");
    let client = NodeClient::new(Some(dir.path().to_path_buf()));
    let text = "\u{1}".repeat(MAX_WINDOW_BYTES);
    let error = client
        .import_chunk("device-b", "imp-1", 0, &text)
        .expect_err("the escaped chunk body is over the HTTP cap");
    assert!(error.contains("HTTP"), "unexpected: {error}");
    assert!(error.contains("1 MiB"), "unexpected: {error}");
}

#[test]
fn import_finish_cancel_and_status_post_their_routes() {
    for (op, route, reply) in [
        (
            "finish",
            "finish",
            "{\"ok\":true,\"data\":{\"ok\":true,\"counts\":{\"rows\":3}}}",
        ),
        (
            "cancel",
            "cancel",
            "{\"ok\":true,\"data\":{\"cancelled\":true}}",
        ),
        (
            "status",
            "status",
            "{\"ok\":true,\"data\":{\"state\":\"active\",\"receivedBytes\":128,\"nextSeq\":2}}",
        ),
    ] {
        let (request, data) = wire_call(reply, |client| match op {
            "finish" => client.import_finish("device-b", "imp-1"),
            "cancel" => client.import_cancel("device-b", "imp-1"),
            _ => client.import_status("device-b", "imp-1"),
        });
        assert!(
            request.starts_with(&format!("POST /v1/node/connectors/import/{route} ")),
            "{request}"
        );
        let body = &request[request.find("\r\n\r\n").expect("header end") + 4..];
        let parsed: Value = serde_json::from_str(body).expect("the request body is json");
        assert_eq!(parsed["node"], json!("device-b"), "{op}");
        assert_eq!(parsed["importId"], json!("imp-1"), "{op}");
        assert!(data.is_object(), "{op}");
    }
}

#[test]
fn the_window_reader_slices_utf8_safe_windows() {
    // Multi-byte chars placed so a naive byte cut would split them.
    let mut content = String::new();
    for index in 0..50 {
        content.push_str(&format!("row{index},€日本語,5.2\n"));
    }
    let bytes = content.as_bytes();
    let mut reader = WindowReader::new(bytes, 64);
    let mut windows = Vec::new();
    while let Some(window) = reader.next_window().expect("valid UTF-8") {
        assert!(window.len() <= 64, "window over the cap: {}", window.len());
        windows.push(window);
    }
    assert!(windows.len() > 1, "expected several windows");
    // No window splits a code point and nothing is lost or reordered.
    assert_eq!(windows.concat(), content);
}

#[test]
fn the_window_reader_carries_a_split_char_into_the_next_window() {
    // A 3-byte char straddling the window edge moves wholly into the next
    // window instead of being split.
    let mut content = "a".repeat(63);
    content.push('€'); // 3 bytes: positions 63..66
    content.push('b');
    let mut reader = WindowReader::new(content.as_bytes(), 64);
    let first = reader.next_window().expect("ok").expect("a window");
    assert_eq!(first.len(), 63, "the char moved whole into the next window");
    let second = reader.next_window().expect("ok").expect("a window");
    assert_eq!(second, "€b");
    assert_eq!(reader.next_window().expect("ok"), None);
}

#[test]
fn the_window_reader_reads_a_real_file_incrementally() {
    let dir = TempDir::new("import-reader-file");
    let path = dir.path().join("data.csv");
    let mut content = String::new();
    for index in 0..200 {
        content.push_str(&format!("2026-01-{:02},workout €{index}\n", index % 28 + 1));
    }
    std::fs::write(&path, &content).expect("write the file");
    let mut reader =
        WindowReader::from_path(path.to_str().expect("utf-8 path"), DEFAULT_WINDOW_BYTES)
            .expect("open the file");
    let mut windows = Vec::new();
    while let Some(window) = reader.next_window().expect("valid UTF-8") {
        assert!(window.len() <= DEFAULT_WINDOW_BYTES);
        windows.push(window);
    }
    assert_eq!(windows.concat(), content);
}

#[test]
fn the_window_reader_refuses_invalid_utf8_honestly() {
    let bytes = [0x66, 0x80, 0x6F]; // a stray continuation byte
    let mut reader = WindowReader::new(&bytes[..], 64);
    let error = reader.next_window().expect_err("invalid UTF-8");
    assert!(error.contains("UTF-8"), "unexpected: {error}");
}

#[test]
fn the_one_shot_import_ops_validate_their_args_before_discovery() {
    let dir = TempDir::new("import-ops-args");
    let client = NodeClient::new(Some(dir.path().to_path_buf()));

    let error =
        run("connectors.import.begin", &json!({}), &client).expect_err("begin without args");
    assert!(error.contains("node"), "unexpected: {error}");

    let error = run(
        "connectors.import.chunk",
        &json!({ "node": "device-b", "importId": "imp-1" }),
        &client,
    )
    .expect_err("chunk without seq");
    assert!(error.contains("seq"), "unexpected: {error}");

    let error = run(
        "connectors.import.finish",
        &json!({ "node": "device-b" }),
        &client,
    )
    .expect_err("finish without importId");
    assert!(error.contains("import id"), "unexpected: {error}");

    // Valid one-shot args pass validation and fail only at discovery.
    let error = run(
        "connectors.import.status",
        &json!({ "node": "device-b", "importId": "imp-1" }),
        &client,
    )
    .expect_err("no lock, not running");
    assert!(error.contains("not running"), "unexpected: {error}");
}

#[test]
fn a_session_without_a_version_is_refused_before_discovery() {
    let dir = TempDir::new("session-no-version");
    let client = NodeClient::new(Some(dir.path().to_path_buf()));
    let args = json!({
        "node": "device-b",
        "id": "hevy",
        "fileName": "data.csv",
        "path": dir.path().join("data.csv").to_str().expect("utf-8 path"),
    });
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let (_events, mut emit) = super::import_fake::collect_events();
    let outcome = super::import::run_session(&client, &args, &cancel, &mut emit);
    let super::import::SessionOutcome::Failed("begin", message) = outcome else {
        panic!("expected a begin-stage failure");
    };
    assert!(message.contains("version"), "unexpected: {message}");
}

#[test]
fn the_default_window_is_the_contract_256_kib() {
    assert_eq!(DEFAULT_WINDOW_BYTES, 262_144);
}
