//! End-to-end remote connector run DATA INPUT (route contract v2): two
//! fully paired node hosts over iroh loopback, the origin asking the TARGET
//! to run an already-installed connector by id+version with an optional
//! data input `{fileName, text}` relayed verbatim to the entry's
//! `main(input)` — a REAL run on the selected node when input is present,
//! an activation/availability check when it is absent. No code bytes or
//! filesystem paths cross P2P; data text only, 1 MiB UTF-8 limit.
//!
//! The shared paired-node harness lives in `remote_shared/`.

mod remote_shared;

use remote_shared::{pair, write_fixture_package, TestNode};
use serde_json::{json, Value};

/// An importer entry: parses the relayed CSV text in-entry and writes one
/// `core.workout` object per row through the permission-checked SDK write
/// op — a real import landing in the TARGET's kernel.
const IMPORTER_SOURCE: &str = r#"function main(input) {
  const lines = input.text.trim().split("\n");
  let imported = 0;
  for (let i = 1; i < lines.length; i++) {
    const cols = lines[i].split(",");
    const id = "w-remote-" + i;
    mundus.objects.upsert({
      id: id,
      typeId: "core.workout",
      props: {
        activity: cols[0],
        startedAt: cols[1],
        durationSec: Number(cols[2]),
        source: "remote-import",
        sourceId: id,
      },
    });
    imported = imported + 1;
  }
  return { imported: imported, fileName: input.fileName };
}
"#;

/// A writer that exercises `objects.upsert` WITHOUT declaring the
/// permission — the target must refuse it pre-host, exactly like a local
/// run.
const NOSY_WRITER_SOURCE: &str = r#"function main(input) {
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
  return { imported: 1 };
}
"#;

/// A status entry: answers ready/status for `undefined` input (the
/// activation/availability check) and marks any real input as imported.
const STATUS_SOURCE: &str = r#"function main(input) {
  if (input === undefined) {
    return { status: "ready", connector: "status" };
  }
  return { status: "imported", fileName: input.fileName };
}
"#;

/// A measuring entry: reports the relayed text length without echoing the
/// payload back (keeps the response small at the 1 MiB boundary).
const MEASURE_SOURCE: &str = r#"function main(input) {
  return { textLength: input.text.length, fileName: input.fileName };
}
"#;

const CSV: &str = "activity,startedAt,durationSec\n\
                   run,2026-03-01T10:00:00.000Z,1500\n\
                   swim,2026-03-02T08:00:00.000Z,900\n";

/// Assert that no object landed for `id` on this node: the read-back either
/// refuses or returns a value that carries no object fields.
fn assert_no_object(result: Result<Value, String>, id: &str) {
    if let Ok(value) = result {
        assert!(
            value.get("propsJson").is_none() && value.get("id").is_none(),
            "object {id} must not exist on this node: {value}"
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn remote_run_with_input_imports_on_the_target_and_relays_verbatim() {
    let node_a = TestNode::open("device-a").await;
    let node_b = TestNode::open("device-b").await;
    // The importer is installed on the TARGET only, beforehand — the local
    // install is the approval act; the input data crosses P2P, the code
    // never does.
    let package = write_fixture_package(
        &node_b,
        "importer",
        "0.1.0",
        IMPORTER_SOURCE,
        &["objects.upsert"],
    );
    node_b
        .runtime
        .install(&package)
        .expect("install importer on B");
    pair(&node_a, &node_b).await;

    let ran = node_a
        .node_op(
            &node_b,
            "connectors.run",
            json!({
                "connector_id": "importer",
                "connector_version": "0.1.0",
                "input": { "fileName": "workouts.csv", "text": CSV }
            }),
        )
        .await;
    assert_eq!(ran["ok"], json!(true), "{ran}");
    // The input reached the target entry verbatim — the entry parsed the
    // exact text and file name the origin sent.
    assert_eq!(ran["payload"]["imported"], json!(2), "{ran}");
    assert_eq!(ran["payload"]["fileName"], json!("workouts.csv"), "{ran}");

    // The import REALLY happened on the target: both rows are read back
    // from the TARGET's own kernel immediately after the run.
    let first = node_b
        .call("objects.get", json!({ "id": "w-remote-1" }))
        .await
        .expect("read back row 1 on the target");
    assert_eq!(first["propsJson"]["activity"], json!("run"), "{first}");
    assert_eq!(
        first["propsJson"]["source"],
        json!("remote-import"),
        "{first}"
    );
    let second = node_b
        .call("objects.get", json!({ "id": "w-remote-2" }))
        .await
        .expect("read back row 2 on the target");
    assert_eq!(second["propsJson"]["activity"], json!("swim"), "{second}");
    assert_eq!(second["propsJson"]["durationSec"], json!(900), "{second}");

    // Execution happened on the selected node, not locally: the origin never
    // had the package installed, so it could not have run the entry (a
    // run-by-id resolves only on the addressed target). The written objects
    // then reach the origin through the normal data-plane sync between
    // paired nodes — positive control below: replication of the target's
    // write, not remote execution on the origin.
    assert_eq!(node_a.runtime.list()["connectors"], json!([]));
    remote_shared::wait_until("the target's write replicates to the origin", || async {
        node_a
            .call("objects.get", json!({ "id": "w-remote-1" }))
            .await
            .is_ok_and(|value| value["propsJson"]["activity"] == json!("run"))
    })
    .await;

    node_a.shutdown().await;
    node_b.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn remote_run_input_limit_one_mib_crosses_over_limit_is_refused() {
    let node_a = TestNode::open("device-a").await;
    let node_b = TestNode::open("device-b").await;
    let package = write_fixture_package(&node_b, "measure", "0.1.0", MEASURE_SOURCE, &[]);
    node_b
        .runtime
        .install(&package)
        .expect("install measure on B");
    pair(&node_a, &node_b).await;

    let run_with = |text: String| {
        json!({
            "connector_id": "measure",
            "connector_version": "0.1.0",
            "input": { "fileName": "big.csv", "text": text }
        })
    };
    let limit = domain::sync_contracts::wire::CONNECTOR_RUN_INPUT_TEXT_LIMIT_BYTES;

    // Exactly at the 1 MiB limit the input crosses the management channel
    // and the target entry measures it.
    let at_limit = node_a
        .node_op(&node_b, "connectors.run", run_with("x".repeat(limit)))
        .await;
    assert_eq!(at_limit["ok"], json!(true), "{at_limit}");
    assert_eq!(
        at_limit["payload"]["textLength"],
        json!(limit),
        "{at_limit}"
    );

    // One byte over: refused FAIL-FAST at the origin with bad_request (no
    // frame is sent) and a clear error naming the limit.
    let over_limit = node_a
        .node_op(&node_b, "connectors.run", run_with("x".repeat(limit + 1)))
        .await;
    assert_eq!(over_limit["ok"], json!(false), "{over_limit}");
    assert_eq!(over_limit["error"], json!("bad_request"), "{over_limit}");
    assert!(
        over_limit["message"]
            .as_str()
            .is_some_and(|message| message.contains("1 MiB limit")),
        "the refusal names the limit: {over_limit}"
    );

    // A malformed input shape is refused the same way, before any relay.
    let malformed = node_a
        .node_op(
            &node_b,
            "connectors.run",
            json!({
                "connector_id": "measure",
                "connector_version": "0.1.0",
                "input": { "fileName": "big.csv", "text": 42 }
            }),
        )
        .await;
    assert_eq!(malformed["ok"], json!(false), "{malformed}");
    assert_eq!(malformed["error"], json!("bad_request"), "{malformed}");

    node_a.shutdown().await;
    node_b.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn remote_run_input_permissions_are_checked_on_the_target_pre_host() {
    let node_a = TestNode::open("device-a").await;
    let node_b = TestNode::open("device-b").await;
    // The writer is installed on the target WITHOUT the objects.upsert
    // permission — with input present the target must refuse the SDK call
    // pre-host, exactly like a local run.
    let package = write_fixture_package(&node_b, "nosy-writer", "0.1.0", NOSY_WRITER_SOURCE, &[]);
    node_b
        .runtime
        .install(&package)
        .expect("install nosy-writer on B");
    pair(&node_a, &node_b).await;

    let refused = node_a
        .node_op(
            &node_b,
            "connectors.run",
            json!({
                "connector_id": "nosy-writer",
                "connector_version": "0.1.0",
                "input": { "fileName": "workouts.csv", "text": CSV }
            }),
        )
        .await;
    assert_eq!(refused["ok"], json!(false), "{refused}");
    assert_eq!(refused["error"], json!("target_error"), "{refused}");
    assert!(
        refused["message"]
            .as_str()
            .is_some_and(|message| message.contains("has not declared permission")),
        "the target's permission refusal must reach the origin: {refused}"
    );
    // Nothing was written on the target.
    assert_no_object(
        node_b.call("objects.get", json!({ "id": "w-nosy" })).await,
        "w-nosy",
    );

    node_a.shutdown().await;
    node_b.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn remote_run_without_input_still_answers_ready_status() {
    let node_a = TestNode::open("device-a").await;
    let node_b = TestNode::open("device-b").await;
    let package = write_fixture_package(&node_b, "status", "0.1.0", STATUS_SOURCE, &[]);
    node_b
        .runtime
        .install(&package)
        .expect("install status on B");
    pair(&node_a, &node_b).await;

    // WITHOUT input — the activation/availability check: main receives
    // undefined and answers ready/status. This must never be presented as
    // a completed import.
    let ready = node_a
        .node_op(
            &node_b,
            "connectors.run",
            json!({ "connector_id": "status", "connector_version": "0.1.0" }),
        )
        .await;
    assert_eq!(ready["ok"], json!(true), "{ready}");
    assert_eq!(
        ready["payload"],
        json!({ "status": "ready", "connector": "status" }),
        "{ready}"
    );

    // WITH input the same entry sees the data — the input genuinely reaches
    // main(input) on the target.
    let imported = node_a
        .node_op(
            &node_b,
            "connectors.run",
            json!({
                "connector_id": "status",
                "connector_version": "0.1.0",
                "input": { "fileName": "workouts.csv", "text": CSV }
            }),
        )
        .await;
    assert_eq!(imported["ok"], json!(true), "{imported}");
    assert_eq!(
        imported["payload"]["status"],
        json!("imported"),
        "{imported}"
    );
    assert_eq!(
        imported["payload"]["fileName"],
        json!("workouts.csv"),
        "{imported}"
    );

    node_a.shutdown().await;
    node_b.shutdown().await;
}
