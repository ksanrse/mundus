//! Run input contract tests (orchestrator-fixed reconciliation):
//! - local run: `main(input)` receives the UI-supplied `{fileName, text, id?}`
//!   verbatim — the node relays raw file content, entries parse in-entry;
//! - no input (remote activation relay contract): `main` receives
//!   `undefined` and the entry answers a ready/status response instead of
//!   importing — remote activation is a health/permission check.

use serde_json::json;

use crate::connector_writes::support::{close_host, data_dir, open_host, write_package};
use crate::connectors::{execute, ConnectorsOp};

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn local_run_relays_file_input_verbatim() {
    let temp = tempfile::tempdir().expect("tempdir");
    let data_dir = data_dir(&temp);
    let host = open_host(&data_dir).await;
    let source = temp.path().join("pkg");
    write_package(
        &source,
        "echo",
        r#"function main(input) {
  return { fileName: input.fileName, textLength: input.text.length, id: input.id ?? null };
}
"#,
        &[],
    );
    execute(
        ConnectorsOp::Install,
        &host,
        &data_dir,
        &json!({ "path": source.to_string_lossy() }),
    )
    .await
    .expect("install echo package");

    let csv = "activity,startedAt,durationSec\nrun,2026-03-01T10:00:00Z,1500\n";
    let ran = execute(
        ConnectorsOp::Run,
        &host,
        &data_dir,
        &json!({
            "id": "echo",
            "input": { "fileName": "workouts.csv", "text": csv, "id": "seed-1" }
        }),
    )
    .await
    .expect("run with file input");
    assert_eq!(ran["result"]["fileName"], json!("workouts.csv"));
    assert_eq!(ran["result"]["textLength"], json!(csv.len()));
    assert_eq!(ran["result"]["id"], json!("seed-1"));

    close_host(host).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn run_without_input_passes_undefined_to_main() {
    let temp = tempfile::tempdir().expect("tempdir");
    let data_dir = data_dir(&temp);
    let host = open_host(&data_dir).await;
    let source = temp.path().join("pkg");
    write_package(
        &source,
        "status",
        r#"function main(input) {
  if (input === undefined) {
    return { status: "ready", connector: "status" };
  }
  return { status: "imported" };
}
"#,
        &[],
    );
    execute(
        ConnectorsOp::Install,
        &host,
        &data_dir,
        &json!({ "path": source.to_string_lossy() }),
    )
    .await
    .expect("install status package");

    // No input in the body — the remote-activation relay contract: main
    // receives undefined and answers a ready/status response.
    let ran = execute(
        ConnectorsOp::Run,
        &host,
        &data_dir,
        &json!({ "id": "status" }),
    )
    .await
    .expect("run without input");
    assert_eq!(
        ran["result"],
        json!({ "status": "ready", "connector": "status" })
    );

    close_host(host).await;
}
