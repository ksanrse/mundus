//! Tests for the phase-2 drive + atomic publish core (variant B): the ONE
//! atomic batch call through the mocked [`BatchPublisher`] seam (wire shape
//! per PR #412: `{objects: [{"object": <envelope>}, ...]}` ->
//! `{ok:true, applied:N}`), the A,B,A interleaving inside one file, the
//! windowed group drive on the persisted VM, and the fail-closed publish
//! error paths.
//!
//! A child module of `connector_import_tests.rs`: `use super::*` sees that
//! file's helpers; the shared mock and entries live in `publish_support`.

use super::publish_support::{
    manager_with_publisher, publish_file, run_import, stage_file, MockPublisher, PUBLISH_ENTRY,
};
use super::*;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn staged_import_publishes_one_atomic_batch_at_finish() {
    let temp = tempfile::tempdir().expect("tempdir");
    let data_dir = data_dir(&temp);
    let host = open_host(&data_dir).await;
    let publisher = Arc::new(MockPublisher::default());
    let source = temp.path().join("pkg");
    write_package(&source, "stager", PUBLISH_ENTRY, &["objects.upsert"]);
    install(&data_dir, &source);
    let manager = manager_with_publisher(
        &data_dir,
        &host,
        Duration::from_secs(3600),
        publisher.clone(),
    );

    let text = "run,2026-03-01T10:00:00.000Z,100\nswim,2026-03-02T08:00:00.000Z,200\n";
    let (import_id, finished) = run_import(&manager, "stager", text).await;

    // The finish answer: done-result counts + host-aggregated decisions +
    // capped items + applied.
    assert_eq!(finished["ok"], json!(true), "{finished}");
    assert_eq!(finished["counts"]["rows"], json!(2), "{finished}");
    assert_eq!(finished["counts"]["created"], json!(2), "{finished}");
    assert_eq!(finished["applied"], json!(2), "{finished}");
    assert_eq!(finished["totalItems"], json!(2), "{finished}");
    assert_eq!(
        finished["items"].as_array().expect("items").len(),
        2,
        "{finished}"
    );
    assert_eq!(
        finished["items"][0]["identityKey"],
        json!("run|2026-03-01T10:00:00.000Z"),
        "{finished}"
    );
    assert_eq!(finished["items"][0]["groupIndex"], json!(0), "{finished}");
    assert_eq!(finished["items"][1]["groupIndex"], json!(1), "{finished}");
    assert_eq!(finished["items"][0]["groupCount"], json!(2), "{finished}");

    // ONE atomic batch call, both objects, in group order, each element the
    // single-upsert wire shape {"object": <envelope>}.
    let calls = publisher.calls();
    assert_eq!(calls.len(), 1, "exactly one batch publish");
    assert_eq!(calls[0].len(), 2);
    let first = &calls[0][0]["object"];
    assert_eq!(first["id"], json!("w-run-2026-03-01T10-00-00-000Z"));
    assert_eq!(first["typeId"], json!("core.workout"));
    assert_eq!(first["propsJson"]["activity"], json!("run"));
    assert_eq!(first["propsJson"]["durationSec"], json!(100));
    assert!(first["typeVersion"].as_str().is_some());
    assert_eq!(first["createdAt"], first["updatedAt"]);
    let second = &calls[0][1]["object"];
    assert_eq!(second["propsJson"]["activity"], json!("swim"));
    assert_eq!(second["propsJson"]["durationSec"], json!(200));

    // All three spool files cleaned; the record stays finished for status.
    assert!(!spool_path(&data_dir, &import_id).exists());
    assert!(!stage_file(&data_dir, &import_id).exists());
    assert!(!publish_file(&data_dir, &import_id).exists());
    let status = manager.status(&import_id).expect("status after finish");
    assert_eq!(status["state"], json!("finished"), "{status}");

    close_host(host).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn interleaved_identity_blocks_merge_in_file_order() {
    // The A,B,A case INSIDE one CSV: rows of workout A, then B, then A
    // again. Expect TWO workouts; A carries BOTH of its blocks, merged in
    // file order. This is distinct from a repeat import of one file.
    let temp = tempfile::tempdir().expect("tempdir");
    let data_dir = data_dir(&temp);
    let host = open_host(&data_dir).await;
    let publisher = Arc::new(MockPublisher::default());
    let source = temp.path().join("pkg");
    write_package(&source, "stager", PUBLISH_ENTRY, &["objects.upsert"]);
    install(&data_dir, &source);
    let manager = manager_with_publisher(
        &data_dir,
        &host,
        Duration::from_secs(3600),
        publisher.clone(),
    );

    let text = concat!(
        "run,2026-03-01T10:00:00.000Z,100\n",  // A block 1
        "swim,2026-03-02T08:00:00.000Z,200\n", // B block 1
        "run,2026-03-01T10:00:00.000Z,300\n",  // A block 2
        "run,2026-03-01T10:00:00.000Z,400\n",  // A block 2
        "swim,2026-03-02T08:00:00.000Z,500\n", // B block 2
    );
    let (_import_id, finished) = run_import(&manager, "stager", text).await;

    assert_eq!(finished["counts"]["rows"], json!(5), "{finished}");
    assert_eq!(finished["counts"]["created"], json!(2), "{finished}");
    assert_eq!(finished["applied"], json!(2), "{finished}");
    assert_eq!(finished["items"][0]["rows"], json!(3), "{finished}");
    assert_eq!(finished["items"][1]["rows"], json!(2), "{finished}");

    let calls = publisher.calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].len(), 2, "TWO workouts: A and B");
    // Group order = first appearance: A first.
    assert_eq!(calls[0][0]["object"]["propsJson"]["activity"], json!("run"));
    assert_eq!(
        calls[0][0]["object"]["propsJson"]["durationSec"],
        json!(800),
        "A merges BOTH blocks (100+300+400) in file order"
    );
    assert_eq!(
        calls[0][1]["object"]["propsJson"]["activity"],
        json!("swim")
    );
    assert_eq!(
        calls[0][1]["object"]["propsJson"]["durationSec"],
        json!(700),
        "B merges its blocks (200+500)"
    );

    close_host(host).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_group_spanning_multiple_windows_accumulates_in_the_vm() {
    let temp = tempfile::tempdir().expect("tempdir");
    let data_dir = data_dir(&temp);
    let host = open_host(&data_dir).await;
    let publisher = Arc::new(MockPublisher::default());
    let source = temp.path().join("pkg");
    write_package(&source, "stager", PUBLISH_ENTRY, &["objects.upsert"]);
    install(&data_dir, &source);
    let manager = manager_with_publisher(
        &data_dir,
        &host,
        Duration::from_secs(3600),
        publisher.clone(),
    );

    // Three rows of ONE identity with ~130 KB payloads: the group needs
    // more than one 256 KiB drive window, so the entry must accumulate
    // across windows and answer only on the group's done window.
    let blob = "x".repeat(130_000);
    let text = format!(
        "run,2026-03-01T10:00:00.000Z,100,{blob}\n\
         run,2026-03-01T10:00:00.000Z,200,{blob}\n\
         run,2026-03-01T10:00:00.000Z,300,{blob}\n"
    );
    let begun = manager
        .begin(
            "stager".to_string(),
            "1.0.0".to_string(),
            "w.csv".to_string(),
            text.len() as u64,
        )
        .await
        .expect("begin");
    let import_id = begun["importId"].as_str().expect("import id").to_string();
    // Two stream chunks (each within the 256 KiB window cap).
    let split = 200_000;
    manager
        .chunk(import_id.clone(), 0, text[..split].to_string())
        .await
        .expect("chunk 0");
    manager
        .chunk(import_id.clone(), 1, text[split..].to_string())
        .await
        .expect("chunk 1");
    let finished = manager.finish(import_id.clone()).await.expect("finish");

    assert_eq!(finished["counts"]["rows"], json!(3), "{finished}");
    assert_eq!(finished["counts"]["created"], json!(1), "{finished}");
    assert_eq!(
        finished["items"][0]["rows"],
        json!(3),
        "all three rows reached the one group: {finished}"
    );
    assert!(
        finished["items"][0]["windows"].as_u64().expect("windows") >= 2,
        "the group was driven in multiple windows: {finished}"
    );
    let calls = publisher.calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].len(), 1, "one workout published");
    assert_eq!(
        calls[0][0]["object"]["propsJson"]["durationSec"],
        json!(600),
        "the accumulated rows sum into one upsert"
    );

    close_host(host).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_invalid_upsert_at_group_fails_the_finish_publishing_zero() {
    let temp = tempfile::tempdir().expect("tempdir");
    let data_dir = data_dir(&temp);
    let host = open_host(&data_dir).await;
    let publisher = Arc::new(MockPublisher::default());
    let source = temp.path().join("pkg");
    write_package(&source, "stager", PUBLISH_ENTRY, &["objects.upsert"]);
    install(&data_dir, &source);
    let manager = manager_with_publisher(
        &data_dir,
        &host,
        Duration::from_secs(3600),
        publisher.clone(),
    );

    // The "bad" fifth column makes the entry drop durationSec from props —
    // the host's domain validation must refuse the envelope at publish.
    let text = "run,2026-03-01T10:00:00.000Z,100,,bad\n";
    let begun = manager
        .begin(
            "stager".to_string(),
            "1.0.0".to_string(),
            "w.csv".to_string(),
            text.len() as u64,
        )
        .await
        .expect("begin");
    let import_id = begun["importId"].as_str().expect("import id").to_string();
    manager
        .chunk(import_id.clone(), 0, text.to_string())
        .await
        .expect("chunk");
    let error = manager
        .finish(import_id.clone())
        .await
        .expect_err("an invalid upsert fails the finish");
    assert!(error.contains("group 0"), "{error}");
    assert!(
        error.contains("run|2026-03-01T10:00:00.000Z"),
        "the error names the group: {error}"
    );
    assert!(error.contains("schema"), "{error}");
    assert!(
        publisher.calls().is_empty(),
        "no batch call happens on a validation failure"
    );
    // Fail-closed: every spool deleted, the session record removed.
    assert!(!spool_path(&data_dir, &import_id).exists());
    assert!(!stage_file(&data_dir, &import_id).exists());
    assert!(!publish_file(&data_dir, &import_id).exists());
    let gone = manager.status(&import_id).expect_err("session removed");
    assert!(gone.contains("not found"), "{gone}");

    close_host(host).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_batch_publish_error_fails_the_finish_publishing_zero() {
    let temp = tempfile::tempdir().expect("tempdir");
    let data_dir = data_dir(&temp);
    let host = open_host(&data_dir).await;
    let publisher = Arc::new(MockPublisher::default());
    *publisher.failure.lock().expect("failure lock") = Some("kernel batch refused".to_string());
    let source = temp.path().join("pkg");
    write_package(&source, "stager", PUBLISH_ENTRY, &["objects.upsert"]);
    install(&data_dir, &source);
    let manager = manager_with_publisher(
        &data_dir,
        &host,
        Duration::from_secs(3600),
        publisher.clone(),
    );

    let text = "run,2026-03-01T10:00:00.000Z,100\n";
    let begun = manager
        .begin(
            "stager".to_string(),
            "1.0.0".to_string(),
            "w.csv".to_string(),
            text.len() as u64,
        )
        .await
        .expect("begin");
    let import_id = begun["importId"].as_str().expect("import id").to_string();
    manager
        .chunk(import_id.clone(), 0, text.to_string())
        .await
        .expect("chunk");
    let error = manager
        .finish(import_id.clone())
        .await
        .expect_err("a batch error fails the finish");
    assert!(error.contains("kernel batch refused"), "{error}");
    // The kernel op is all-or-nothing, so the rollback is atomic; the host
    // fail-closed cleanup removes every spool and the session record.
    assert!(!spool_path(&data_dir, &import_id).exists());
    assert!(!stage_file(&data_dir, &import_id).exists());
    assert!(!publish_file(&data_dir, &import_id).exists());
    let gone = manager.status(&import_id).expect_err("session removed");
    assert!(gone.contains("not found"), "{gone}");

    close_host(host).await;
}
