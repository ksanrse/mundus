//! Tests for the streaming-import session runner (contract v3) against the
//! fake relay in `import_fake.rs`: the op sequence, window sizes <= 256 KiB,
//! monotonic seqs, resume re-sending only unacked seqs, cancel stopping the
//! sending, and finish returning the entry result verbatim.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use serde_json::json;

use super::import::{run_session, SessionEvent, SessionOutcome};
use super::import_fake::{collect_events, relay_client, session_args, Captured, FakeRelay};
use super::remote::MAX_WINDOW_BYTES;

#[test]
fn a_fresh_session_streams_windows_in_order_and_finishes_verbatim() {
    // Content with multi-byte chars so the UTF-8-safe splitting is exercised.
    let mut content = String::new();
    for index in 0..40 {
        content.push_str(&format!("row{index},€日本語,{index}.5\n"));
    }
    let received = Arc::new(Mutex::new(0u64));
    let received_responder = Arc::clone(&received);
    let relay = FakeRelay::start(move |path, body| {
        if path.ends_with("/begin") {
            return (
                200,
                "{\"ok\":true,\"data\":{\"importId\":\"imp-1\",\"windowBytes\":64}}".to_owned(),
            );
        }
        if path.ends_with("/chunk") {
            let seq = body["seq"].as_u64().expect("seq");
            let text = body["text"].as_str().expect("text");
            let mut received = received_responder.lock().expect("received");
            *received += text.len() as u64;
            return (
                200,
                format!(
                    "{{\"ok\":true,\"data\":{{\"ack\":{seq},\"receivedBytes\":{}}}}}",
                    *received
                ),
            );
        }
        (
            200,
            "{\"ok\":true,\"data\":{\"ok\":true,\"counts\":{\"rows\":40},\"items\":[\"a\",\"b\"]}}"
                .to_owned(),
        )
    });
    let (dir, client) = relay_client(&relay, "session-fresh");
    let args = session_args(&dir, &content, None);
    let cancel = AtomicBool::new(false);
    let (events, mut emit) = collect_events();

    let outcome = run_session(&client, &args, &cancel, &mut emit);

    // finish returns the entry result verbatim.
    let SessionOutcome::Finished(data) = outcome else {
        panic!("expected a finished session");
    };
    assert_eq!(data["counts"]["rows"], json!(40));
    assert_eq!(data["items"], json!(["a", "b"]));

    let requests = relay.requests();
    let paths: Vec<&str> = requests.iter().map(|r| r.path.as_str()).collect();
    assert_eq!(paths[0], "/v1/node/connectors/import/begin");
    assert_eq!(
        paths.last().expect("last"),
        &"/v1/node/connectors/import/finish"
    );
    let chunks: Vec<&Captured> = requests
        .iter()
        .filter(|r| r.path.ends_with("/chunk"))
        .collect();
    // Seq monotonic from 0, one request per window, each within the window
    // the begin answer named (64 bytes here, never above 256 KiB).
    assert!(chunks.len() > 1, "expected several chunks");
    for (index, chunk) in chunks.iter().enumerate() {
        assert_eq!(chunk.method, "POST");
        assert_eq!(chunk.body["seq"], json!(index as u64), "seq monotonic");
        let text = chunk.body["text"].as_str().expect("text");
        assert!(text.len() <= 64, "window over the begin windowBytes");
        assert!(text.len() <= MAX_WINDOW_BYTES, "window over 256 KiB");
    }
    // The windows reassemble the file exactly: UTF-8-safe splits lose nothing.
    let sent: String = chunks
        .iter()
        .map(|c| c.body["text"].as_str().expect("text"))
        .collect();
    assert_eq!(sent, content);
    // The begin body carries the contract fields.
    let begin = &requests[0].body;
    assert_eq!(begin["node"], json!("device-b"));
    assert_eq!(begin["id"], json!("hevy"));
    assert_eq!(begin["version"], json!("0.1.0"));
    assert_eq!(begin["fileName"], json!("data.csv"));
    assert_eq!(begin["totalBytes"], json!(content.len()));
    // Progress events track receivedBytes/totalBytes up to the whole file.
    let events = events.lock().expect("events");
    let last_progress = events
        .iter()
        .rev()
        .find(|e| e.starts_with("progress:"))
        .expect("a progress event");
    assert_eq!(
        last_progress,
        &format!(
            "progress:{}:{}/{}",
            chunks.len() - 1,
            content.len(),
            content.len()
        )
    );
    assert!(events.iter().any(|e| e == "op:begin:ok"));
    assert!(events.iter().any(|e| e == "op:finish:ok"));
    assert_eq!(*received.lock().expect("received"), content.len() as u64);
}

#[test]
fn a_resumed_session_re_sends_only_unacked_seqs() {
    let content = "x".repeat(300); // 5 windows of 64 bytes
                                   // Phase 1: the link drops at chunk seq 2.
    let relay = FakeRelay::start(|path, body| {
        if path.ends_with("/begin") {
            return (
                200,
                "{\"ok\":true,\"data\":{\"importId\":\"imp-1\",\"windowBytes\":64}}".to_owned(),
            );
        }
        if path.ends_with("/chunk") {
            let seq = body["seq"].as_u64().expect("seq");
            if seq == 2 {
                return (
                    500,
                    "{\"ok\":false,\"error\":\"target_error: link dropped\"}".to_owned(),
                );
            }
            return (
                200,
                format!(
                    "{{\"ok\":true,\"data\":{{\"ack\":{seq},\"receivedBytes\":{}}}}}",
                    (seq + 1) * 64
                ),
            );
        }
        (200, "{\"ok\":true,\"data\":{}}".to_owned())
    });
    let (dir, client) = relay_client(&relay, "session-resume-a");
    let args = session_args(&dir, &content, None);
    let cancel = AtomicBool::new(false);
    let (_events, mut emit) = collect_events();
    let outcome = run_session(&client, &args, &cancel, &mut emit);
    assert!(
        matches!(outcome, SessionOutcome::Failed("chunk", _)),
        "phase 1 fails at the dropped chunk"
    );
    let phase_one_seqs: Vec<u64> = relay
        .requests()
        .iter()
        .filter(|r| r.path.ends_with("/chunk"))
        .map(|r| r.body["seq"].as_u64().expect("seq"))
        .collect();
    assert_eq!(phase_one_seqs, vec![0, 1, 2]);
    drop(relay);

    // Phase 2: resume with the importId; status names nextSeq 2.
    let relay = FakeRelay::start(|path, body| {
        if path.ends_with("/status") {
            assert_eq!(body["importId"], json!("imp-1"));
            return (
                200,
                "{\"ok\":true,\"data\":{\"state\":\"active\",\"receivedBytes\":128,\"nextSeq\":2}}"
                    .to_owned(),
            );
        }
        if path.ends_with("/chunk") {
            let seq = body["seq"].as_u64().expect("seq");
            return (
                200,
                format!(
                    "{{\"ok\":true,\"data\":{{\"ack\":{seq},\"receivedBytes\":{}}}}}",
                    128 + (seq - 1) * 64
                ),
            );
        }
        (
            200,
            "{\"ok\":true,\"data\":{\"ok\":true,\"counts\":{\"rows\":5}}}".to_owned(),
        )
    });
    let (_dir2, client) = relay_client(&relay, "session-resume-b");
    let args = session_args(&dir, &content, Some("imp-1"));
    let cancel = AtomicBool::new(false);
    let (events, mut emit) = collect_events();
    let outcome = run_session(&client, &args, &cancel, &mut emit);
    let SessionOutcome::Finished(data) = outcome else {
        panic!("expected the resumed session to finish");
    };
    assert_eq!(data["counts"]["rows"], json!(5));

    let requests = relay.requests();
    let paths: Vec<&str> = requests.iter().map(|r| r.path.as_str()).collect();
    // The resume asks status first, then re-sends only from nextSeq.
    assert_eq!(paths[0], "/v1/node/connectors/import/status");
    let seqs: Vec<u64> = requests
        .iter()
        .filter(|r| r.path.ends_with("/chunk"))
        .map(|r| r.body["seq"].as_u64().expect("seq"))
        .collect();
    assert_eq!(seqs, vec![2, 3, 4], "only unacked seqs are re-sent");
    assert_eq!(
        paths.last().expect("last"),
        &"/v1/node/connectors/import/finish"
    );
    let events = events.lock().expect("events");
    assert!(events.iter().any(|e| e == "op:status:ok"));
}

#[test]
fn a_cancelled_session_stops_sending_and_sends_the_cancel_op() {
    let content = "y".repeat(600); // many windows of 64 bytes
    let relay = FakeRelay::start(|path, body| {
        if path.ends_with("/begin") {
            return (
                200,
                "{\"ok\":true,\"data\":{\"importId\":\"imp-1\",\"windowBytes\":64}}".to_owned(),
            );
        }
        if path.ends_with("/chunk") {
            let seq = body["seq"].as_u64().expect("seq");
            return (
                200,
                format!(
                    "{{\"ok\":true,\"data\":{{\"ack\":{seq},\"receivedBytes\":{}}}}}",
                    (seq + 1) * 64
                ),
            );
        }
        if path.ends_with("/cancel") {
            return (
                200,
                "{\"ok\":true,\"data\":{\"cancelled\":true}}".to_owned(),
            );
        }
        (200, "{\"ok\":true,\"data\":{}}".to_owned())
    });
    let (dir, client) = relay_client(&relay, "session-cancel");
    let args = session_args(&dir, &content, None);
    let cancel = Arc::new(AtomicBool::new(false));
    let cancel_flag = Arc::clone(&cancel);
    let mut progress_count = 0;
    let mut emit = move |event: SessionEvent| {
        if matches!(event, SessionEvent::Progress(_)) {
            progress_count += 1;
            if progress_count == 2 {
                cancel_flag.store(true, Ordering::Relaxed);
            }
        }
    };

    let outcome = run_session(&client, &args, &cancel, &mut emit);

    assert!(matches!(outcome, SessionOutcome::Cancelled));
    let requests = relay.requests();
    let paths: Vec<&str> = requests.iter().map(|r| r.path.as_str()).collect();
    // begin, two chunks, then cancel — no further chunks and no finish.
    assert_eq!(
        paths,
        vec![
            "/v1/node/connectors/import/begin",
            "/v1/node/connectors/import/chunk",
            "/v1/node/connectors/import/chunk",
            "/v1/node/connectors/import/cancel",
        ]
    );
    let cancel_body = &requests[3].body;
    assert_eq!(cancel_body["node"], json!("device-b"));
    assert_eq!(cancel_body["importId"], json!("imp-1"));
}

#[test]
fn finish_is_refused_locally_when_the_sent_bytes_are_short_of_the_declaration() {
    // The declared totalBytes exceeds what the file actually holds: the
    // manager's own byte count must stop the session before the finish op
    // is ever sent (defense in depth behind the target's finish gate).
    let content = "z".repeat(200); // windows of 64 bytes
    let relay = FakeRelay::start(|path, body| {
        if path.ends_with("/begin") {
            return (
                200,
                "{\"ok\":true,\"data\":{\"importId\":\"imp-1\",\"windowBytes\":64}}".to_owned(),
            );
        }
        if path.ends_with("/chunk") {
            let seq = body["seq"].as_u64().expect("seq");
            return (
                200,
                format!(
                    "{{\"ok\":true,\"data\":{{\"ack\":{seq},\"receivedBytes\":{}}}}}",
                    (seq + 1) * 64
                ),
            );
        }
        (200, "{\"ok\":true,\"data\":{}}".to_owned())
    });
    let (dir, client) = relay_client(&relay, "session-short");
    let mut args = session_args(&dir, &content, None);
    args["totalBytes"] = json!(content.len() + 5);
    let cancel = AtomicBool::new(false);
    let (events, mut emit) = collect_events();

    let outcome = run_session(&client, &args, &cancel, &mut emit);

    let SessionOutcome::Failed("finish", message) = outcome else {
        panic!("expected the finish gate to refuse the short transfer");
    };
    assert!(message.contains("declared bytes"), "{message}");
    assert!(
        message.contains(&format!("sent {} of {}", content.len(), content.len() + 5)),
        "{message}"
    );
    let requests = relay.requests();
    let paths: Vec<&str> = requests.iter().map(|r| r.path.as_str()).collect();
    assert!(
        !paths.iter().any(|p| p.ends_with("/finish")),
        "no finish op is sent for a short transfer: {paths:?}"
    );
    let events = events.lock().expect("events");
    assert!(events.iter().any(|e| e == "op:finish:err"), "{events:?}");
}

#[test]
fn a_resumed_session_counts_progress_from_the_status_received_bytes() {
    // Resume with acks that carry NO receivedBytes field: the progress
    // fallback must build on the status's receivedBytes (128), not on zero.
    let content = "x".repeat(300); // 5 windows of 64 bytes
    let relay = FakeRelay::start(|path, body| {
        if path.ends_with("/status") {
            return (
                200,
                concat!(
                    "{\"ok\":true,\"data\":{\"state\":\"receiving\",",
                    "\"receivedBytes\":128,\"nextSeq\":2}}"
                )
                .to_owned(),
            );
        }
        if path.ends_with("/chunk") {
            let seq = body["seq"].as_u64().expect("seq");
            return (200, format!("{{\"ok\":true,\"data\":{{\"ack\":{seq}}}}}"));
        }
        (
            200,
            "{\"ok\":true,\"data\":{\"ok\":true,\"counts\":{\"rows\":5}}}".to_owned(),
        )
    });
    let (dir, client) = relay_client(&relay, "session-resume-progress");
    let args = session_args(&dir, &content, Some("imp-1"));
    let cancel = AtomicBool::new(false);
    let (events, mut emit) = collect_events();

    let outcome = run_session(&client, &args, &cancel, &mut emit);

    assert!(
        matches!(outcome, SessionOutcome::Finished(_)),
        "the resumed session finishes"
    );
    let seqs: Vec<u64> = relay
        .requests()
        .iter()
        .filter(|r| r.path.ends_with("/chunk"))
        .map(|r| r.body["seq"].as_u64().expect("seq"))
        .collect();
    assert_eq!(seqs, vec![2, 3, 4], "only unacked seqs are re-sent");
    // Progress continues from the target's 128 received bytes: 192, 256,
    // then the 44-byte tail window reaches the whole 300.
    let events = events.lock().expect("events");
    for expected in [
        "progress:2:192/300",
        "progress:3:256/300",
        "progress:4:300/300",
    ] {
        assert!(
            events.iter().any(|e| e == expected),
            "missing {expected} in {events:?}"
        );
    }
}
