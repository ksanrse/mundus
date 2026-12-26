//! End-to-end streaming import (contract v3) — happy paths: two fully
//! paired node hosts over iroh loopback, the origin driving
//! `connectors.import.*` against the TARGET. Data text only crosses P2P;
//! the package resolves from the target's own install dir and one
//! persisted VM per importId feeds the windows.
//!
//! Refusals, cancel and resume live in `remote_connector_import_session.rs`;
//! the shared harness and import helpers live in `remote_shared/`.

mod remote_shared;

use remote_shared::{
    import_begin_params, import_chunk_params, import_session_params, import_spool_file, pair,
    windows, write_fixture_package, TestNode, IMPORTER_ENTRY, MEASURE_ENTRY,
};
use serde_json::json;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn streaming_import_real_rows_land_on_the_target() {
    let node_a = TestNode::open("device-a").await;
    let node_b = TestNode::open("device-b").await;
    // The importer is installed on the TARGET only, beforehand — the
    // local install is the approval act; only data text crosses P2P.
    let package = write_fixture_package(
        &node_b,
        "importer",
        "1.0.0",
        IMPORTER_ENTRY,
        &["objects.upsert"],
    );
    node_b
        .runtime
        .install(&package)
        .expect("install importer on B");
    pair(&node_a, &node_b).await;

    let csv = "run,2026-03-01T10:00:00.000Z,1500\n\
               swim,2026-03-02T08:00:00.000Z,900\n\
               ride,2026-03-03T09:30:00.000Z,2700\n\
               run,2026-03-04T10:00:00.000Z,1800\n\
               swim,2026-03-05T08:00:00.000Z,1200\n";
    // Small windows on purpose: rows split across windows must parse
    // exactly once (the carry lives in the target VM's globals).
    let parts = windows(csv, 40);
    assert!(parts.len() >= 3, "the fixture spans several windows");

    let begun = node_a
        .node_op(
            &node_b,
            "connectors.import.begin",
            import_begin_params("importer", "1.0.0", "workouts.csv", csv.len()),
        )
        .await;
    assert_eq!(begun["ok"], json!(true), "{begun}");
    let import_id = begun["payload"]["importId"]
        .as_str()
        .expect("import id")
        .to_string();
    assert_eq!(begun["payload"]["windowBytes"], json!(262144), "{begun}");
    assert!(import_spool_file(&node_b, &import_id).exists());

    // Send the windows; re-send window 0 after window 1 — an applied seq
    // re-send is a no-op ack (idempotency), not a double apply.
    let mut last_received = 0u64;
    for (seq, part) in parts.iter().enumerate() {
        let acked = node_a
            .node_op(
                &node_b,
                "connectors.import.chunk",
                import_chunk_params(&import_id, seq, part),
            )
            .await;
        assert_eq!(acked["ok"], json!(true), "{acked}");
        assert_eq!(acked["payload"]["ack"], json!(seq), "{acked}");
        last_received = acked["payload"]["receivedBytes"]
            .as_u64()
            .expect("received bytes");
        if seq == 1 {
            let resent = node_a
                .node_op(
                    &node_b,
                    "connectors.import.chunk",
                    import_chunk_params(&import_id, 0, &parts[0]),
                )
                .await;
            assert_eq!(resent["ok"], json!(true), "{resent}");
            assert_eq!(
                resent["payload"]["receivedBytes"]
                    .as_u64()
                    .expect("received"),
                last_received,
                "a re-send must not advance receivedBytes: {resent}"
            );
        }
    }

    // Status mid-transfer: the resume coordinates.
    let status = node_a
        .node_op(
            &node_b,
            "connectors.import.status",
            import_session_params(&import_id),
        )
        .await;
    assert_eq!(status["ok"], json!(true), "{status}");
    assert_eq!(status["payload"]["state"], json!("receiving"), "{status}");
    assert_eq!(status["payload"]["nextSeq"], json!(parts.len()), "{status}");
    assert_eq!(
        status["payload"]["receivedBytes"],
        json!(last_received),
        "{status}"
    );

    // Finish: the done window returns the entry's own result.
    let finished = node_a
        .node_op(
            &node_b,
            "connectors.import.finish",
            import_session_params(&import_id),
        )
        .await;
    assert_eq!(finished["ok"], json!(true), "{finished}");
    assert_eq!(finished["payload"]["ok"], json!(true), "{finished}");
    assert_eq!(
        finished["payload"]["counts"]["rows"],
        json!(5),
        "{finished}"
    );
    assert!(
        !import_spool_file(&node_b, &import_id).exists(),
        "the spool is cleaned on finish"
    );

    // The rows really landed on the TARGET's kernel.
    let first = node_b
        .call("objects.get", json!({ "id": "w-1" }))
        .await
        .expect("read back row 1 on the target");
    assert_eq!(first["propsJson"]["activity"], json!("run"), "{first}");
    let fifth = node_b
        .call("objects.get", json!({ "id": "w-5" }))
        .await
        .expect("read back row 5 on the target");
    assert_eq!(fifth["propsJson"]["activity"], json!("swim"), "{fifth}");
    assert_eq!(fifth["propsJson"]["durationSec"], json!(1200), "{fifth}");
    // The origin never had the package — execution happened on the target.
    assert_eq!(node_a.runtime.list()["connectors"], json!([]));

    node_a.shutdown().await;
    node_b.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn streaming_import_beyond_one_mib_flows_in_windows() {
    let node_a = TestNode::open("device-a").await;
    let node_b = TestNode::open("device-b").await;
    let package = write_fixture_package(&node_b, "measure", "1.0.0", MEASURE_ENTRY, &[]);
    node_b
        .runtime
        .install(&package)
        .expect("install measure on B");
    pair(&node_a, &node_b).await;

    // ~2 MiB of rows — beyond the single-message 1 MiB limit of
    // connectors.run, carried across 256 KiB windows instead.
    let row = "run,2026-03-01T10:00:00.000Z,1500\n";
    let rows = 60_000;
    let csv = row.repeat(rows);
    assert!(csv.len() > 1024 * 1024, "the fixture exceeds 1 MiB");
    let parts = windows(&csv, 256 * 1024);
    assert!(parts.len() >= 8, "the fixture spans many windows");

    let begun = node_a
        .node_op(
            &node_b,
            "connectors.import.begin",
            import_begin_params("measure", "1.0.0", "big.csv", csv.len()),
        )
        .await;
    assert_eq!(begun["ok"], json!(true), "{begun}");
    let import_id = begun["payload"]["importId"]
        .as_str()
        .expect("import id")
        .to_string();

    for (seq, part) in parts.iter().enumerate() {
        let acked = node_a
            .node_op(
                &node_b,
                "connectors.import.chunk",
                import_chunk_params(&import_id, seq, part),
            )
            .await;
        assert_eq!(acked["ok"], json!(true), "window {seq}: {acked}");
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
        json!(rows),
        "every row counted exactly once across windows: {finished}"
    );
    assert_eq!(
        finished["payload"]["counts"]["bytes"],
        json!(csv.len()),
        "every byte accounted for: {finished}"
    );

    node_a.shutdown().await;
    node_b.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn streaming_import_beyond_sixteen_mib_stays_within_vm_memory_cap() {
    let node_a = TestNode::open("device-a").await;
    let node_b = TestNode::open("device-b").await;
    let package = write_fixture_package(&node_b, "measure", "1.0.0", MEASURE_ENTRY, &[]);
    node_b
        .runtime
        .install(&package)
        .expect("install measure on B");
    pair(&node_a, &node_b).await;

    // >16 MiB of rows — strictly larger than the 16 MiB per-VM memory cap
    // (`VmLimits::default().memory_limit_bytes`), proving the target's VM
    // streams 256 KiB windows without retaining the full input in memory.
    let row = "run,2026-03-01T10:00:00.000Z,1500\n";
    let rows = 540_000;
    let csv = row.repeat(rows);
    assert!(
        csv.len() > 16 * 1024 * 1024,
        "the fixture exceeds the 16 MiB VM memory cap ({} bytes)",
        csv.len()
    );
    let parts = windows(&csv, 256 * 1024);
    assert!(parts.len() > 64, "the fixture spans >64 windows");

    let begun = node_a
        .node_op(
            &node_b,
            "connectors.import.begin",
            import_begin_params("measure", "1.0.0", "huge.csv", csv.len()),
        )
        .await;
    assert_eq!(begun["ok"], json!(true), "{begun}");
    let import_id = begun["payload"]["importId"]
        .as_str()
        .expect("import id")
        .to_string();

    for (seq, part) in parts.iter().enumerate() {
        let acked = node_a
            .node_op(
                &node_b,
                "connectors.import.chunk",
                import_chunk_params(&import_id, seq, part),
            )
            .await;
        assert_eq!(acked["ok"], json!(true), "window {seq}: {acked}");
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
        json!(rows),
        "every row counted exactly once across windows: {finished}"
    );
    assert_eq!(
        finished["payload"]["counts"]["bytes"],
        json!(csv.len()),
        "every byte accounted for: {finished}"
    );

    node_a.shutdown().await;
    node_b.shutdown().await;
}
