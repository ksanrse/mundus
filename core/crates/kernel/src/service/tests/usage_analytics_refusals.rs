//! What `usage.analytics` refuses: a window it cannot read, and a title the
//! recorded flags say must not leave the database.

use super::usage_analytics_fixture::*;
use super::*;

const SECRET: &str = "tax-return-2025.pdf";

#[tokio::test]
async fn analytics_rejects_a_window_it_cannot_read() {
    let (fixture, service) = open_service().await;
    let day_ms = MIDNIGHT * MS_PER_SECOND;
    let widest_ms = 3_650 * MS_PER_DAY;
    let cases = [
        (json!({ "from_ms": day_ms }), "from_ms and to_ms together"),
        (json!({ "to_ms": day_ms }), "from_ms and to_ms together"),
        (
            json!({ "from_ms": day_ms, "to_ms": day_ms }),
            "from_ms below to_ms",
        ),
        (
            json!({ "from_ms": day_ms, "to_ms": day_ms - 1 }),
            "from_ms below to_ms",
        ),
        (
            json!({ "from_ms": -1, "to_ms": day_ms }),
            "at or after the Unix epoch",
        ),
        (
            json!({ "range_days": 7, "from_ms": day_ms, "to_ms": day_ms + 1_000 }),
            "either range_days or from_ms with to_ms",
        ),
        (
            json!({ "from_ms": 0, "to_ms": widest_ms + 1 }),
            "at most 3650 days",
        ),
        (json!({ "range_days": 3_651 }), "at most 3650 range_days"),
        (
            json!({ "from_ms": i64::MAX - 1, "to_ms": i64::MAX }),
            "dates through 9999-12-31",
        ),
    ];
    for (params, expected) in cases {
        for operation in ["usage.analytics", "get_usage_analytics"] {
            let error = service
                .call(operation, params.clone())
                .await
                .expect_err("a window the service cannot read is rejected");
            assert!(
                format!("{error:?}").contains(expected),
                "{operation} {params}: {error:?}"
            );
        }
    }

    // The widest window is accepted, which is the edge the rejection sits on.
    let widest = analytics(
        &service,
        "usage.analytics",
        json!({ "from_ms": 0, "to_ms": widest_ms }),
    )
    .await;
    assert_eq!(widest["topApps"], json!([]));
    // An empty database still answers the default window.
    let default = analytics(&service, "usage.analytics", json!({})).await;
    assert_eq!(default["topApps"], json!([]));
    close(fixture, service).await;
}

#[tokio::test]
async fn a_private_span_keeps_its_time_and_never_its_title() {
    let (fixture, service) = open_service().await;
    record_app(&service, "app-vault", "Vault").await;
    record_span(
        &service,
        MIDNIGHT + 36_000,
        MIDNIGHT + 39_600,
        "app-vault",
        Some(SECRET),
        2,
    )
    .await;

    let from_ms = MIDNIGHT * MS_PER_SECOND;
    let to_ms = (MIDNIGHT + 86_400) * MS_PER_SECOND;
    for operation in ["usage.analytics", "get_usage_analytics"] {
        let response = analytics(
            &service,
            operation,
            json!({ "from_ms": from_ms, "to_ms": to_ms, "top_apps_limit": 10 }),
        )
        .await;
        assert_eq!(
            app_field(&response, "app-vault", "runtimeMs"),
            Some(3_600_000),
            "{operation} still counts the private time: {response}"
        );
        assert!(
            !response.to_string().contains(SECRET),
            "{operation} leaks a private title: {response}"
        );
    }

    let page = service
        .call(
            "usage.timeline",
            json!({ "day": "2026-05-04", "include_titles": true }),
        )
        .await
        .expect("the timeline page is accepted");
    assert_eq!(page["items"][0]["private"], json!(true));
    assert_eq!(page["items"][0]["durationSeconds"], json!(3_600));
    assert!(
        !page.to_string().contains(SECRET),
        "the timeline leaks a private title: {page}"
    );
    close(fixture, service).await;
}
