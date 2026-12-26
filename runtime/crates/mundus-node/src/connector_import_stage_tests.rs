//! Tests for the phase-1 stage seam (variant B): the `mundus.import.stage`
//! host handler (JSONL records, shape validation, the permission gate), the
//! one-shot legacy fallback, and the host-side grouping semantics.
//!
//! A child module of `connector_import_tests.rs`: `use super::*` sees that
//! file's helpers and entries.

use super::*;
use crate::connector_import::stage::{group_records, records_from_params, StagedRecord};
use crate::connectors::{execute, ConnectorsOp};

/// A staging entry: parses rows incrementally and stages ONE record per row
/// (identityKey = activity+startedAt), capturing the stage answer; on group
/// calls it skips every group (publishes nothing) and reports what it saw.
const STAGE_ENTRY: &str = r#"var carry = "";
var rowSeq = 0;
var lastStage = null;
var groupRows = [];
function main(input) {
  if (input.stream) {
    var s = input.stream;
    carry += s.text;
    var lines = carry.split("\n");
    carry = lines.pop();
    for (var i = 0; i < lines.length; i++) {
      var line = lines[i];
      if (line.length === 0) { continue; }
      var cols = line.split(",");
      lastStage = mundus.import.stage({
        seq: rowSeq,
        identityKey: cols[0] + "|" + cols[1],
        payload: { activity: cols[0], startedAt: cols[1], durationSec: Number(cols[2]) },
      });
      rowSeq += 1;
    }
    if (s.done) {
      carry = "";
      return { ok: true, counts: { rows: rowSeq }, lastStage: lastStage };
    }
    return { ok: true, seq: s.seq };
  }
  if (input.group) {
    var g = input.group;
    groupRows = groupRows.concat(g.rows);
    if (!g.done) { return { ok: true }; }
    var item = { identityKey: g.identityKey, rows: groupRows.length };
    groupRows = [];
    return { ok: true, decision: "skip", item: item };
  }
  return { ok: false };
}
"#;

/// The same entry, but staging the window's rows as ONE array call.
const ARRAY_STAGE_ENTRY: &str = r#"var carry = "";
var rowSeq = 0;
var lastStage = null;
function main(input) {
  if (input.stream) {
    var s = input.stream;
    carry += s.text;
    var lines = carry.split("\n");
    carry = lines.pop();
    var batch = [];
    for (var i = 0; i < lines.length; i++) {
      var line = lines[i];
      if (line.length === 0) { continue; }
      var cols = line.split(",");
      batch.push({
        seq: rowSeq,
        identityKey: cols[0] + "|" + cols[1],
        payload: { activity: cols[0], startedAt: cols[1], durationSec: Number(cols[2]) },
      });
      rowSeq += 1;
    }
    if (batch.length > 0) { lastStage = mundus.import.stage(batch); }
    if (s.done) {
      carry = "";
      return { ok: true, counts: { rows: rowSeq }, lastStage: lastStage };
    }
    return { ok: true, seq: s.seq };
  }
  if (input.group) {
    return { ok: true, decision: "skip", item: { identityKey: input.group.identityKey } };
  }
  return { ok: false };
}
"#;

/// An entry staging a record with a missing `identityKey` — the host must
/// refuse it at the seam and the failed session is cleaned up fail-closed.
const BAD_STAGE_ENTRY: &str = r#"function main(input) {
  if (input.stream) {
    mundus.import.stage({ seq: 0, payload: {} });
    return { ok: true };
  }
  return { ok: false };
}
"#;

/// A one-shot entry that falls back to the legacy direct upsert when
/// `mundus.import?.stage` is absent (one-shot runs never expose it).
const FALLBACK_ENTRY: &str = r#"function main(input) {
  if (mundus.import && mundus.import.stage) {
    return { path: "stage" };
  }
  mundus.objects.upsert({
    id: "w-legacy",
    typeId: "core.workout",
    props: {
      activity: "run",
      startedAt: "2026-03-01T10:00:00.000Z",
      durationSec: 1500,
      source: "fallback-test",
      sourceId: "w-legacy",
    },
  });
  return { path: "legacy" };
}
"#;

fn stage_file(data_dir: &Path, import_id: &str) -> PathBuf {
    data_dir
        .join("import-spool")
        .join(format!("{import_id}.stage.jsonl"))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn stage_appends_jsonl_records_and_answers_the_staged_count() {
    let temp = tempfile::tempdir().expect("tempdir");
    let data_dir = data_dir(&temp);
    let host = open_host(&data_dir).await;
    let source = temp.path().join("pkg");
    write_package(&source, "stager", STAGE_ENTRY, &["objects.upsert"]);
    install(&data_dir, &source);
    let manager = manager(&data_dir, &host, Duration::from_secs(3600));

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

    // The stage spool holds one JSONL line per staged record, in file order.
    let stage = stage_file(&data_dir, &import_id);
    let spooled = std::fs::read_to_string(&stage).expect("stage spool");
    let lines: Vec<&str> = spooled.lines().collect();
    assert_eq!(lines.len(), 2, "one JSONL line per staged row: {spooled}");
    let first: Value = serde_json::from_str(lines[0]).expect("line json");
    assert_eq!(first["seq"], json!(0));
    assert_eq!(first["identityKey"], json!("run|2026-03-01T10:00:00.000Z"));
    assert_eq!(first["payload"]["durationSec"], json!(100));

    // Finish: every group skips, so nothing publishes (no batch call, the
    // sync version does not move) and the answer composes the done result
    // with the host-aggregated decision counts and the spool items.
    let finished = manager.finish(import_id.clone()).await.expect("finish");
    assert_eq!(finished["ok"], json!(true), "{finished}");
    assert_eq!(finished["counts"]["rows"], json!(2), "{finished}");
    assert_eq!(finished["counts"]["skipped"], json!(2), "{finished}");
    assert_eq!(finished["lastStage"]["staged"], json!(1), "{finished}");
    assert_eq!(finished["applied"], json!(0), "{finished}");
    assert_eq!(finished["totalItems"], json!(2), "{finished}");
    assert!(!stage.exists(), "the stage spool is cleaned on finish");
    assert!(!spool_path(&data_dir, &import_id).exists());

    close_host(host).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn stage_accepts_an_array_of_records_in_one_call() {
    let temp = tempfile::tempdir().expect("tempdir");
    let data_dir = data_dir(&temp);
    let host = open_host(&data_dir).await;
    let source = temp.path().join("pkg");
    write_package(&source, "stager", ARRAY_STAGE_ENTRY, &["objects.upsert"]);
    install(&data_dir, &source);
    let manager = manager(&data_dir, &host, Duration::from_secs(3600));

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
    let spooled = std::fs::read_to_string(stage_file(&data_dir, &import_id)).expect("stage spool");
    assert_eq!(spooled.lines().count(), 2, "one line per array element");

    let finished = manager.finish(import_id.clone()).await.expect("finish");
    assert_eq!(
        finished["lastStage"]["staged"],
        json!(2),
        "one call staged both records: {finished}"
    );

    close_host(host).await;
}

#[test]
fn stage_record_validation_refuses_bad_shapes() {
    // Not a record object or an array of them.
    let error = records_from_params(&json!("x")).expect_err("a string is refused");
    assert!(error.contains("record object or an array"), "{error}");
    // An empty array stages nothing.
    let error = records_from_params(&json!([])).expect_err("an empty array is refused");
    assert!(error.contains("no records"), "{error}");
    // A missing identityKey.
    let error = records_from_params(&json!({"seq": 0, "payload": {}})).expect_err("no identityKey");
    assert!(error.contains("identityKey"), "{error}");
    // A non-integer seq.
    let error = records_from_params(&json!({"seq": "0", "identityKey": "a", "payload": {}}))
        .expect_err("a string seq is refused");
    assert!(error.contains("seq"), "{error}");
    // An unknown field (integration typos fail fast at the seam).
    let error = records_from_params(&json!({
        "seq": 0, "identityKey": "a", "payload": {}, "row": {}
    }))
    .expect_err("an unknown field is refused");
    assert!(error.contains("unknown field"), "{error}");
    // A missing payload.
    let error =
        records_from_params(&json!({"seq": 0, "identityKey": "a"})).expect_err("no payload");
    assert!(error.contains("payload"), "{error}");
    // The valid shapes pass: one record, or an array of them.
    assert_eq!(
        records_from_params(&json!({"seq": 0, "identityKey": "a", "payload": {"x": 1}}))
            .expect("single record")
            .len(),
        1
    );
    assert_eq!(
        records_from_params(&json!([
            {"seq": 0, "identityKey": "a", "payload": {}},
            {"seq": 1, "identityKey": "b", "payload": null}
        ]))
        .expect("array of records")
        .len(),
        2
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_bad_staged_record_fails_the_window_fail_closed() {
    let temp = tempfile::tempdir().expect("tempdir");
    let data_dir = data_dir(&temp);
    let host = open_host(&data_dir).await;
    let source = temp.path().join("pkg");
    write_package(&source, "badstager", BAD_STAGE_ENTRY, &["objects.upsert"]);
    install(&data_dir, &source);
    let manager = manager(&data_dir, &host, Duration::from_secs(3600));

    let begun = manager
        .begin(
            "badstager".to_string(),
            "1.0.0".to_string(),
            "w.csv".to_string(),
            1024,
        )
        .await
        .expect("begin");
    let import_id = begun["importId"].as_str().expect("import id").to_string();
    let error = manager
        .chunk(
            import_id.clone(),
            0,
            "run,2026-03-01T10:00:00.000Z,100\n".to_string(),
        )
        .await
        .expect_err("the bad record is refused at the seam");
    assert!(error.contains("identityKey"), "{error}");
    // Fail-closed, exactly like any failed window feed: VM dropped, spools
    // deleted, record removed.
    assert!(!stage_file(&data_dir, &import_id).exists());
    assert!(!spool_path(&data_dir, &import_id).exists());
    let gone = manager.status(&import_id).expect_err("session removed");
    assert!(gone.contains("not found"), "{gone}");

    close_host(host).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn stage_requires_the_objects_upsert_permission() {
    let temp = tempfile::tempdir().expect("tempdir");
    let data_dir = data_dir(&temp);
    let host = open_host(&data_dir).await;
    let source = temp.path().join("pkg");
    // The manifest declares only a read permission: staging is gated by the
    // SAME manifest permission as objects.upsert and must be refused pre-host.
    write_package(&source, "stager", STAGE_ENTRY, &["objects.list"]);
    install(&data_dir, &source);
    let manager = manager(&data_dir, &host, Duration::from_secs(3600));

    let begun = manager
        .begin(
            "stager".to_string(),
            "1.0.0".to_string(),
            "w.csv".to_string(),
            1024,
        )
        .await
        .expect("begin arms the gate");
    let import_id = begun["importId"].as_str().expect("import id").to_string();
    let error = manager
        .chunk(
            import_id.clone(),
            0,
            "run,2026-03-01T10:00:00.000Z,100\n".to_string(),
        )
        .await
        .expect_err("staging without the upsert permission is refused");
    assert!(error.contains("has not declared permission"), "{error}");
    assert!(error.contains("objects.upsert"), "{error}");
    assert!(!stage_file(&data_dir, &import_id).exists());
    let gone = manager.status(&import_id).expect_err("session removed");
    assert!(gone.contains("not found"), "{gone}");

    close_host(host).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn one_shot_run_falls_back_to_the_legacy_direct_upsert() {
    let temp = tempfile::tempdir().expect("tempdir");
    let data_dir = data_dir(&temp);
    let host = open_host(&data_dir).await;
    let source = temp.path().join("pkg");
    write_package(&source, "fallback", FALLBACK_ENTRY, &["objects.upsert"]);
    execute(
        ConnectorsOp::Install,
        &host,
        &data_dir,
        &json!({ "path": source.to_string_lossy() }),
    )
    .await
    .expect("install fallback package");

    // A one-shot run has no import session: `mundus.import` is undefined and
    // the entry takes the legacy direct-upsert path.
    let ran = execute(
        ConnectorsOp::Run,
        &host,
        &data_dir,
        &json!({ "id": "fallback" }),
    )
    .await
    .expect("run");
    assert_eq!(ran["result"]["path"], json!("legacy"), "{ran}");
    let read_back = host
        .call("objects.get", json!({ "id": "w-legacy" }))
        .await
        .expect("read back the legacy write");
    assert_eq!(
        read_back["propsJson"]["activity"],
        json!("run"),
        "{read_back}"
    );

    close_host(host).await;
}

#[test]
fn grouping_merges_interleaved_identities_in_file_order() {
    // The A,B,A case at the grouping seam: interleaved blocks of one
    // identity merge into a SINGLE group, keeping file order within it;
    // groups order by first appearance. No contiguity is asserted.
    let record = |key: &str, marker: i64| StagedRecord {
        identity_key: key.to_string(),
        payload: json!({ "marker": marker }),
    };
    let groups = group_records(vec![
        record("A", 1),
        record("B", 2),
        record("A", 3),
        record("A", 4),
        record("B", 5),
    ]);
    assert_eq!(groups.len(), 2, "two identities, two groups");
    assert_eq!(groups[0].0, "A", "groups order by first appearance");
    assert_eq!(groups[1].0, "B");
    let markers = |payloads: &[Value]| -> Vec<i64> {
        payloads
            .iter()
            .map(|payload| payload["marker"].as_i64().expect("marker"))
            .collect()
    };
    assert_eq!(
        markers(&groups[0].1),
        vec![1, 3, 4],
        "A keeps BOTH blocks in file order"
    );
    assert_eq!(markers(&groups[1].1), vec![2, 5]);
}
