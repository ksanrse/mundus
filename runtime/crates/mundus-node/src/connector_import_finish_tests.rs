//! Tests for the finish all-or-nothing gate (contract v3): a finish whose
//! received bytes do not equal the declared totalBytes is a truncated
//! transfer — refused fail-closed (the done window never runs, the spool is
//! deleted, the session record removed) — while an exact match completes.
//! A child module of `connector_import_tests.rs`: `use super::*` sees that
//! file's helpers and entries.

use super::*;

/// An entry that publishes a summary object ONLY on the done window — a
/// refused (truncated) finish must prevent that done call from ever running.
const DONE_WRITE_ENTRY: &str = r#"var windows = 0;
function main(input) {
  var s = input.stream;
  if (s.done) {
    mundus.objects.upsert({
      id: "w-done",
      typeId: "core.workout",
      props: {
        activity: "done-marker",
        startedAt: "2026-03-01T10:00:00.000Z",
        durationSec: 1,
        source: "stream-import",
        sourceId: "w-done",
      },
    });
    return { ok: true, counts: { windows: windows }, items: [] };
  }
  windows += 1;
  return { ok: true, seq: s.seq };
}
"#;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn finish_refuses_a_truncated_transfer_fail_closed() {
    let temp = tempfile::tempdir().expect("tempdir");
    let data_dir = data_dir(&temp);
    let host = open_host(&data_dir).await;
    let source = temp.path().join("pkg");
    write_package(&source, "importer", DONE_WRITE_ENTRY, &["objects.upsert"]);
    install(&data_dir, &source);
    let manager = manager(&data_dir, &host, Duration::from_secs(3600));

    // Declared 1024 bytes, but only one short row is ever sent.
    let row = "run,2026-03-01T10:00:00.000Z,1500\n";
    let begun = manager
        .begin(
            "importer".to_string(),
            "1.0.0".to_string(),
            "workouts.csv".to_string(),
            1024,
        )
        .await
        .expect("begin");
    let import_id = begun["importId"].as_str().expect("import id").to_string();
    manager
        .chunk(import_id.clone(), 0, row.to_string())
        .await
        .expect("the partial chunk applies");
    let spool = spool_path(&data_dir, &import_id);
    assert!(spool.exists());

    let error = manager
        .finish(import_id.clone())
        .await
        .expect_err("a truncated finish is refused");
    assert!(error.contains("truncated"), "{error}");
    assert!(
        error.contains(&format!("received {} of 1024", row.len())),
        "{error}"
    );
    // Fail-closed, exactly like a failed window feed: the done window never
    // ran (no summary object published), the spool is deleted and the
    // session record is gone.
    assert_no_object(
        host.call("objects.get", json!({ "id": "w-done" })).await,
        "w-done",
    );
    assert!(!spool.exists(), "a refused finish deletes the spool");
    let gone = manager
        .status(&import_id)
        .expect_err("a refused finish removes the session");
    assert!(gone.contains("not found"), "{gone}");

    close_host(host).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn finish_with_exact_declared_bytes_completes() {
    let temp = tempfile::tempdir().expect("tempdir");
    let data_dir = data_dir(&temp);
    let host = open_host(&data_dir).await;
    let source = temp.path().join("pkg");
    write_package(&source, "importer", STREAMING_ENTRY, &["objects.upsert"]);
    install(&data_dir, &source);
    let manager = manager(&data_dir, &host, Duration::from_secs(3600));

    // The declared totalBytes equals the sent bytes exactly: finish passes.
    let row = "run,2026-03-01T10:00:00.000Z,1500\n";
    let begun = manager
        .begin(
            "importer".to_string(),
            "1.0.0".to_string(),
            "workouts.csv".to_string(),
            row.len() as u64,
        )
        .await
        .expect("begin");
    let import_id = begun["importId"].as_str().expect("import id").to_string();
    manager
        .chunk(import_id.clone(), 0, row.to_string())
        .await
        .expect("the chunk applies");

    let finished = manager.finish(import_id.clone()).await.expect("finish");
    assert_eq!(finished["ok"], json!(true), "{finished}");
    assert_eq!(finished["counts"]["rows"], json!(1), "{finished}");
    let status = manager.status(&import_id).expect("status after finish");
    assert_eq!(status["state"], json!("finished"), "{status}");
    assert_eq!(status["receivedBytes"], json!(row.len()), "{status}");

    close_host(host).await;
}
