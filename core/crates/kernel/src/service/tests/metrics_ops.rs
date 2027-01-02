use super::*;

#[tokio::test]
async fn metrics_rpc_roundtrips_and_objects_list_paginates() {
    let dir = crate::test_support::temp_dir();
    let db_path = dir.path().join("ark.db");
    let service = MundusCoreService::open(db_path.to_string_lossy().into_owned())
        .await
        .expect("service opens");

    let catalog = service
        .call("metrics.catalog", json!({}))
        .await
        .expect("metrics.catalog");
    assert!(catalog["metrics"]
        .as_array()
        .expect("metrics")
        .iter()
        .any(|m| m["metric"] == "steps" && m["unit"] == "count"));
    assert!(catalog["workoutActivities"]
        .as_array()
        .expect("activities")
        .iter()
        .any(|a| a == "run"));
    assert!(catalog["deviceKinds"]
        .as_array()
        .expect("deviceKinds")
        .iter()
        .any(|k| k == "watch"));

    let appended = service
        .call(
            "metrics.append",
            json!({
                "samples": [
                    {
                        "source": "huawei-health",
                        "deviceId": "293816419",
                        "metric": "steps",
                        "unit": "count",
                        "startMs": 1_798_147_500_000_i64,
                        "durationSec": 60,
                        "value": 17.0
                    },
                    {
                        "source": "huawei-health",
                        "deviceId": "293816419",
                        "metric": "steps",
                        "unit": "count",
                        "startMs": 1_798_179_300_000_i64,
                        "durationSec": 60,
                        "value": 22.0
                    },
                    {
                        "source": "apple-health",
                        "deviceId": "iphone",
                        "metric": "steps",
                        "unit": "count",
                        "startMs": 1_798_179_300_000_i64,
                        "durationSec": 60,
                        "value": 20.0
                    }
                ]
            }),
        )
        .await
        .expect("metrics.append");
    assert_eq!(appended["daysUpdated"], json!(3));
    assert_eq!(appended["samplesStored"], json!(3));

    service
        .call(
            "metrics.devices.upsert",
            json!({
                "source": "huawei-health",
                "deviceId": "293816419",
                "displayName": "Huawei Watch",
                "deviceKind": "watch",
                "priority": 10
            }),
        )
        .await
        .expect("metrics.devices.upsert");

    let devices = service
        .call("metrics.devices.list", json!({}))
        .await
        .expect("metrics.devices.list");
    assert_eq!(devices.as_array().expect("devices").len(), 2);
    assert_eq!(devices[0]["displayName"], json!("Huawei Watch"));
    assert_eq!(devices[0]["priority"], json!(10));

    let raw = service
        .call(
            "metrics.query",
            json!({
                "metric": "steps",
                "fromMs": 1_798_146_000_000_i64,
                "toMs": 1_798_232_400_000_i64
            }),
        )
        .await
        .expect("metrics.query raw");
    assert_eq!(raw["samples"].as_array().expect("samples").len(), 3);

    let daily = service
        .call(
            "metrics.query",
            json!({
                "metric": "steps",
                "fromMs": 1_798_146_000_000_i64,
                "toMs": 1_798_232_400_000_i64,
                "bucket": "day",
                "tzOffsetMin": 180,
                "dedupe": "priority"
            }),
        )
        .await
        .expect("metrics.query day dedupe");
    assert_eq!(daily["dedupe"], json!("priority"));
    assert_eq!(daily["buckets"][0]["sum"], json!(39.0));

    let series = service
        .call("metrics.series", json!({}))
        .await
        .expect("metrics.series");
    assert_eq!(series.as_array().expect("series").len(), 2);

    for i in 1..=3 {
        service
            .call(
                "objects.upsert",
                json!({
                    "object": {
                        "id": format!("note-{i}"),
                        "typeId": "core.note",
                        "typeVersion": "0.2.0",
                        "title": format!("Note {i}"),
                        "contentJson": {"type": "doc", "content": []},
                        "propsJson": {"description": null, "kind": "note", "voice": null},
                        "createdAt": format!("2026-10-0{i}T00:00:00.000Z"),
                        "updatedAt": format!("2026-10-0{i}T00:00:00.000Z"),
                        "deletedAt": null
                    }
                }),
            )
            .await
            .expect("upsert note");
    }

    service
        .call(
            "objects.upsert",
            json!({
                "object": {
                    "id": "w-old",
                    "typeId": "core.workout",
                    "typeVersion": "0.2.0",
                    "title": "Run 2021",
                    "contentJson": {},
                    "propsJson": {
                        "activity": "run",
                        "startedAt": "2021-06-01T07:00:00.000Z",
                        "durationSec": 1800,
                        "distanceM": 5000.0,
                        "avgHeartRate": 150,
                        "calories": null,
                        "exercises": [],
                        "source": "garmin",
                        "sourceId": "garmin:1",
                        "deviceId": "g1"
                    },
                    "createdAt": "2026-12-20T00:00:00.000Z",
                    "updatedAt": "2026-12-20T00:00:00.000Z",
                    "deletedAt": null
                }
            }),
        )
        .await
        .expect("upsert workout");

    let filtered = service
        .call(
            "objects.list",
            json!({
                "typeId": "core.workout",
                "activity": "run",
                "source": "garmin",
                "from": "2021-01-01T00:00:00.000Z",
                "to": "2022-01-01T00:00:00.000Z",
                "sortBy": "occurredAt",
                "summaries": true
            }),
        )
        .await
        .expect("filtered workout list");
    assert_eq!(filtered.as_array().expect("filtered").len(), 1);
    assert_eq!(filtered[0]["id"], json!("w-old"));

    let page = service
        .call(
            "objects.list",
            json!({ "typeId": "core.note", "limit": 1, "offset": 1 }),
        )
        .await
        .expect("paged list");
    assert_eq!(page.as_array().expect("page").len(), 1);
    assert_eq!(page[0]["id"], json!("note-2"));

    let bad = service
        .call("objects.list", json!({ "limit": 0 }))
        .await
        .expect_err("limit 0 refused");
    assert!(bad.to_string().contains("limit"), "got: {bad}");

    service
        .shutdown(std::time::Instant::now() + std::time::Duration::from_secs(5))
        .await
        .expect("shutdown");
}
