//! Tests for the validating write host: schema validation before dispatch,
//! the type allowlist, metrics.append, and kernel read-back.

use serde_json::json;

use super::support::{assert_no_object, close_host, data_dir, open_host, valid_props};
use super::{dispatch_write, validated_object_write};
use std::sync::Arc;

#[test]
fn valid_workout_write_builds_the_kernel_envelope() {
    let params = json!({
        "id": "w1",
        "typeId": "core.workout",
        "props": valid_props(),
    });
    let object = validated_object_write(&params).expect("valid write");
    assert_eq!(object["id"], json!("w1"));
    assert_eq!(object["typeId"], json!("core.workout"));
    assert_eq!(object["typeVersion"], json!("0.2.0"));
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
fn new_health_types_validate_through_the_same_gate() {
    let sleep = json!({
        "id": "s1",
        "typeId": "core.sleep",
        "props": {
            "startedAt": "2026-12-24T22:00:00.000Z",
            "endedAt": "2026-12-25T05:00:00.000Z",
            "durationSec": 25200,
            "deepSec": 5400,
            "lightSec": 12600,
            "remSec": 6000,
            "awakeSec": 1200,
            "isNap": false,
            "source": "huawei-health",
            "sourceId": "huawei-health:sleep:1",
            "deviceId": "293816419"
        }
    });
    assert_eq!(
        validated_object_write(&sleep).expect("sleep")["typeVersion"],
        json!("0.1.0")
    );

    let body = json!({
        "id": "b1",
        "typeId": "core.body-measurement",
        "props": {
            "measuredAt": "2026-12-14T06:12:00.000Z",
            "weightKg": 98.15,
            "method": "bia",
            "source": "huawei-health",
            "sourceId": "huawei-health:body:1",
            "deviceId": "217316360"
        },
        "content": { "impedance": [{ "path": "foot_l_foot_r", "freqKhz": 50, "ohm": 524.2 }] }
    });
    assert_eq!(
        validated_object_write(&body).expect("body")["typeVersion"],
        json!("0.1.0")
    );

    let bp = json!({
        "id": "bp1",
        "typeId": "core.blood-pressure",
        "props": {
            "measuredAt": "2026-11-20T07:05:00.000Z",
            "systolicMmHg": 120,
            "diastolicMmHg": 78,
            "pulseBpm": 72,
            "source": "huawei-health",
            "sourceId": "huawei-health:bp:1",
            "deviceId": "181820492"
        }
    });
    assert_eq!(
        validated_object_write(&bp).expect("bp")["typeVersion"],
        json!("0.1.0")
    );
}

#[test]
fn props_missing_a_required_field_are_refused() {
    let mut props = valid_props();
    props.as_object_mut().expect("object").remove("durationSec");
    let params = json!({ "id": "w1", "typeId": "core.workout", "props": props });
    let error = validated_object_write(&params).expect_err("missing required field");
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
    let params = json!({ "id": "w1", "typeId": "core.workout", "props": props });
    let error = validated_object_write(&params).expect_err("closed schema refuses unknown fields");
    assert!(error.contains("schema"), "got: {error}");
}

#[test]
fn writes_are_limited_to_allowlisted_types() {
    let params = json!({
        "id": "n1",
        "typeId": "core.note",
        "props": { "description": "x", "kind": "note", "voice": null },
    });
    let error = validated_object_write(&params).expect_err("core.note is not writable");
    assert!(error.contains("limited to"), "got: {error}");
}

#[test]
fn write_requires_a_non_empty_id() {
    let params = json!({ "id": "", "typeId": "core.workout", "props": valid_props() });
    let error = validated_object_write(&params).expect_err("empty id");
    assert!(error.contains("id"), "got: {error}");
}

#[test]
fn workout_activity_must_be_canonical_and_created_at_can_be_preserved() {
    let mut props = valid_props();
    props["activity"] = json!("RUNNING");
    let params = json!({ "id": "w-bad", "typeId": "core.workout", "props": props });
    let err = validated_object_write(&params).expect_err("non-canonical activity");
    assert!(err.contains("CANONICAL_WORKOUT_ACTIVITIES"), "got: {err}");

    let ok = super::validated_object_write_with_created_at(
        &json!({ "id": "w-ok", "typeId": "core.workout", "props": valid_props() }),
        Some("2024-01-02T03:04:05.000Z"),
    )
    .expect("valid write");
    assert_eq!(ok["createdAt"], json!("2024-01-02T03:04:05.000Z"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn valid_write_and_metrics_append_dispatch_to_kernel() {
    let temp = tempfile::tempdir().expect("tempdir");
    let data_dir = data_dir(&temp);
    let host = open_host(&data_dir).await;

    let host_ref = Arc::clone(&host);
    let handle = tokio::runtime::Handle::current();
    let params = json!({
        "id": "w1",
        "typeId": "core.workout",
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

    let host_ref = Arc::clone(&host);
    let handle = tokio::runtime::Handle::current();
    let refused = tokio::task::spawn_blocking(move || {
        dispatch_write(
            &host_ref,
            &handle,
            "types.register",
            json!({ "typeId": "x" }),
        )
    })
    .await
    .expect("join")
    .expect_err("types.register is removed");
    assert!(refused.contains("not allowlisted"), "got: {refused}");

    let host_ref = Arc::clone(&host);
    let handle = tokio::runtime::Handle::current();
    let appended = tokio::task::spawn_blocking(move || {
        dispatch_write(
            &host_ref,
            &handle,
            "metrics.append",
            json!({
                "samples": [{
                    "source": "huawei-health",
                    "deviceId": "293816419",
                    "metric": "steps",
                    "unit": "count",
                    "startMs": 1_798_179_300_000_i64,
                    "durationSec": 60,
                    "value": 22.0
                }]
            }),
        )
    })
    .await
    .expect("join")
    .expect("metrics.append");
    assert_eq!(appended["samplesStored"], json!(1));

    let read_back = host
        .call("objects.get", json!({ "id": "w1" }))
        .await
        .expect("read back the saved object");
    assert_eq!(read_back["propsJson"]["activity"], json!("run"));
    assert_eq!(read_back["propsJson"]["durationSec"], json!(1800));
    assert_eq!(read_back["typeId"], json!("core.workout"));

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
    let params = json!({ "id": "w2", "typeId": "core.workout", "props": props });
    let error = tokio::task::spawn_blocking(move || {
        dispatch_write(&host_ref, &handle, "objects.upsert", params)
    })
    .await
    .expect("join")
    .expect_err("invalid props must be refused");
    assert!(error.contains("schema"), "got: {error}");

    let read_back = host.call("objects.get", json!({ "id": "w2" })).await;
    assert_no_object(read_back, "w2");

    close_host(host).await;
}
