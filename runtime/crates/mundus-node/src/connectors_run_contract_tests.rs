//! Run input contract tests (orchestrator-fixed route contract v2):
//! - local run: `main(input)` receives the UI-supplied `{fileName, text}`
//!   verbatim — the node relays raw file content, entries parse in-entry;
//! - remote run (the kernel `ConnectorRuntimeHost` seam the management
//!   executor delegates to on the target): WITH `input {fileName, text}` the
//!   entry receives it verbatim — a real run on the selected node; WITHOUT
//!   input `main` receives `undefined` and the entry answers a ready/status
//!   response — an activation/availability check, never an import. The 1 MiB
//!   text limit is re-checked at the seam, defense in depth behind the
//!   kernel's wire parameter matrix.

use serde_json::json;

use kernel::service::ConnectorRuntimeHost;

use crate::connector_writes::support::{close_host, data_dir, open_host, write_package};
use crate::connectors::{execute, ConnectorsOp, NodeConnectorsRuntime};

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
  return { fileName: input.fileName, textLength: input.text.length };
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
            "input": { "fileName": "workouts.csv", "text": csv }
        }),
    )
    .await
    .expect("run with file input");
    assert_eq!(ran["result"]["fileName"], json!("workouts.csv"));
    assert_eq!(ran["result"]["textLength"], json!(csv.len()));

    close_host(host).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn remote_run_relays_input_verbatim_and_passes_undefined_without_it() {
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
  return { status: "imported", fileName: input.fileName, textLength: input.text.length };
}
"#,
        &[],
    );
    let runtime = NodeConnectorsRuntime::new(&data_dir, &host);
    runtime.install(&source).expect("install status package");

    // WITH input — a real run on this (target) node: main receives the data
    // verbatim, exactly like a local run.
    let csv = "activity,startedAt,durationSec\nrun,2026-03-01T10:00:00Z,1500\n";
    let imported = runtime
        .run(
            "status".to_string(),
            "1.0.0".to_string(),
            Some(json!({ "fileName": "workouts.csv", "text": csv })),
        )
        .await
        .expect("remote run with input executes");
    assert_eq!(imported["status"], json!("imported"), "{imported}");
    assert_eq!(imported["fileName"], json!("workouts.csv"), "{imported}");
    assert_eq!(imported["textLength"], json!(csv.len()), "{imported}");

    // WITHOUT input — the activation/availability check: main receives
    // undefined and answers ready/status. This must never be presented as
    // a completed import.
    let ready = runtime
        .run("status".to_string(), "1.0.0".to_string(), None)
        .await
        .expect("remote run without input executes");
    assert_eq!(
        ready,
        json!({ "status": "ready", "connector": "status" }),
        "{ready}"
    );

    // The seam re-checks the 1 MiB text limit before any VM work — defense
    // in depth behind the kernel's wire parameter matrix.
    let over_limit = json!({
        "fileName": "big.csv",
        "text": "x".repeat(
            domain::sync_contracts::wire::CONNECTOR_RUN_INPUT_TEXT_LIMIT_BYTES + 1
        )
    });
    let refusal = runtime
        .run("status".to_string(), "1.0.0".to_string(), Some(over_limit))
        .await
        .expect_err("over-limit input refused at the seam");
    assert!(refusal.contains("1 MiB limit"), "{refusal}");

    drop(runtime);
    close_host(host).await;
}
