use super::*;
use serde_json::Value;

const DEVICE: &str = "timeline-device";
const OTHER_DEVICE: &str = "timeline-device-2";
const DAY: &str = "2026-05-04";
/// 2026-05-04T00:00:00Z — the UTC midnight every test writes from.
const MIDNIGHT: i64 = 1_777_852_800;

async fn open_service() -> (ServiceFixture, MundusCoreService) {
    let fixture = service_fixture();
    let db_path = fixture.db_path().to_string_lossy().into_owned();
    initialize_test_database(&fixture.state, db_path.clone())
        .await
        .unwrap();
    let service = MundusCoreService::open(&db_path)
        .await
        .expect("the service opens the database");
    (fixture, service)
}

async fn close(fixture: ServiceFixture, service: MundusCoreService) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    service.shutdown(deadline).await.unwrap();
    fixture.shutdown().await;
}

#[tokio::test]
async fn app_labels_omit_unknown_ids_and_bound_requests() {
    let (fixture, service) = open_service().await;
    let labels = service
        .call("usage.apps.labels", json!({"app_ids": ["unknown"]}))
        .await
        .unwrap();
    assert_eq!(labels, json!({}));
    assert!(service
        .call("usage.apps.labels", json!({"app_ids": vec!["x"; 1001]}))
        .await
        .is_err());
    close(fixture, service).await;
}

async fn record(
    service: &MundusCoreService,
    device_id: &str,
    start: i64,
    end: i64,
    app_id: &str,
    window_title: Option<&str>,
    flags: i64,
) {
    service
        .call(
            "usage.spans.upsert",
            json!({ "usage_span": {
                "deviceId": device_id,
                "startedAtUnix": start,
                "endedAtUnix": end,
                "trackedAppId": app_id,
                "windowTitle": window_title,
                "flags": flags,
                "updatedAt": "2026-05-04T00:00:00.000Z",
            }}),
        )
        .await
        .expect("the span write is accepted");
}

async fn timeline(service: &MundusCoreService, params: Value) -> Value {
    service
        .call("usage.timeline", params)
        .await
        .expect("the timeline read is accepted")
}

#[tokio::test]
async fn usage_timeline_splits_a_span_at_utc_midnight() {
    let (fixture, service) = open_service().await;
    record(
        &service,
        DEVICE,
        MIDNIGHT + 86_390,
        MIDNIGHT + 86_410,
        "app-editor",
        Some("Draft"),
        0,
    )
    .await;

    let page = timeline(&service, json!({ "day": DAY, "include_titles": true })).await;
    assert_eq!(page["day"], json!(DAY));
    assert_eq!(
        page["items"],
        json!([{
            "deviceId": DEVICE,
            "appId": "app-editor",
            "startSecond": 86_390,
            "durationSeconds": 10,
            "idle": false,
            "private": false,
            "collectionDown": false,
            "title": "Draft",
        }])
    );
    assert_eq!(page["nextOffset"], Value::Null);

    let next_day = timeline(&service, json!({ "day": "2026-05-05" })).await;
    let item = &next_day["items"][0];
    assert_eq!(item["startSecond"], json!(0));
    assert_eq!(item["durationSeconds"], json!(10));
    assert!(item.get("title").is_none(), "titles are opt-in: {next_day}");
    close(fixture, service).await;
}

#[tokio::test]
async fn usage_timeline_merges_adjacent_writes_of_the_same_key() {
    let (fixture, service) = open_service().await;
    record(
        &service,
        DEVICE,
        MIDNIGHT,
        MIDNIGHT + 60,
        "app-editor",
        Some("Docs"),
        0,
    )
    .await;
    record(
        &service,
        DEVICE,
        MIDNIGHT + 60,
        MIDNIGHT + 120,
        "app-editor",
        Some("Docs"),
        0,
    )
    .await;
    record(
        &service,
        DEVICE,
        MIDNIGHT + 120,
        MIDNIGHT + 180,
        "app-editor",
        Some("Mail"),
        0,
    )
    .await;

    let page = timeline(&service, json!({ "day": DAY })).await;
    let items = page["items"].as_array().expect("items is an array");
    assert_eq!(items.len(), 2, "{page}");
    assert_eq!(items[0]["startSecond"], json!(0));
    assert_eq!(items[0]["durationSeconds"], json!(120));
    assert_eq!(items[1]["startSecond"], json!(120));
    assert_eq!(items[1]["durationSeconds"], json!(60));
    close(fixture, service).await;
}

#[tokio::test]
async fn usage_timeline_reports_flags_and_never_leaks_private_titles() {
    let (fixture, service) = open_service().await;
    record(
        &service,
        DEVICE,
        MIDNIGHT,
        MIDNIGHT + 60,
        "app-editor",
        Some("Docs"),
        0,
    )
    .await;
    record(
        &service,
        DEVICE,
        MIDNIGHT + 100,
        MIDNIGHT + 160,
        "app-vault",
        Some("Secret"),
        2,
    )
    .await;
    record(
        &service,
        DEVICE,
        MIDNIGHT + 200,
        MIDNIGHT + 260,
        "app-terminal",
        Some("Shell"),
        1,
    )
    .await;

    let with_titles = timeline(&service, json!({ "day": DAY, "include_titles": true })).await;
    let items = with_titles["items"].as_array().expect("items is an array");
    assert_eq!(items[0]["idle"], json!(false));
    assert_eq!(items[0]["title"], json!("Docs"));
    assert_eq!(items[1]["private"], json!(true));
    assert_eq!(items[1]["idle"], json!(false));
    assert!(
        items[1].get("title").is_none(),
        "a private span carries no title"
    );
    assert_eq!(items[2]["idle"], json!(true));
    assert_eq!(items[2]["private"], json!(false));
    assert_eq!(items[2]["title"], json!("Shell"));

    let plain = timeline(&service, json!({ "day": DAY })).await;
    for item in plain["items"].as_array().expect("items is an array") {
        assert!(item.get("title").is_none(), "titles are opt-in: {plain}");
    }
    close(fixture, service).await;
}

#[tokio::test]
async fn usage_timeline_pages_chronologically_across_devices() {
    let (fixture, service) = open_service().await;
    record(
        &service,
        DEVICE,
        MIDNIGHT,
        MIDNIGHT + 10,
        "app-one",
        None,
        0,
    )
    .await;
    record(
        &service,
        OTHER_DEVICE,
        MIDNIGHT + 50,
        MIDNIGHT + 60,
        "app-two",
        None,
        0,
    )
    .await;
    record(
        &service,
        DEVICE,
        MIDNIGHT + 100,
        MIDNIGHT + 110,
        "app-three",
        None,
        0,
    )
    .await;

    let first = timeline(&service, json!({ "day": DAY, "limit": 2 })).await;
    assert_eq!(first["items"].as_array().expect("items").len(), 2);
    assert_eq!(first["items"][0]["deviceId"], json!(DEVICE));
    assert_eq!(first["items"][0]["startSecond"], json!(0));
    assert_eq!(first["items"][1]["deviceId"], json!(OTHER_DEVICE));
    assert_eq!(first["items"][1]["startSecond"], json!(50));
    assert_eq!(first["nextOffset"], json!(2));

    let second = timeline(&service, json!({ "day": DAY, "offset": 2, "limit": 2 })).await;
    let items = second["items"].as_array().expect("items");
    assert_eq!(items.len(), 1, "{second}");
    assert_eq!(items[0]["appId"], json!("app-three"));
    assert_eq!(second["nextOffset"], Value::Null);

    let one = timeline(&service, json!({ "day": DAY, "device_id": OTHER_DEVICE })).await;
    let items = one["items"].as_array().expect("items");
    assert_eq!(items.len(), 1, "{one}");
    assert_eq!(items[0]["appId"], json!("app-two"));
    close(fixture, service).await;
}

#[tokio::test]
async fn usage_timeline_rejects_bad_requests() {
    let (fixture, service) = open_service().await;
    let cases = [
        (json!({ "day": "2026-5-4" }), "exact UTC date"),
        (json!({ "day": "2026-05-04T00:00:00Z" }), "exact UTC date"),
        (
            json!({ "day": DAY, "offset": -1 }),
            "offset must be zero or greater",
        ),
        (
            json!({ "day": DAY, "limit": 0 }),
            "limit must be between 1 and 1000",
        ),
        (
            json!({ "day": DAY, "limit": 1001 }),
            "limit must be between 1 and 1000",
        ),
        (
            json!({ "day": DAY, "includeTitles": true }),
            "does not accept parameter",
        ),
    ];
    for (params, expected) in cases {
        let error = service
            .call("usage.timeline", params)
            .await
            .expect_err("a malformed timeline request is rejected");
        assert!(
            format!("{error:?}").contains(expected),
            "{expected}: {error:?}"
        );
    }

    let missing_day = service
        .call("usage.timeline", json!({}))
        .await
        .expect_err("day is required");
    assert!(
        format!("{missing_day:?}").contains("missing field"),
        "{missing_day:?}"
    );

    let empty = timeline(&service, json!({ "day": DAY, "limit": 1000 })).await;
    assert_eq!(empty["items"], json!([]));
    assert_eq!(empty["nextOffset"], Value::Null);
    close(fixture, service).await;
}

/// One call carries many spans: the seed and any importer write a year of
/// usage, and a commit per span made that a minute of waiting.
#[tokio::test]
async fn usage_spans_upsert_batch_writes_every_span_in_one_call() {
    let (fixture, service) = open_service().await;
    let spans: Vec<Value> = (0..50)
        .map(|index| {
            json!({
                "deviceId": DEVICE,
                "startedAtUnix": MIDNIGHT + index * 60,
                "endedAtUnix": MIDNIGHT + index * 60 + 30,
                "trackedAppId": "app-batch",
                "windowTitle": "Batch",
                "flags": 0,
                "updatedAt": "2026-05-04T00:00:00.000Z",
            })
        })
        .collect();
    let answer = service
        .call("usage.spans.batch", json!({ "usage_spans": spans }))
        .await
        .expect("the batch write is accepted");
    // One day touched, one day revision: the batch does not bump the day once
    // per span.
    assert_eq!(answer["usageDayIds"].as_array().map(Vec::len), Some(1));

    let day = timeline(&service, json!({ "day": DAY, "limit": 1000 })).await;
    assert_eq!(day["items"].as_array().map(Vec::len), Some(50));

    let empty = service
        .call("usage.spans.batch", json!({ "usage_spans": [] }))
        .await
        .expect("an empty batch is not an error");
    assert_eq!(empty, json!({ "usageDayIds": [] }));
    close(fixture, service).await;
}

/// A page showing a year asks once, not once per day.
#[tokio::test]
async fn usage_timeline_range_answers_every_day_in_one_read() {
    let (fixture, service) = open_service().await;
    record(
        &service,
        DEVICE,
        MIDNIGHT + 3_600,
        MIDNIGHT + 5_400,
        "app-a",
        None,
        0,
    )
    .await;
    record(
        &service,
        DEVICE,
        MIDNIGHT + 86_400 + 3_600,
        MIDNIGHT + 86_400 + 7_200,
        "app-b",
        None,
        0,
    )
    .await;

    let range = service
        .call(
            "usage.timeline.range",
            json!({ "from_day": DAY, "to_day": "2026-05-05" }),
        )
        .await
        .expect("the range read is accepted");
    let days = range["days"].as_array().expect("days is an array");
    assert_eq!(days.len(), 2);
    assert_eq!(days[0]["day"], json!(DAY));
    assert_eq!(days[0]["items"].as_array().map(Vec::len), Some(1));
    assert_eq!(days[1]["day"], json!("2026-05-05"));
    assert_eq!(days[1]["items"][0]["appId"], json!("app-b"));

    // A range with nothing in it answers no days, and a day outside it is not
    // read.
    let empty = service
        .call(
            "usage.timeline.range",
            json!({ "from_day": "2026-06-01", "to_day": "2026-06-30" }),
        )
        .await
        .expect("an empty range reads");
    assert_eq!(empty["days"], json!([]));

    for (params, expected) in [
        (
            json!({ "from_day": "2026-05-05", "to_day": "2026-05-04" }),
            "from_day <= to_day",
        ),
        (
            json!({ "from_day": "2020-01-01", "to_day": "2026-05-04" }),
            "the limit is 1100",
        ),
    ] {
        let error = service
            .call("usage.timeline.range", params)
            .await
            .expect_err("a malformed range is rejected");
        assert!(
            format!("{error:?}").contains(expected),
            "{expected}: {error:?}"
        );
    }
    close(fixture, service).await;
}

#[tokio::test]
async fn usage_timeline_reports_collection_down_gap_markers() {
    // Flag bit 2 (value 4) marks a span as a collection-down gap marker: a
    // period when the tracker was not running. It reads back with
    // `collectionDown: true` and carries no idle or private flag.
    let (fixture, service) = open_service().await;
    record(
        &service,
        DEVICE,
        MIDNIGHT + 3_600,
        MIDNIGHT + 7_200,
        "tracker-down",
        None,
        4,
    )
    .await;
    // A real usage span beside it, to prove the two never merge.
    record(
        &service,
        DEVICE,
        MIDNIGHT,
        MIDNIGHT + 3_600,
        "app-editor",
        Some("Draft"),
        0,
    )
    .await;

    let page = timeline(&service, json!({ "day": DAY, "include_titles": true })).await;
    let items = page["items"].as_array().expect("items is an array");
    assert_eq!(items.len(), 2, "{page}");

    // The usage span reads as before, with collectionDown false.
    assert_eq!(items[0]["appId"], json!("app-editor"));
    assert_eq!(items[0]["collectionDown"], json!(false));
    assert_eq!(items[0]["idle"], json!(false));

    // The gap marker reads with collectionDown true and no title.
    assert_eq!(items[1]["appId"], json!("tracker-down"));
    assert_eq!(items[1]["collectionDown"], json!(true));
    assert_eq!(items[1]["idle"], json!(false));
    assert_eq!(items[1]["private"], json!(false));
    assert!(
        items[1].get("title").is_none(),
        "gap markers carry no title"
    );
    assert_eq!(items[1]["startSecond"], json!(3_600));
    assert_eq!(items[1]["durationSeconds"], json!(3_600));
    close(fixture, service).await;
}
