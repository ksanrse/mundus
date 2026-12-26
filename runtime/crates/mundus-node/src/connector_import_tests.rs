//! Unit tests for the streaming-import session manager (contract v3):
//! the begin/chunk/finish/cancel/status flow against a real host and a
//! real persisted VM, seq idempotency, gap refusal, spool accounting,
//! TTL sweep, the permission gate armed at begin, and the validation
//! refusals.

use super::*;
use crate::connector_writes::support::{
    assert_no_object, close_host, data_dir, open_host, write_package,
};
use domain::sync_contracts::wire::CONNECTOR_IMPORT_TOTAL_BYTES_CAP;

// Test files live apart (the file-size rule); each is a child module, so
// `use super::*` there sees every helper in this file.
#[path = "connector_import_finish_tests.rs"]
mod finish_tests;
#[path = "connector_import_publish_answer_tests.rs"]
mod publish_answer_tests;
#[path = "connector_import_publish_support.rs"]
mod publish_support;
#[path = "connector_import_publish_tests.rs"]
mod publish_tests;
#[path = "connector_import_stage_tests.rs"]
mod stage_tests;

/// A streaming entry: keeps the parse carry in VM globals across windows,
/// upserts one `core.workout` per completed row through the
/// permission-gated SDK write op, and answers the import result on the
/// done window. A row split across two windows must parse exactly once.
const STREAMING_ENTRY: &str = r#"var carry = "";
var rows = 0;
function main(input) {
  var s = input.stream;
  carry += s.text;
  var lines = carry.split("\n");
  carry = lines.pop();
  for (var i = 0; i < lines.length; i++) {
    var line = lines[i];
    if (line.length === 0) { continue; }
    var cols = line.split(",");
    rows += 1;
    mundus.objects.upsert({
      id: "w-" + rows,
      typeId: "core.workout",
      props: {
        activity: cols[0],
        startedAt: cols[1],
        durationSec: Number(cols[2]),
        source: "stream-import",
        sourceId: "w-" + rows,
      },
    });
  }
  if (s.done) {
    carry = "";
    return { ok: true, counts: { rows: rows }, items: [] };
  }
  return { ok: true, seq: s.seq };
}
"#;

/// An entry that exercises `objects.upsert` WITHOUT declaring the
/// permission — the gate armed at begin must refuse it pre-host.
const NOSY_ENTRY: &str = r#"function main(input) {
  mundus.objects.upsert({
    id: "w-nosy",
    typeId: "core.workout",
    props: {
      activity: "run",
      startedAt: "2026-03-01T10:00:00.000Z",
      durationSec: 1500,
      source: "nosy",
      sourceId: "w-nosy",
    },
  });
  return { ok: true };
}
"#;

fn manager(data_dir: &Path, host: &Arc<MundusCoreHost>, ttl: Duration) -> ImportSessionManager {
    ImportSessionManager::with_ttl(data_dir, ConnectorInstaller::new(data_dir), host, ttl)
}

fn install(data_dir: &Path, source: &Path) {
    ConnectorInstaller::new(data_dir)
        .install_or_existing(source)
        .expect("install fixture package");
}

fn spool_path(data_dir: &Path, import_id: &str) -> PathBuf {
    data_dir
        .join("import-spool")
        .join(format!("{import_id}.part"))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn begin_chunk_finish_flow_with_idempotent_resend_and_gap_refusal() {
    let temp = tempfile::tempdir().expect("tempdir");
    let data_dir = data_dir(&temp);
    let host = open_host(&data_dir).await;
    let source = temp.path().join("pkg");
    write_package(&source, "importer", STREAMING_ENTRY, &["objects.upsert"]);
    install(&data_dir, &source);
    let manager = manager(&data_dir, &host, Duration::from_secs(3600));

    // The declared totalBytes is the EXACT byte count of what will be
    // sent: finish refuses anything short of the declaration.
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
        .expect("begin opens a session");
    let import_id = begun["importId"].as_str().expect("import id").to_string();
    assert_eq!(begun["windowBytes"], json!(262144), "{begun}");
    let spool = spool_path(&data_dir, &import_id);
    assert!(spool.exists(), "the temp spool exists while receiving");

    // Window 0 ends mid-row ("sw") — the entry must carry it.
    let first = manager
        .chunk(import_id.clone(), 0, window0.to_string())
        .await
        .expect("chunk 0 applies");
    assert_eq!(first["ack"], json!(0), "{first}");
    let received_after_first = first["receivedBytes"].as_u64().expect("received bytes");

    // Idempotent re-send of an applied seq: a no-op ack, no double write.
    let resent = manager
        .chunk(import_id.clone(), 0, window0.to_string())
        .await
        .expect("re-send is a no-op ack");
    assert_eq!(resent["ack"], json!(0), "{resent}");
    assert_eq!(
        resent["receivedBytes"].as_u64().expect("received bytes"),
        received_after_first,
        "a re-send must not advance receivedBytes"
    );

    // A seq ahead of nextSeq is refused so the manager resends from it.
    let gap = manager
        .chunk(import_id.clone(), 5, "x".to_string())
        .await
        .expect_err("a gap is refused");
    assert!(gap.contains("expected seq 1"), "{gap}");

    // Resume from nextSeq: the carried "sw" completes the split row.
    let second = manager
        .chunk(import_id.clone(), 1, window1.to_string())
        .await
        .expect("chunk 1 applies");
    assert_eq!(second["ack"], json!(1), "{second}");

    // Status mid-transfer: the resume coordinates.
    let status = manager.status(&import_id).expect("status answers");
    assert_eq!(status["state"], json!("receiving"), "{status}");
    assert_eq!(status["nextSeq"], json!(2), "{status}");

    // The spool holds exactly the applied bytes — the re-send did not
    // double-write (memory stays bounded; the bytes live on disk).
    let spool_bytes = std::fs::metadata(&spool).expect("spool metadata").len();
    assert_eq!(
        spool_bytes,
        second["receivedBytes"].as_u64().expect("received bytes"),
        "spool bytes must equal receivedBytes"
    );

    // Finish: the done window returns the entry's own result.
    let finished = manager.finish(import_id.clone()).await.expect("finish");
    assert_eq!(finished["ok"], json!(true), "{finished}");
    assert_eq!(finished["counts"]["rows"], json!(2), "{finished}");
    assert!(!spool.exists(), "the spool is cleaned on finish");
    let status = manager.status(&import_id).expect("status after finish");
    assert_eq!(status["state"], json!("finished"), "{status}");

    // Both rows landed on THIS node — the split row parsed exactly once.
    let first_row = host
        .call("objects.get", json!({ "id": "w-1" }))
        .await
        .expect("read back row 1");
    assert_eq!(
        first_row["propsJson"]["activity"],
        json!("run"),
        "{first_row}"
    );
    let second_row = host
        .call("objects.get", json!({ "id": "w-2" }))
        .await
        .expect("read back row 2");
    assert_eq!(
        second_row["propsJson"]["activity"],
        json!("swim"),
        "{second_row}"
    );

    // A finished session refuses further chunks.
    let after = manager
        .chunk(import_id.clone(), 2, "x".to_string())
        .await
        .expect_err("a finished session refuses chunks");
    assert!(after.contains("already finished"), "{after}");

    close_host(host).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cancel_cleans_the_spool_and_refuses_further_windows() {
    let temp = tempfile::tempdir().expect("tempdir");
    let data_dir = data_dir(&temp);
    let host = open_host(&data_dir).await;
    let source = temp.path().join("pkg");
    write_package(&source, "importer", STREAMING_ENTRY, &["objects.upsert"]);
    install(&data_dir, &source);
    let manager = manager(&data_dir, &host, Duration::from_secs(3600));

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
        .chunk(
            import_id.clone(),
            0,
            "run,2026-03-01T10:00:00.000Z,1500\n".to_string(),
        )
        .await
        .expect("chunk applies");
    let spool = spool_path(&data_dir, &import_id);
    assert!(spool.exists());

    let cancelled = manager.cancel(import_id.clone()).await.expect("cancel");
    assert_eq!(cancelled["cancelled"], json!(true), "{cancelled}");
    assert!(!spool.exists(), "the spool is cleaned on cancel");
    let status = manager.status(&import_id).expect("status after cancel");
    assert_eq!(status["state"], json!("cancelled"), "{status}");

    let after = manager
        .chunk(import_id.clone(), 1, "x".to_string())
        .await
        .expect_err("a cancelled session refuses chunks");
    assert!(after.contains("already cancelled"), "{after}");
    // The one applied row is not rolled back (writes already happened),
    // but nothing further is written.
    assert_no_object(
        host.call("objects.get", json!({ "id": "w-2" })).await,
        "w-2",
    );

    close_host(host).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn validation_and_unknown_session_refusals() {
    let temp = tempfile::tempdir().expect("tempdir");
    let data_dir = data_dir(&temp);
    let host = open_host(&data_dir).await;
    let source = temp.path().join("pkg");
    write_package(&source, "importer", STREAMING_ENTRY, &["objects.upsert"]);
    install(&data_dir, &source);
    let manager = manager(&data_dir, &host, Duration::from_secs(3600));

    // Unknown session ids are refused with a clear error on every op.
    for result in [
        manager.status("imp-unknown"),
        manager
            .chunk("imp-unknown".to_string(), 0, "x".to_string())
            .await
            .map(|_| Value::Null),
        manager
            .finish("imp-unknown".to_string())
            .await
            .map(|_| Value::Null),
        manager
            .cancel("imp-unknown".to_string())
            .await
            .map(|_| Value::Null),
    ] {
        let error = result.expect_err("an unknown session is refused");
        assert!(error.contains("not found"), "{error}");
    }

    // Host-side re-validation (defense in depth behind the wire matrix).
    let over_window = manager
        .chunk(
            "imp-1".to_string(),
            0,
            "x".repeat(CONNECTOR_IMPORT_WINDOW_BYTES + 1),
        )
        .await
        .expect_err("over-window text refused at the seam");
    assert!(over_window.contains("256 KiB window"), "{over_window}");
    let bad_id = manager
        .chunk("../escape".to_string(), 0, "x".to_string())
        .await
        .expect_err("a path-like import id refused");
    assert!(bad_id.contains("importId"), "{bad_id}");

    // Begin refusals: unknown connector, version mismatch, over-cap total,
    // path-like file name.
    let unknown = manager
        .begin(
            "ghost".to_string(),
            "1.0.0".to_string(),
            "a.csv".to_string(),
            10,
        )
        .await
        .expect_err("an uninstalled connector is refused at begin");
    assert!(unknown.contains("not installed"), "{unknown}");
    let mismatch = manager
        .begin(
            "importer".to_string(),
            "9.9.9".to_string(),
            "a.csv".to_string(),
            10,
        )
        .await
        .expect_err("a version mismatch is refused at begin");
    assert!(mismatch.contains("version mismatch"), "{mismatch}");
    let over_cap = manager
        .begin(
            "importer".to_string(),
            "1.0.0".to_string(),
            "a.csv".to_string(),
            CONNECTOR_IMPORT_TOTAL_BYTES_CAP + 1,
        )
        .await
        .expect_err("an over-cap total is refused at begin");
    assert!(over_cap.contains("512 MiB spool cap"), "{over_cap}");
    let path_name = manager
        .begin(
            "importer".to_string(),
            "1.0.0".to_string(),
            "../etc/passwd".to_string(),
            10,
        )
        .await
        .expect_err("a path-like file name is refused at begin");
    assert!(path_name.contains("not a path"), "{path_name}");

    close_host(host).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ttl_sweep_cleans_idle_sessions() {
    let temp = tempfile::tempdir().expect("tempdir");
    let data_dir = data_dir(&temp);
    let host = open_host(&data_dir).await;
    let source = temp.path().join("pkg");
    write_package(&source, "importer", STREAMING_ENTRY, &["objects.upsert"]);
    install(&data_dir, &source);
    let manager = manager(&data_dir, &host, Duration::from_millis(50));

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
    let spool = spool_path(&data_dir, &import_id);
    assert!(spool.exists());

    // Idle past the TTL: the next op sweeps the session — VM thread
    // dropped, spool deleted, status refuses.
    tokio::time::sleep(Duration::from_millis(120)).await;
    let error = manager
        .status(&import_id)
        .expect_err("an idle session is swept");
    assert!(error.contains("not found"), "{error}");
    assert!(!spool.exists(), "the TTL sweep deletes the spool");

    close_host(host).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn permission_gate_armed_at_begin_refuses_undeclared_writes() {
    let temp = tempfile::tempdir().expect("tempdir");
    let data_dir = data_dir(&temp);
    let host = open_host(&data_dir).await;
    let source = temp.path().join("pkg");
    write_package(&source, "nosy", NOSY_ENTRY, &[]);
    install(&data_dir, &source);
    let manager = manager(&data_dir, &host, Duration::from_secs(3600));

    let begun = manager
        .begin(
            "nosy".to_string(),
            "1.0.0".to_string(),
            "a.csv".to_string(),
            1024,
        )
        .await
        .expect("begin arms the gate");
    let import_id = begun["importId"].as_str().expect("import id").to_string();

    // The first window that exercises the undeclared write is refused
    // pre-host, exactly like a one-shot run; the failed session is
    // cleaned up (VM dropped, spool deleted, record removed).
    let refused = manager
        .chunk(
            import_id.clone(),
            0,
            "run,2026-03-01T10:00:00.000Z,1500\n".to_string(),
        )
        .await
        .expect_err("the undeclared write is refused pre-host");
    assert!(refused.contains("has not declared permission"), "{refused}");
    assert_no_object(
        host.call("objects.get", json!({ "id": "w-nosy" })).await,
        "w-nosy",
    );
    let spool = spool_path(&data_dir, &import_id);
    assert!(!spool.exists(), "a failed session's spool is cleaned");
    let gone = manager
        .status(&import_id)
        .expect_err("a failed session is removed");
    assert!(gone.contains("not found"), "{gone}");

    close_host(host).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_receiving_sessions_are_bounded() {
    let temp = tempfile::tempdir().expect("tempdir");
    let data_dir = data_dir(&temp);
    let host = open_host(&data_dir).await;
    let source = temp.path().join("pkg");
    write_package(&source, "importer", STREAMING_ENTRY, &["objects.upsert"]);
    install(&data_dir, &source);
    let manager = manager(&data_dir, &host, Duration::from_secs(3600));

    let mut ids = Vec::new();
    for _ in 0..MAX_RECEIVING_SESSIONS {
        let begun = manager
            .begin(
                "importer".to_string(),
                "1.0.0".to_string(),
                "a.csv".to_string(),
                1024,
            )
            .await
            .expect("a session within the bound opens");
        ids.push(begun["importId"].as_str().expect("import id").to_string());
    }
    let overflow = manager
        .begin(
            "importer".to_string(),
            "1.0.0".to_string(),
            "a.csv".to_string(),
            1024,
        )
        .await
        .expect_err("the concurrent bound is enforced");
    assert!(overflow.contains("too many concurrent"), "{overflow}");

    // Finished sessions free the bound: fill one session to its declared
    // total (finish refuses a short transfer), finish it, then begin again.
    manager
        .chunk(ids[0].clone(), 0, "x".repeat(1024))
        .await
        .expect("a chunk up to the declared total applies");
    manager.finish(ids[0].clone()).await.expect("finish frees");
    manager
        .begin(
            "importer".to_string(),
            "1.0.0".to_string(),
            "a.csv".to_string(),
            1024,
        )
        .await
        .expect("a finished session frees the bound");

    for id in ids.iter().skip(1) {
        manager.cancel(id.clone()).await.expect("cancel cleans up");
    }
    drop(manager);
    close_host(host).await;
}
