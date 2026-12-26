//! Tests for the finish-answer composition and the session lifecycle around
//! the phase-2 publish (variant B): the aggregated decision counts, the
//! capped items, the legacy verbatim path, seq idempotency, cancel/TTL
//! cleanup of every spool file, the phase-2 convergence read against the
//! real kernel, and the done ok:false fail-closed path.
//!
//! A child module of `connector_import_tests.rs`: `use super::*` sees that
//! file's helpers; the shared mock and entries live in `publish_support`.

use super::publish_support::{
    manager_with_publisher, publish_file, run_import, stage_file, MockPublisher, CONVERGE_ENTRY,
    DONE_FAIL_ENTRY, PUBLISH_ENTRY,
};
use super::*;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn skip_conflict_and_failed_decisions_publish_nothing() {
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
        "skip,2026-03-01T10:00:00.000Z,100\n",
        "conflict,2026-03-01T11:00:00.000Z,100\n",
        "fail,2026-03-01T12:00:00.000Z,100\n",
        "run,2026-03-01T13:00:00.000Z,100\n",
    );
    let (_import_id, finished) = run_import(&manager, "stager", text).await;

    assert_eq!(finished["counts"]["rows"], json!(4), "{finished}");
    assert_eq!(finished["counts"]["created"], json!(1), "{finished}");
    assert_eq!(finished["counts"]["skipped"], json!(1), "{finished}");
    assert_eq!(finished["counts"]["conflicts"], json!(1), "{finished}");
    assert_eq!(finished["counts"]["failed"], json!(1), "{finished}");
    assert_eq!(finished["applied"], json!(1), "{finished}");
    assert_eq!(finished["totalItems"], json!(4), "{finished}");
    let calls = publisher.calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(
        calls[0].len(),
        1,
        "only the create decision publishes an envelope"
    );
    assert_eq!(calls[0][0]["object"]["propsJson"]["activity"], json!("run"));

    close_host(host).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn finish_answer_caps_items_at_200_with_the_full_total() {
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

    let mut text = String::new();
    for i in 0..205_usize {
        text.push_str(&format!(
            "run,2026-03-01T10:{:02}:{:02}.000Z,100\n",
            i / 60,
            i % 60
        ));
    }
    let (_import_id, finished) = run_import(&manager, "stager", &text).await;

    assert_eq!(finished["counts"]["created"], json!(205), "{finished}");
    assert_eq!(finished["applied"], json!(205), "{finished}");
    assert_eq!(finished["totalItems"], json!(205), "{finished}");
    assert_eq!(
        finished["items"].as_array().expect("items").len(),
        200,
        "items are capped at 200"
    );
    let calls = publisher.calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].len(), 205, "all 205 envelopes in the one batch");

    close_host(host).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_legacy_entry_without_stage_answers_verbatim() {
    let temp = tempfile::tempdir().expect("tempdir");
    let data_dir = data_dir(&temp);
    let host = open_host(&data_dir).await;
    let publisher = Arc::new(MockPublisher::default());
    let source = temp.path().join("pkg");
    write_package(&source, "importer", STREAMING_ENTRY, &["objects.upsert"]);
    install(&data_dir, &source);
    let manager = manager_with_publisher(
        &data_dir,
        &host,
        Duration::from_secs(3600),
        publisher.clone(),
    );

    // The legacy entry writes directly during the windows and never stages.
    let window0 = "run,2026-03-01T10:00:00.000Z,1500\nsw";
    let window1 = "im,2026-03-02T08:00:00.000Z,900\n";
    let total = (window0.len() + window1.len()) as u64;
    let begun = manager
        .begin(
            "importer".to_string(),
            "1.0.0".to_string(),
            "workouts.csv".to_string(),
            total,
        )
        .await
        .expect("begin");
    let import_id = begun["importId"].as_str().expect("import id").to_string();
    manager
        .chunk(import_id.clone(), 0, window0.to_string())
        .await
        .expect("chunk 0");
    manager
        .chunk(import_id.clone(), 1, window1.to_string())
        .await
        .expect("chunk 1");
    let finished = manager.finish(import_id.clone()).await.expect("finish");

    // The answer is the entry's done result VERBATIM: no host-composed keys.
    assert_eq!(finished["ok"], json!(true), "{finished}");
    assert_eq!(finished["counts"]["rows"], json!(2), "{finished}");
    assert!(
        finished.get("applied").is_none(),
        "no applied key on the legacy path: {finished}"
    );
    assert!(finished.get("totalItems").is_none(), "{finished}");
    assert!(
        publisher.calls().is_empty(),
        "no batch publish on the legacy path"
    );
    assert!(
        !stage_file(&data_dir, &import_id).exists(),
        "a legacy entry never creates a stage spool"
    );
    // The legacy direct writes still landed during the windows.
    let row = host
        .call("objects.get", json!({ "id": "w-1" }))
        .await
        .expect("read back row 1");
    assert_eq!(row["propsJson"]["activity"], json!("run"), "{row}");

    close_host(host).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_resent_chunk_does_not_stage_twice() {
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
    let stage = stage_file(&data_dir, &import_id);
    let lines_after_first = std::fs::read_to_string(&stage)
        .expect("stage spool")
        .lines()
        .count();
    assert_eq!(lines_after_first, 2);

    // Idempotent re-send: a no-op ack, the VM is never re-fed, nothing is
    // staged twice.
    let resent = manager
        .chunk(import_id.clone(), 0, text.to_string())
        .await
        .expect("re-send is a no-op ack");
    assert_eq!(resent["ack"], json!(0), "{resent}");
    let lines_after_resend = std::fs::read_to_string(&stage)
        .expect("stage spool")
        .lines()
        .count();
    assert_eq!(
        lines_after_resend, lines_after_first,
        "a re-send must not stage again"
    );

    let finished = manager.finish(import_id.clone()).await.expect("finish");
    assert_eq!(finished["counts"]["rows"], json!(2), "{finished}");
    let calls = publisher.calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].len(), 2, "each row published exactly once");

    close_host(host).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cancel_and_ttl_sweep_delete_every_spool_file() {
    let temp = tempfile::tempdir().expect("tempdir");
    let data_dir = data_dir(&temp);
    let host = open_host(&data_dir).await;
    let publisher = Arc::new(MockPublisher::default());
    let source = temp.path().join("pkg");
    write_package(&source, "stager", PUBLISH_ENTRY, &["objects.upsert"]);
    install(&data_dir, &source);

    // Cancel: every spool file goes, nothing publishes.
    let manager = manager_with_publisher(
        &data_dir,
        &host,
        Duration::from_secs(3600),
        publisher.clone(),
    );
    let begun = manager
        .begin(
            "stager".to_string(),
            "1.0.0".to_string(),
            "w.csv".to_string(),
            1024,
        )
        .await
        .expect("begin");
    let import_id = begun["importId"].as_str().expect("import id").to_string();
    manager
        .chunk(
            import_id.clone(),
            0,
            "run,2026-03-01T10:00:00.000Z,100\n".to_string(),
        )
        .await
        .expect("chunk");
    assert!(stage_file(&data_dir, &import_id).exists());
    manager.cancel(import_id.clone()).await.expect("cancel");
    assert!(!spool_path(&data_dir, &import_id).exists());
    assert!(!stage_file(&data_dir, &import_id).exists());
    assert!(!publish_file(&data_dir, &import_id).exists());
    assert!(publisher.calls().is_empty(), "nothing publishes on cancel");

    // TTL sweep: same cleanup for an idle session.
    let manager = manager_with_publisher(
        &data_dir,
        &host,
        Duration::from_millis(50),
        publisher.clone(),
    );
    let begun = manager
        .begin(
            "stager".to_string(),
            "1.0.0".to_string(),
            "w.csv".to_string(),
            1024,
        )
        .await
        .expect("begin");
    let import_id = begun["importId"].as_str().expect("import id").to_string();
    manager
        .chunk(
            import_id.clone(),
            0,
            "run,2026-03-01T10:00:00.000Z,100\n".to_string(),
        )
        .await
        .expect("chunk");
    assert!(stage_file(&data_dir, &import_id).exists());
    tokio::time::sleep(Duration::from_millis(120)).await;
    let gone = manager.status(&import_id).expect_err("swept");
    assert!(gone.contains("not found"), "{gone}");
    assert!(!spool_path(&data_dir, &import_id).exists());
    assert!(!stage_file(&data_dir, &import_id).exists());
    assert!(
        publisher.calls().is_empty(),
        "nothing publishes on TTL sweep"
    );

    close_host(host).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn phase_two_convergence_reads_the_real_kernel() {
    let temp = tempfile::tempdir().expect("tempdir");
    let data_dir = data_dir(&temp);
    let host = open_host(&data_dir).await;
    let publisher = Arc::new(MockPublisher::default());
    let source = temp.path().join("pkg");
    write_package(
        &source,
        "converger",
        CONVERGE_ENTRY,
        &["objects.upsert", "objects.list"],
    );
    install(&data_dir, &source);
    let manager = manager_with_publisher(
        &data_dir,
        &host,
        Duration::from_secs(3600),
        publisher.clone(),
    );

    // Seed the object the entry will compute the id for, through the same
    // single-write envelope the host builds.
    let id = "w-run-2026-03-01T10-00-00-000Z";
    let envelope = crate::connector_writes::validated_workout_write(&json!({
        "id": id,
        "typeId": "core.workout",
        "props": {
            "activity": "run",
            "startedAt": "2026-03-01T10:00:00.000Z",
            "durationSec": 50,
            "source": "seed",
            "sourceId": id,
        },
    }))
    .expect("seed envelope");
    host.call("objects.upsert", json!({ "object": envelope }))
        .await
        .expect("seed the existing object");

    let text = "run,2026-03-01T10:00:00.000Z,100\n";
    let (_import_id, finished) = run_import(&manager, "converger", text).await;

    // The phase-2 group call read objects.list against the real kernel and
    // decided update; the host aggregated the decision and published the
    // resolved upsert through the one batch call.
    assert_eq!(finished["counts"]["updated"], json!(1), "{finished}");
    assert!(
        finished["counts"].get("created").is_none(),
        "no create happened: {finished}"
    );
    assert_eq!(finished["items"][0]["listed"], json!(1), "{finished}");
    assert_eq!(finished["applied"], json!(1), "{finished}");
    let calls = publisher.calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].len(), 1);
    assert_eq!(calls[0][0]["object"]["id"], json!(id));
    assert_eq!(
        calls[0][0]["object"]["propsJson"]["durationSec"],
        json!(100),
        "the resolved update carries the imported duration"
    );

    close_host(host).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_done_ok_false_fails_the_finish_closed() {
    let temp = tempfile::tempdir().expect("tempdir");
    let data_dir = data_dir(&temp);
    let host = open_host(&data_dir).await;
    let publisher = Arc::new(MockPublisher::default());
    let source = temp.path().join("pkg");
    write_package(&source, "failer", DONE_FAIL_ENTRY, &[]);
    install(&data_dir, &source);
    let manager = manager_with_publisher(
        &data_dir,
        &host,
        Duration::from_secs(3600),
        publisher.clone(),
    );

    let begun = manager
        .begin(
            "failer".to_string(),
            "1.0.0".to_string(),
            "w.csv".to_string(),
            2,
        )
        .await
        .expect("begin");
    let import_id = begun["importId"].as_str().expect("import id").to_string();
    manager
        .chunk(import_id.clone(), 0, "x\n".to_string())
        .await
        .expect("chunk");
    let error = manager
        .finish(import_id.clone())
        .await
        .expect_err("ok:false at done fails the finish");
    assert!(error.contains("reported failure"), "{error}");
    assert!(!spool_path(&data_dir, &import_id).exists());
    assert!(publisher.calls().is_empty(), "nothing publishes on failure");
    let gone = manager.status(&import_id).expect_err("session removed");
    assert!(gone.contains("not found"), "{gone}");

    close_host(host).await;
}
