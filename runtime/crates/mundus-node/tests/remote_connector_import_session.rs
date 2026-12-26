//! End-to-end streaming import (contract v3) — session lifecycle: the
//! fail-closed refusals, cancel and the resume-from-status pattern, over
//! two fully paired node hosts on iroh loopback.
//!
//! Happy paths live in `remote_connector_import.rs`; the shared harness
//! and import helpers live in `remote_shared/`.

mod remote_shared;

use remote_shared::{
    import_begin_params, import_chunk_params, import_session_params, import_spool_file, pair,
    windows, write_fixture_package, TestNode, MEASURE_ENTRY,
};
use serde_json::json;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn streaming_import_refusals_fail_closed() {
    let node_a = TestNode::open("device-a").await;
    let node_b = TestNode::open("device-b").await;
    let stranger = TestNode::open("device-c").await;
    let package = write_fixture_package(&node_b, "measure", "1.0.0", MEASURE_ENTRY, &[]);
    node_b
        .runtime
        .install(&package)
        .expect("install measure on B");
    pair(&node_a, &node_b).await;
    stranger.start_sync().await;

    // Over the 256 KiB window: bad_request at the origin, no frame sent.
    let over_window = node_a
        .node_op(
            &node_b,
            "connectors.import.chunk",
            import_chunk_params("imp-1", 0, &"x".repeat(256 * 1024 + 1)),
        )
        .await;
    assert_eq!(over_window["ok"], json!(false), "{over_window}");
    assert_eq!(over_window["error"], json!("bad_request"), "{over_window}");
    assert!(
        over_window["message"]
            .as_str()
            .is_some_and(|message| message.contains("256 KiB window")),
        "the refusal names the window: {over_window}"
    );

    // Over the 512 MiB spool cap at begin.
    let over_cap = node_a
        .node_op(
            &node_b,
            "connectors.import.begin",
            import_begin_params("measure", "1.0.0", "big.csv", 512 * 1024 * 1024 + 1),
        )
        .await;
    assert_eq!(over_cap["ok"], json!(false), "{over_cap}");
    assert_eq!(over_cap["error"], json!("bad_request"), "{over_cap}");

    // Unknown connector at begin: the target refuses (run-by-id of an
    // already-installed package only).
    let unknown = node_a
        .node_op(
            &node_b,
            "connectors.import.begin",
            import_begin_params("ghost", "1.0.0", "a.csv", 10),
        )
        .await;
    assert_eq!(unknown["ok"], json!(false), "{unknown}");
    assert_eq!(unknown["error"], json!("target_error"), "{unknown}");
    assert!(
        unknown["message"]
            .as_str()
            .is_some_and(|message| message.contains("not installed")),
        "{unknown}"
    );

    // Version mismatch at begin.
    let mismatch = node_a
        .node_op(
            &node_b,
            "connectors.import.begin",
            import_begin_params("measure", "9.9.9", "a.csv", 10),
        )
        .await;
    assert_eq!(mismatch["ok"], json!(false), "{mismatch}");
    assert!(
        mismatch["message"]
            .as_str()
            .is_some_and(|message| message.contains("version mismatch")),
        "{mismatch}"
    );

    // Unknown import id on the session ops.
    let ghost = node_a
        .node_op(
            &node_b,
            "connectors.import.chunk",
            import_chunk_params("imp-ghost", 0, "x"),
        )
        .await;
    assert_eq!(ghost["ok"], json!(false), "{ghost}");
    assert_eq!(ghost["error"], json!("target_error"), "{ghost}");
    assert!(
        ghost["message"]
            .as_str()
            .is_some_and(|message| message.contains("not found")),
        "{ghost}"
    );

    // A gap seq on a live session is refused so the manager resends from
    // nextSeq.
    let begun = node_a
        .node_op(
            &node_b,
            "connectors.import.begin",
            import_begin_params("measure", "1.0.0", "a.csv", 1024),
        )
        .await;
    let import_id = begun["payload"]["importId"]
        .as_str()
        .expect("import id")
        .to_string();
    let gap = node_a
        .node_op(
            &node_b,
            "connectors.import.chunk",
            import_chunk_params(&import_id, 7, "x"),
        )
        .await;
    assert_eq!(gap["ok"], json!(false), "{gap}");
    assert_eq!(gap["error"], json!("target_error"), "{gap}");
    assert!(
        gap["message"]
            .as_str()
            .is_some_and(|message| message.contains("expected seq 0")),
        "{gap}"
    );
    node_a
        .node_op(
            &node_b,
            "connectors.import.cancel",
            import_session_params(&import_id),
        )
        .await;

    // A stranger target fails closed at the origin precheck.
    let stranger_result = node_a
        .node_op(
            &stranger,
            "connectors.import.begin",
            import_begin_params("measure", "1.0.0", "a.csv", 10),
        )
        .await;
    assert_eq!(stranger_result["ok"], json!(false), "{stranger_result}");
    assert_eq!(
        stranger_result["error"],
        json!("peer_offline"),
        "{stranger_result}"
    );

    node_a.shutdown().await;
    node_b.shutdown().await;
    stranger.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn streaming_import_cancel_and_resume_from_status() {
    let node_a = TestNode::open("device-a").await;
    let node_b = TestNode::open("device-b").await;
    let package = write_fixture_package(&node_b, "measure", "1.0.0", MEASURE_ENTRY, &[]);
    node_b
        .runtime
        .install(&package)
        .expect("install measure on B");
    pair(&node_a, &node_b).await;

    let row = "run,2026-03-01T10:00:00.000Z,1500\n";
    let csv = row.repeat(10);
    let parts = windows(&csv, 100);

    // Session 1: cancel mid-transfer.
    let begun = node_a
        .node_op(
            &node_b,
            "connectors.import.begin",
            import_begin_params("measure", "1.0.0", "a.csv", csv.len()),
        )
        .await;
    let import_id = begun["payload"]["importId"]
        .as_str()
        .expect("import id")
        .to_string();
    for (seq, part) in parts.iter().take(2).enumerate() {
        let acked = node_a
            .node_op(
                &node_b,
                "connectors.import.chunk",
                import_chunk_params(&import_id, seq, part),
            )
            .await;
        assert_eq!(acked["ok"], json!(true), "{acked}");
    }
    let cancelled = node_a
        .node_op(
            &node_b,
            "connectors.import.cancel",
            import_session_params(&import_id),
        )
        .await;
    assert_eq!(cancelled["ok"], json!(true), "{cancelled}");
    assert_eq!(
        cancelled["payload"]["cancelled"],
        json!(true),
        "{cancelled}"
    );
    assert!(
        !import_spool_file(&node_b, &import_id).exists(),
        "the spool is cleaned on cancel"
    );
    let status = node_a
        .node_op(
            &node_b,
            "connectors.import.status",
            import_session_params(&import_id),
        )
        .await;
    assert_eq!(status["payload"]["state"], json!("cancelled"), "{status}");
    let after = node_a
        .node_op(
            &node_b,
            "connectors.import.chunk",
            import_chunk_params(&import_id, 2, "x"),
        )
        .await;
    assert_eq!(after["ok"], json!(false), "{after}");
    assert!(
        after["message"]
            .as_str()
            .is_some_and(|message| message.contains("already cancelled")),
        "{after}"
    );

    // Session 2: the resume pattern — send part of the file, read status,
    // re-send from nextSeq (idempotent acks make the re-send safe), finish.
    let begun = node_a
        .node_op(
            &node_b,
            "connectors.import.begin",
            import_begin_params("measure", "1.0.0", "a.csv", csv.len()),
        )
        .await;
    let import_id = begun["payload"]["importId"]
        .as_str()
        .expect("import id")
        .to_string();
    for (seq, part) in parts.iter().take(3).enumerate() {
        let acked = node_a
            .node_op(
                &node_b,
                "connectors.import.chunk",
                import_chunk_params(&import_id, seq, part),
            )
            .await;
        assert_eq!(acked["ok"], json!(true), "{acked}");
    }
    // "Disconnect": the manager stops, then asks for the resume point.
    let status = node_a
        .node_op(
            &node_b,
            "connectors.import.status",
            import_session_params(&import_id),
        )
        .await;
    let next_seq = status["payload"]["nextSeq"].as_u64().expect("nextSeq") as usize;
    assert_eq!(next_seq, 3, "{status}");
    // Re-send from nextSeq — including one already-acked seq first to
    // prove the no-op ack — then the remainder.
    let resent = node_a
        .node_op(
            &node_b,
            "connectors.import.chunk",
            import_chunk_params(&import_id, 0, &parts[0]),
        )
        .await;
    assert_eq!(resent["ok"], json!(true), "{resent}");
    for (seq, part) in parts.iter().enumerate().skip(next_seq) {
        let acked = node_a
            .node_op(
                &node_b,
                "connectors.import.chunk",
                import_chunk_params(&import_id, seq, part),
            )
            .await;
        assert_eq!(acked["ok"], json!(true), "{acked}");
    }
    let finished = node_a
        .node_op(
            &node_b,
            "connectors.import.finish",
            import_session_params(&import_id),
        )
        .await;
    assert_eq!(finished["ok"], json!(true), "{finished}");
    assert_eq!(
        finished["payload"]["counts"]["rows"],
        json!(10),
        "the resumed import counts every row exactly once: {finished}"
    );

    node_a.shutdown().await;
    node_b.shutdown().await;
}
