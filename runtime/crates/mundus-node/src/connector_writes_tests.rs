//! Tests for the validating write host: schema validation before dispatch,
//! the type allowlist, and the kernel read-back.

use serde_json::json;

use super::support::{assert_no_object, close_host, data_dir, open_host, valid_props};
use super::{dispatch_write, validated_workout_write, WRITABLE_TYPE_ID};
use std::sync::Arc;

#[test]
fn valid_workout_write_builds_the_kernel_envelope() {
    let params = json!({
        "id": "w1",
        "typeId": WRITABLE_TYPE_ID,
        "props": valid_props(),
    });
    let object = validated_workout_write(&params).expect("valid write");
    assert_eq!(object["id"], json!("w1"));
    assert_eq!(object["typeId"], json!(WRITABLE_TYPE_ID));
    assert_eq!(object["typeVersion"], json!("0.1.0"));
    assert_eq!(
        object["title"],
        json!("run"),
        "title defaults to props.activity"
    );
    assert_eq!(object["propsJson"]["activity"], json!("run"));
    assert!(object["createdAt"].as_str().is_some());
    assert_eq!(object["createdAt"], object["updatedAt"]);
}

#[test]
fn props_missing_a_required_field_are_refused() {
    let mut props = valid_props();
    props.as_object_mut().expect("object").remove("durationSec");
    let params = json!({ "id": "w1", "typeId": WRITABLE_TYPE_ID, "props": props });
    let error = validated_workout_write(&params).expect_err("missing required field");
    assert!(
        error.contains("schema"),
        "the refusal must name the schema validation: {error}"
    );
}

#[test]
fn props_with_an_unknown_field_are_refused() {
    let mut props = valid_props();
    props
        .as_object_mut()
        .expect("object")
        .insert("invented".to_string(), json!(1));
    let params = json!({ "id": "w1", "typeId": WRITABLE_TYPE_ID, "props": props });
    let error = validated_workout_write(&params).expect_err("closed schema refuses unknown fields");
    assert!(error.contains("schema"), "got: {error}");
}

#[test]
fn writes_are_limited_to_the_allowlisted_type() {
    let params = json!({
        "id": "n1",
        "typeId": "core.note",
        "props": { "description": "x", "kind": "note", "voice": null },
    });
    let error = validated_workout_write(&params).expect_err("core.note is not writable");
    assert!(error.contains("limited to"), "got: {error}");
}

#[test]
fn write_requires_a_non_empty_id() {
    let params = json!({ "id": "", "typeId": WRITABLE_TYPE_ID, "props": valid_props() });
    let error = validated_workout_write(&params).expect_err("empty id");
    assert!(error.contains("id"), "got: {error}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn valid_write_dispatches_to_the_kernel_and_reads_back() {
    let temp = tempfile::tempdir().expect("tempdir");
    let data_dir = data_dir(&temp);
    let host = open_host(&data_dir).await;

    // Mirror production: the SDK call runs on the VM's blocking thread.
    let host_ref = Arc::clone(&host);
    let handle = tokio::runtime::Handle::current();
    let params = json!({
        "id": "w1",
        "typeId": WRITABLE_TYPE_ID,
        "props": valid_props(),
        "content": { "note": "from the connector" },
    });
    let result = tokio::task::spawn_blocking(move || {
        dispatch_write(&host_ref, &handle, "objects.upsert", params)
    })
    .await
    .expect("join")
    .expect("dispatch write");
    assert_eq!(result, json!(true), "kernel objects.upsert answers true");

    let read_back = host
        .call("objects.get", json!({ "id": "w1" }))
        .await
        .expect("read back the saved object");
    assert_eq!(read_back["propsJson"]["activity"], json!("run"));
    assert_eq!(read_back["propsJson"]["durationSec"], json!(1800));
    assert_eq!(read_back["typeId"], json!(WRITABLE_TYPE_ID));

    close_host(host).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn invalid_write_is_refused_before_the_kernel() {
    let temp = tempfile::tempdir().expect("tempdir");
    let data_dir = data_dir(&temp);
    let host = open_host(&data_dir).await;

    let mut props = valid_props();
    props.as_object_mut().expect("object").remove("source");
    let host_ref = Arc::clone(&host);
    let handle = tokio::runtime::Handle::current();
    let params = json!({ "id": "w2", "typeId": WRITABLE_TYPE_ID, "props": props });
    let error = tokio::task::spawn_blocking(move || {
        dispatch_write(&host_ref, &handle, "objects.upsert", params)
    })
    .await
    .expect("join")
    .expect_err("invalid props must be refused");
    assert!(error.contains("schema"), "got: {error}");

    // Nothing landed: the read-back carries no object for the refused id.
    let read_back = host.call("objects.get", json!({ "id": "w2" })).await;
    assert_no_object(read_back, "w2");

    close_host(host).await;
}
