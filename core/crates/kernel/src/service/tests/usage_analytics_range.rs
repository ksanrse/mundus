//! What a `usage.analytics` window answers: the same numbers the timeline and
//! the label lookup report for it, and the trailing day count old callers send.

use super::usage_analytics_fixture::*;
use super::*;
use chrono::{Duration, Utc};

#[tokio::test]
async fn analytics_interval_matches_the_timeline_labels_and_alias() {
    let (fixture, service) = open_service().await;
    record_app(&service, "app-editor", "Editor").await;
    record_app(&service, "app-video", "Video").await;
    record_app(&service, "app-old", "Old").await;

    // 20:00-21:00, active.
    record_span(
        &service,
        MIDNIGHT + 72_000,
        MIDNIGHT + 75_600,
        "app-editor",
        Some("Draft"),
        0,
    )
    .await;
    // 23:30-00:30, idle: the span the timeline has to split at midnight.
    record_span(
        &service,
        MIDNIGHT + 84_600,
        MIDNIGHT + 88_200,
        "app-video",
        Some("Lecture"),
        1,
    )
    .await;
    // 10:00 the same day, before the window below.
    record_span(
        &service,
        MIDNIGHT + 36_000,
        MIDNIGHT + 39_600,
        "app-old",
        Some("Legacy"),
        0,
    )
    .await;

    // 20:00 inclusive to 06:00 the next day exclusive, in Unix milliseconds.
    let from_ms = (MIDNIGHT + 72_000) * MS_PER_SECOND;
    let to_ms = (MIDNIGHT + 108_000) * MS_PER_SECOND;
    let window = json!({ "from_ms": from_ms, "to_ms": to_ms, "top_apps_limit": 10 });
    let snapshot = analytics(&service, "usage.analytics", window.clone()).await;

    assert_eq!(
        snapshot["topApps"].as_array().map(Vec::len),
        Some(2),
        "only the apps recorded inside the window are ranked: {snapshot}"
    );
    assert_eq!(
        app_field(&snapshot, "app-editor", "foregroundMs"),
        Some(3_600_000)
    );
    assert_eq!(app_field(&snapshot, "app-editor", "idleMs"), Some(0));
    assert_eq!(app_field(&snapshot, "app-video", "idleMs"), Some(3_600_000));
    assert_eq!(
        app_field(&snapshot, "app-video", "foregroundMs"),
        Some(0),
        "an idle span is idle time, not active time: {snapshot}"
    );
    assert!(
        app_field(&snapshot, "app-old", "runtimeMs").is_none(),
        "a span before the window is not in it: {snapshot}"
    );

    let trend = snapshot["dailyTrend"]
        .as_array()
        .expect("the trend is an array");
    assert_eq!(
        trend.first().map(|point| point["date"].clone()),
        Some(json!("2026-05-04"))
    );
    assert_eq!(
        trend.last().map(|point| point["date"].clone()),
        Some(json!("2026-05-05")),
        "a window across midnight covers both UTC days: {snapshot}"
    );

    // The timeline is the same spans, day by day, so the two reads agree.
    let mut timeline_ms: std::collections::BTreeMap<String, i64> =
        std::collections::BTreeMap::new();
    for day in ["2026-05-04", "2026-05-05"] {
        let page = service
            .call("usage.timeline", json!({ "day": day, "limit": 1000 }))
            .await
            .expect("the timeline page is accepted");
        for item in page["items"].as_array().expect("timeline items") {
            let app_id = item["appId"].as_str().expect("appId").to_string();
            let duration_ms = item["durationSeconds"].as_i64().expect("duration") * MS_PER_SECOND;
            *timeline_ms.entry(app_id).or_default() += duration_ms;
        }
    }
    assert_eq!(timeline_ms.get("app-editor"), Some(&3_600_000));
    assert_eq!(
        timeline_ms.get("app-video"),
        Some(&3_600_000),
        "the midnight crossing keeps its full duration across two days"
    );
    assert_eq!(
        timeline_ms.get("app-old"),
        Some(&3_600_000),
        "the timeline keeps what the analytics window leaves out"
    );
    for (app_id, total_ms) in timeline_ms
        .iter()
        .filter(|(app_id, _)| *app_id != "app-old")
    {
        assert_eq!(
            app_field(&snapshot, app_id, "runtimeMs"),
            Some(*total_ms),
            "{app_id} totals the same in both reads: {snapshot}"
        );
    }

    // Every ranked id is one the label lookup can name, with the same name.
    let labels = service
        .call(
            "usage.apps.labels",
            json!({ "app_ids": ["app-editor", "app-video", "app-old"] }),
        )
        .await
        .expect("the label lookup is accepted");
    assert_eq!(labels["app-editor"]["canonicalId"], json!("app-editor"));
    assert_eq!(labels["app-video"]["displayName"], json!("Video"));
    for row in snapshot["topApps"].as_array().expect("top apps") {
        let app_id = row["id"].as_str().expect("id");
        assert_eq!(
            row["displayName"].as_str(),
            labels[app_id]["displayName"].as_str(),
            "{row} carries the label the lookup reports: {labels}"
        );
    }

    // The pre-dotted client name is the same operation, window included.
    let alias = analytics(&service, "get_usage_analytics", window).await;
    assert_eq!(
        without_generated_at(alias),
        without_generated_at(snapshot),
        "the alias answers the same window with the same numbers"
    );
    close(fixture, service).await;
}

#[tokio::test]
async fn range_days_keeps_recent_activity_and_drops_older_data() {
    let (fixture, service) = open_service().await;
    record_app(&service, "app-now", "Now").await;
    record_app(&service, "app-then", "Then").await;

    // Inside any trailing window: a minute, starting three quarters of an hour
    // before the request, so the test does not depend on the hour it runs at.
    let recent_start = (Utc::now() - Duration::minutes(45)).timestamp();
    record_span(
        &service,
        recent_start,
        recent_start + 600,
        "app-now",
        None,
        0,
    )
    .await;
    // Outside a week: 2026-05-04, months before today.
    record_span(
        &service,
        MIDNIGHT + 36_000,
        MIDNIGHT + 39_600,
        "app-then",
        None,
        0,
    )
    .await;

    let week = analytics(
        &service,
        "usage.analytics",
        json!({ "range_days": 7, "top_apps_limit": 10 }),
    )
    .await;
    assert_eq!(
        week["dailyTrend"].as_array().map(Vec::len),
        Some(7),
        "range_days 7 is seven UTC days: {week}"
    );
    assert_eq!(
        week["dailyTrend"]
            .as_array()
            .expect("the trend is an array")
            .iter()
            .filter_map(|point| point["sessions"].as_i64())
            .sum::<i64>(),
        1,
        "the older span is outside the week: {week}"
    );
    assert_eq!(app_field(&week, "app-now", "foregroundMs"), Some(600_000));
    assert!(
        app_field(&week, "app-then", "runtimeMs").is_none(),
        "old data stays out of the week: {week}"
    );

    // 3650 days is the widest window Atlas asks for, and it reaches the span.
    let decade = analytics(
        &service,
        "usage.analytics",
        json!({ "range_days": 3650, "top_apps_limit": 10 }),
    )
    .await;
    assert_eq!(decade["dailyTrend"].as_array().map(Vec::len), Some(3650));
    assert_eq!(
        app_field(&decade, "app-then", "foregroundMs"),
        Some(3_600_000),
        "{decade}"
    );
    assert_eq!(app_field(&decade, "app-now", "foregroundMs"), Some(600_000));
    close(fixture, service).await;
}
