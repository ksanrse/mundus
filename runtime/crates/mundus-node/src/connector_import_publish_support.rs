//! Shared helpers for the phase-2 publish tests (test-only): the mock
//! [`BatchPublisher`], the manager wiring, the fixture entries and the
//! spool-path helpers. A child module of `connector_import_tests.rs`.

use std::future::Future;
use std::pin::Pin;

use super::*;
use crate::connector_import::BatchPublisher;

/// The mock batch publisher: records every call's wire elements and answers
/// per the kernel contract `{ok:true, applied:N}` (or a configured error).
#[derive(Default)]
pub(crate) struct MockPublisher {
    pub(crate) calls: Mutex<Vec<Vec<Value>>>,
    pub(crate) failure: Mutex<Option<String>>,
}

impl MockPublisher {
    pub(crate) fn calls(&self) -> Vec<Vec<Value>> {
        self.calls.lock().expect("calls lock").clone()
    }
}

impl BatchPublisher for MockPublisher {
    fn publish_batch<'a>(
        &'a self,
        _host: &'a Arc<MundusCoreHost>,
        objects: Vec<Value>,
    ) -> Pin<Box<dyn Future<Output = Result<Value, String>> + Send + 'a>> {
        Box::pin(async move {
            let applied = objects.len() as u64;
            self.calls.lock().expect("calls lock").push(objects);
            match self.failure.lock().expect("failure lock").clone() {
                Some(message) => Err(message),
                None => Ok(json!({ "ok": true, "applied": applied })),
            }
        })
    }
}

pub(crate) fn manager_with_publisher(
    data_dir: &Path,
    host: &Arc<MundusCoreHost>,
    ttl: Duration,
    publisher: Arc<MockPublisher>,
) -> ImportSessionManager {
    ImportSessionManager::with_ttl_and_batch_publisher(
        data_dir,
        ConnectorInstaller::new(data_dir),
        host,
        ttl,
        publisher,
    )
}

/// The workhorse staging entry. Phase 1 parses CSV rows incrementally and
/// stages one record per row (identityKey = activity+startedAt; payload =
/// the parsed row plus an optional blob column and a "bad" flag). Phase 2
/// accumulates a group's rows across windows and, on the group's done
/// window, sums durationSec into ONE upsert; the identity prefix decides
/// skip/conflict/failed (no upsert), and a "bad" row drops durationSec to
/// make the upsert invalid.
pub(crate) const PUBLISH_ENTRY: &str = r#"var carry = "";
var rowSeq = 0;
var groupRows = [];
var groupWindows = 0;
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
      mundus.import.stage({
        seq: rowSeq,
        identityKey: cols[0] + "|" + cols[1],
        payload: {
          activity: cols[0],
          startedAt: cols[1],
          durationSec: Number(cols[2]),
          blob: cols[3] || "",
          bad: cols[4] === "bad",
        },
      });
      rowSeq += 1;
    }
    if (s.done) {
      carry = "";
      return { ok: true, counts: { rows: rowSeq } };
    }
    return { ok: true, seq: s.seq };
  }
  if (input.group) {
    var g = input.group;
    groupRows = groupRows.concat(g.rows);
    groupWindows += 1;
    if (!g.done) { return { ok: true }; }
    var first = groupRows[0];
    var total = 0;
    var bad = false;
    for (var i = 0; i < groupRows.length; i++) {
      total += groupRows[i].durationSec;
      if (groupRows[i].bad) { bad = true; }
    }
    var id = "w-" + g.identityKey.replace(/[^a-z0-9]/gi, "-");
    var item = {
      id: id,
      identityKey: g.identityKey,
      rows: groupRows.length,
      windows: groupWindows,
      groupIndex: g.groupIndex,
      groupCount: g.groupCount,
    };
    var prefix = g.identityKey.split("|")[0];
    groupRows = [];
    groupWindows = 0;
    if (prefix === "skip") { return { ok: true, decision: "skip", item: item }; }
    if (prefix === "conflict") { return { ok: true, decision: "conflict", item: item }; }
    if (prefix === "fail") { return { ok: true, decision: "failed", item: item }; }
    var props = {
      activity: first.activity,
      startedAt: first.startedAt,
      durationSec: total,
      source: "publish-test",
      sourceId: id,
    };
    if (bad) { delete props.durationSec; }
    return {
      ok: true,
      decision: "create",
      upsert: { id: id, typeId: "core.workout", title: first.activity, props: props },
      item: item,
    };
  }
  return { ok: false };
}
"#;

/// The convergence entry: phase 2 reads `objects.list` by the workout id
/// against the REAL kernel and decides update when the object exists.
pub(crate) const CONVERGE_ENTRY: &str = r#"var carry = "";
var rowSeq = 0;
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
      mundus.import.stage({
        seq: rowSeq,
        identityKey: cols[0] + "|" + cols[1],
        payload: { activity: cols[0], startedAt: cols[1], durationSec: Number(cols[2]) },
      });
      rowSeq += 1;
    }
    if (s.done) {
      carry = "";
      return { ok: true, counts: { rows: rowSeq } };
    }
    return { ok: true, seq: s.seq };
  }
  if (input.group) {
    var g = input.group;
    groupRows = groupRows.concat(g.rows);
    if (!g.done) { return { ok: true }; }
    var first = groupRows[0];
    var total = 0;
    for (var i = 0; i < groupRows.length; i++) { total += groupRows[i].durationSec; }
    var id = "w-" + g.identityKey.replace(/[^a-z0-9]/gi, "-");
    var existing = mundus.objects.list({ ids: [id] });
    var found = Array.isArray(existing) ? existing.length : 0;
    var item = { id: id, listed: found };
    groupRows = [];
    return {
      ok: true,
      decision: found > 0 ? "update" : "create",
      upsert: {
        id: id,
        typeId: "core.workout",
        title: first.activity,
        props: {
          activity: first.activity,
          startedAt: first.startedAt,
          durationSec: total,
          source: "converge-test",
          sourceId: id,
        },
      },
      item: item,
    };
  }
  return { ok: false };
}
"#;

/// An entry reporting failure at the done window — a phase-1 error that must
/// fail the finish closed.
pub(crate) const DONE_FAIL_ENTRY: &str = r#"function main(input) {
  if (input.stream && input.stream.done) {
    return { ok: false, error: "parse failed" };
  }
  return { ok: true };
}
"#;

pub(crate) fn stage_file(data_dir: &Path, import_id: &str) -> PathBuf {
    data_dir
        .join("import-spool")
        .join(format!("{import_id}.stage.jsonl"))
}

pub(crate) fn publish_file(data_dir: &Path, import_id: &str) -> PathBuf {
    data_dir
        .join("import-spool")
        .join(format!("{import_id}.publish.jsonl"))
}

/// Begin + one chunk + finish against an installed package, returning
/// (import_id, finish answer).
pub(crate) async fn run_import(
    manager: &ImportSessionManager,
    connector: &str,
    text: &str,
) -> (String, Value) {
    let begun = manager
        .begin(
            connector.to_string(),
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
    let finished = manager.finish(import_id.clone()).await.expect("finish");
    (import_id, finished)
}
