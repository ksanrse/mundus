use super::*;
use serde_json::Value;

const DEVICE: &str = "timeline-device";
const OTHER_DEVICE: &str = "timeline-device-2";
const DAY: &str = "2026-05-04";
/// 2026-05-04T00:00:00Z — the UTC midnight every test writes from.
const MIDNIGHT: i64 = 1_777_852_800;

async fn open_service() -> (ServiceFixture, ArkService) {
    let fixture = service_fixture();
    let db_path = fixture.db_path().to_string_lossy().into_owned();
    initialize_test_database(&fixture.state, db_path.clone())
        .await
        .unwrap();
    let service = ArkService::open(&db_path)
        .await
        .expect("the service opens the database");
    (fixture, service)
}

async fn close(fixture: ServiceFixture, service: ArkService) {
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
    service: &ArkService,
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

async fn timeline(service: &ArkService, params: Value) -> Value {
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
