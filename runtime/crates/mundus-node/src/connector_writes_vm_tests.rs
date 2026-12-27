//! The full VM → SDK → validating host → kernel → read-back chain through
//! the run route.

use serde_json::json;

use super::support::{
    assert_no_object, close_host, data_dir, open_host, valid_props, write_package,
};
use crate::connectors::{execute, ConnectorsOp};

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn vm_write_chain_runs_through_the_run_route() {
    let temp = tempfile::tempdir().expect("tempdir");
    let data_dir = data_dir(&temp);
    let host = open_host(&data_dir).await;
    let source = temp.path().join("pkg");
    write_package(
        &source,
        "writer",
        r#"function main(input) {
  const result = mundus.objects.upsert({
    id: input.id,
    typeId: "core.workout",
    props: {
      activity: input.activity,
      startedAt: input.startedAt,
      durationSec: input.durationSec,
      source: "vm-chain",
      sourceId: input.id,
    },
  });
  return { upserted: result };
}
"#,
        &["objects.upsert"],
    );
    execute(
        ConnectorsOp::Install,
        &host,
        &data_dir,
        &json!({ "path": source.to_string_lossy() }),
    )
    .await
    .expect("install writer package");

    let ran = execute(
        ConnectorsOp::Run,
        &host,
        &data_dir,
        &json!({
            "id": "writer",
            "input": {
                "id": "w9",
                "activity": "swim",
                "startedAt": "2026-02-01T08:00:00.000Z",
                "durationSec": 900,
            }
        }),
    )
    .await
    .expect("run the writer connector");
    assert_eq!(ran["result"]["upserted"], json!(true));

    let read_back = host
        .call("objects.get", json!({ "id": "w9" }))
        .await
        .expect("read back the VM-written object");
    assert_eq!(read_back["propsJson"]["activity"], json!("swim"));
    assert_eq!(read_back["propsJson"]["source"], json!("vm-chain"));

    close_host(host).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn vm_write_without_permission_is_refused_pre_host() {
    let temp = tempfile::tempdir().expect("tempdir");
    let data_dir = data_dir(&temp);
    let host = open_host(&data_dir).await;
    let source = temp.path().join("pkg");
    write_package(
        &source,
        "writer",
        r#"function main(input) {
  return mundus.objects.upsert({ id: input.id, typeId: "core.workout", props: input.props });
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
    .expect("install writer package");

    let error = execute(
        ConnectorsOp::Run,
        &host,
        &data_dir,
        &json!({
            "id": "writer",
            "input": { "id": "w10", "props": valid_props() }
        }),
    )
    .await
    .expect_err("undeclared write permission must be refused");
    assert_eq!(error.0, hyper::StatusCode::FORBIDDEN);
    assert!(
        error.1.contains("has not declared permission"),
        "got: {}",
        error.1
    );
    let read_back = host.call("objects.get", json!({ "id": "w10" })).await;
    assert_no_object(read_back, "w10");

    close_host(host).await;
}
