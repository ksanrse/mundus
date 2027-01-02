use super::*;
use chrono::DateTime;
use domain::metrics::{MetricQueryParams, SourceDeviceUpsert};

fn ts_ms(iso: &str) -> i64 {
    DateTime::parse_from_rfc3339(iso)
        .expect("valid rfc3339")
        .timestamp_millis()
}

fn db() -> Connection {
    let conn = Connection::open_in_memory().expect("open memory db");
    conn.execute_batch(crate::schema::CREATE_TABLES)
        .expect("create schema");
    conn
}

fn sample(
    source: &str,
    device_id: &str,
    metric: &str,
    unit: &str,
    iso: &str,
    dur: u32,
    value: f64,
) -> MetricSampleInput {
    MetricSampleInput {
        source: source.to_string(),
        device_id: device_id.to_string(),
        metric: metric.to_string(),
        unit: unit.to_string(),
        start_ms: ts_ms(iso),
        duration_sec: dur,
        value,
    }
}

#[test]
fn append_is_idempotent_and_maintains_exact_rollups() {
    let mut conn = db();
    let tx = conn.transaction().expect("tx");
    let first = append_samples(
        &tx,
        &[
            sample(
                "huawei-health",
                "dev-1",
                "steps",
                "count",
                "2026-12-25T06:15:00Z",
                60,
                22.0,
            ),
            sample(
                "huawei-health",
                "dev-1",
                "steps",
                "count",
                "2026-12-25T06:43:00Z",
                60,
                37.0,
            ),
        ],
    )
    .expect("first append");
    assert_eq!(first.days_updated, 1);
    assert_eq!(first.samples_stored, 2);

    let second = append_samples(
        &tx,
        &[
            sample(
                "huawei-health",
                "dev-1",
                "steps",
                "count",
                "2026-12-25T06:15:00Z",
                60,
                22.0,
            ),
            sample(
                "huawei-health",
                "dev-1",
                "steps",
                "count",
                "2026-12-25T06:43:00Z",
                60,
                40.0,
            ),
        ],
    )
    .expect("second append");
    assert_eq!(second.samples_stored, 2);
    tx.commit().expect("commit");

    let (count, min_v, max_v, sum_v): (i64, f64, f64, f64) = conn
        .query_row(
            "SELECT sample_count, min_val, max_val, sum_val FROM metric_days",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .expect("row");
    assert_eq!(count, 2);
    assert_eq!(min_v, 22.0);
    assert_eq!(max_v, 40.0);
    assert_eq!(sum_v, 62.0);
}

#[test]
fn append_rejects_cross_batch_unit_conflict() {
    let mut conn = db();
    let tx = conn.transaction().expect("tx");
    append_samples(
        &tx,
        &[sample(
            "garmin",
            "g1",
            "garmin.body_battery",
            "score",
            "2026-12-25T06:00:00Z",
            60,
            80.0,
        )],
    )
    .expect("first append");
    tx.commit().expect("commit");

    let tx = conn.transaction().expect("tx2");
    let err = append_samples(
        &tx,
        &[sample(
            "garmin",
            "g1",
            "garmin.body_battery",
            "pct",
            "2026-12-26T06:00:00Z",
            60,
            70.0,
        )],
    )
    .expect_err("unit conflict refused");
    assert!(err.contains("conflicting unit"), "got: {err}");
}

#[test]
fn query_handles_cross_utc_midnight_local_day_and_buckets() {
    let mut conn = db();
    let tx = conn.transaction().expect("tx");
    append_samples(
        &tx,
        &[
            sample(
                "huawei-health",
                "watch",
                "steps",
                "count",
                "2026-12-24T21:25:00Z",
                60,
                17.0,
            ),
            sample(
                "huawei-health",
                "watch",
                "steps",
                "count",
                "2026-12-24T20:55:00Z",
                60,
                99.0,
            ),
            sample(
                "huawei-health",
                "watch",
                "steps",
                "count",
                "2026-12-25T06:15:00Z",
                60,
                22.0,
            ),
        ],
    )
    .expect("append");
    tx.commit().expect("commit");

    let raw = query_metrics(
        &conn,
        &MetricQueryParams {
            metric: "steps".into(),
            from_ms: ts_ms("2026-12-24T21:00:00Z"),
            to_ms: ts_ms("2026-12-25T21:00:00Z"),
            source: None,
            device_id: None,
            bucket: None,
            tz_offset_min: None,
            dedupe: None,
        },
    )
    .expect("raw query");
    assert_eq!(raw["aggregation"], "cumulative");
    assert_eq!(raw["dedupe"], "none");
    let items = raw["samples"].as_array().expect("samples array");
    assert_eq!(items.len(), 2);
    assert_eq!(items[0]["value"], 17.0);
    assert_eq!(items[1]["value"], 22.0);

    let daily_msk = query_metrics(
        &conn,
        &MetricQueryParams {
            metric: "steps".into(),
            from_ms: ts_ms("2026-12-24T21:00:00Z"),
            to_ms: ts_ms("2026-12-25T21:00:00Z"),
            source: None,
            device_id: None,
            bucket: Some("day".into()),
            tz_offset_min: Some(180),
            dedupe: None,
        },
    )
    .expect("daily msk query");
    let buckets = daily_msk["buckets"].as_array().expect("buckets array");
    assert_eq!(buckets.len(), 1);
    assert_eq!(buckets[0]["startMs"], ts_ms("2026-12-24T21:00:00Z"));
    assert_eq!(buckets[0]["sum"], 39.0);
    assert_eq!(buckets[0]["count"], 2);
}

#[test]
fn source_devices_preserve_user_fields_and_dedupe_by_priority() {
    let mut conn = db();
    let tx = conn.transaction().expect("tx");
    append_samples(
        &tx,
        &[
            sample(
                "huawei-health",
                "watch",
                "steps",
                "count",
                "2026-12-25T08:00:00Z",
                60,
                100.0,
            ),
            sample(
                "apple-health",
                "phone",
                "steps",
                "count",
                "2026-12-25T08:00:00Z",
                60,
                80.0,
            ),
            sample(
                "apple-health",
                "phone",
                "steps",
                "count",
                "2026-12-25T08:05:00Z",
                60,
                40.0,
            ),
        ],
    )
    .expect("append");
    upsert_source_device(
        &tx,
        &SourceDeviceUpsert {
            source: "huawei-health".into(),
            device_id: "watch".into(),
            display_name: Some("My Watch".into()),
            vendor_model: None,
            device_kind: Some("watch".into()),
            priority: Some(10),
            preserve_user_fields: false,
        },
    )
    .expect("user upsert");
    upsert_source_device(
        &tx,
        &SourceDeviceUpsert {
            source: "huawei-health".into(),
            device_id: "watch".into(),
            display_name: Some("Auto Name".into()),
            vendor_model: Some("Watch GT 4".into()),
            device_kind: Some("band".into()),
            priority: Some(90),
            preserve_user_fields: true,
        },
    )
    .expect("connector upsert preserves user fields");
    tx.commit().expect("commit");

    let devices = list_source_devices(&conn, None).expect("devices");
    assert_eq!(devices.len(), 2);
    assert_eq!(devices[0].device_id, "watch");
    assert_eq!(devices[0].display_name, "My Watch");
    assert_eq!(devices[0].vendor_model, "Watch GT 4");
    assert_eq!(devices[0].device_kind, "watch");
    assert_eq!(devices[0].priority, 10);
    assert_eq!(devices[1].device_id, "phone");
    assert_eq!(devices[1].priority, 100);

    let without_dedupe = query_metrics(
        &conn,
        &MetricQueryParams {
            metric: "steps".into(),
            from_ms: ts_ms("2026-12-25T00:00:00Z"),
            to_ms: ts_ms("2026-12-26T00:00:00Z"),
            source: None,
            device_id: None,
            bucket: Some("day".into()),
            tz_offset_min: Some(0),
            dedupe: None,
        },
    )
    .expect("no dedupe");
    assert_eq!(without_dedupe["buckets"][0]["sum"], 220.0);

    let with_dedupe = query_metrics(
        &conn,
        &MetricQueryParams {
            metric: "steps".into(),
            from_ms: ts_ms("2026-12-25T00:00:00Z"),
            to_ms: ts_ms("2026-12-26T00:00:00Z"),
            source: None,
            device_id: None,
            bucket: Some("day".into()),
            tz_offset_min: Some(0),
            dedupe: Some("priority".into()),
        },
    )
    .expect("dedupe");
    assert_eq!(with_dedupe["dedupe"], "priority");
    assert_eq!(with_dedupe["buckets"][0]["sum"], 140.0);
    assert_eq!(with_dedupe["buckets"][0]["count"], 2);
}

#[test]
fn series_keeps_devices_separate() {
    let mut conn = db();
    let tx = conn.transaction().expect("tx");
    append_samples(
        &tx,
        &[
            sample(
                "huawei-health",
                "dev-a",
                "heart_rate",
                "bpm",
                "2026-12-25T00:05:00Z",
                60,
                53.0,
            ),
            sample(
                "garmin",
                "dev-b",
                "heart_rate",
                "bpm",
                "2026-12-25T00:06:00Z",
                60,
                58.0,
            ),
        ],
    )
    .expect("append");
    tx.commit().expect("commit");

    let all = list_series(&conn, None, None).expect("series");
    assert_eq!(all.len(), 2);
    let only_garmin = list_series(&conn, Some("garmin"), None).expect("garmin");
    assert_eq!(only_garmin.len(), 1);
    assert_eq!(only_garmin[0].device_id, "dev-b");
}
