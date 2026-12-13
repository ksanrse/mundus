//! The edges of a compact read: the period boundary, device dictionaries,
//! canonical identity, malformed rows and the length of the recent list.

use super::*;
use serde_json::json;

#[test]
fn the_period_edges_trim_a_span_exactly() {
    let conn = setup_db();
    store_app(
        &conn,
        &tracked_app("app-code", "Code.exe", "c:\\apps\\code\\code.exe"),
    );
    // One focused stretch of fifteen minutes, from 10:00 to 10:15.
    store_day(
        &conn,
        "pc",
        DAY,
        json!({ "a": ["app-code"], "t": [], "s": [[36_000, 900, 0, -1, 0]] }),
    );

    let snapshot = answer(&conn, at(DAY, 10, 5), at(DAY, 10, 10));

    assert_eq!(snapshot.summary.total_foreground_ms, 300_000);
    assert_eq!(snapshot.summary.total_idle_ms, 0);
    assert_eq!(snapshot.recent_sessions.len(), 1);
    assert_eq!(
        snapshot.recent_sessions[0].started_at,
        "2026-05-04T10:05:00.000Z"
    );
    assert_eq!(
        snapshot.recent_sessions[0].ended_at.as_deref(),
        Some("2026-05-04T10:10:00.000Z")
    );
    assert_eq!(snapshot.recent_sessions[0].foreground_ms, 300_000);
}

#[test]
fn a_span_ending_at_the_period_start_is_not_inside_it() {
    let conn = setup_db();
    store_app(
        &conn,
        &tracked_app("app-code", "Code.exe", "c:\\apps\\code\\code.exe"),
    );
    store_day(
        &conn,
        "pc",
        DAY,
        json!({ "a": ["app-code"], "t": [], "s": [[36_000, 600, 0, -1, 0]] }),
    );

    // 10:00–10:10 is the span; a period that starts where it ends holds none
    // of it, and one that ends where it starts holds none either.
    let after = answer(&conn, at(DAY, 10, 10), at(DAY, 11, 0));
    assert_eq!(after.summary.total_runtime_ms, 0);
    assert!(after.top_apps.is_empty());
    assert!(after.recent_sessions.is_empty());

    let before = answer(&conn, at(DAY, 9, 0), at(DAY, 10, 0));
    assert_eq!(before.summary.total_runtime_ms, 0);
}

#[test]
fn each_device_resolves_its_own_dictionaries() {
    let conn = setup_db();
    store_app(
        &conn,
        &tracked_app("app-code", "Code.exe", "c:\\apps\\code\\code.exe"),
    );
    store_app(
        &conn,
        &tracked_app("app-notes", "Notes.exe", "c:\\apps\\notes\\notes.exe"),
    );
    store_day(
        &conn,
        "device-a",
        DAY,
        json!({ "a": ["app-code"], "t": [], "s": [[0, 60, 0, -1, 0]] }),
    );
    store_day(
        &conn,
        "device-b",
        DAY,
        json!({ "a": ["app-notes"], "t": [], "s": [[3_600, 120, 0, -1, 0]] }),
    );

    let (from, to) = whole_day(DAY);
    let snapshot = answer(&conn, from, to);

    assert_eq!(snapshot.summary.total_foreground_ms, 180_000);
    // The same index on two devices is two different apps.
    assert_eq!(snapshot.top_apps.len(), 2);
    let devices = snapshot
        .recent_sessions
        .iter()
        .map(|row| (row.device_name.as_str(), row.tracked_app_id.as_str()))
        .collect::<Vec<_>>();
    assert_eq!(
        devices,
        vec![("device-b", "app-notes"), ("device-a", "app-code")]
    );
}

#[test]
fn version_dirs_of_one_app_report_as_one_row_under_the_canonical_id() {
    let conn = setup_db();
    let mut old = tracked_app(
        "app-old",
        "Discord.exe",
        "c:\\apps\\discord\\app-1.0.1\\discord.exe",
    );
    old.display_name = Some("Discord — Chat".to_string());
    let mut new = tracked_app(
        "app-new",
        "Discord.exe",
        "c:\\apps\\discord\\app-1.0.2\\discord.exe",
    );
    new.display_name = Some("Discord".to_string());
    new.last_seen_at = "2026-02-01T00:00:00.000Z".to_string();
    store_app(&conn, &old);
    store_app(&conn, &new);
    store_day(
        &conn,
        "pc",
        DAY,
        json!({
            "a": ["app-old", "app-new"],
            "t": [],
            "s": [[0, 600, 0, -1, 0], [600, 300, 1, -1, 0]]
        }),
    );

    let (from, to) = whole_day(DAY);
    let snapshot = answer(&conn, from, to);

    assert_eq!(snapshot.summary.tracked_app_count, 1);
    assert_eq!(snapshot.top_apps.len(), 1);
    let discord = &snapshot.top_apps[0];
    assert_eq!(discord.id, "app-new");
    assert_eq!(discord.display_name, "Discord");
    assert_eq!(discord.foreground_ms, 900_000);
    assert_eq!(discord.sessions, 2);
    // Time stays with the ids that recorded it.
    assert_eq!(snapshot.recent_sessions.len(), 2);
}

#[test]
fn malformed_spans_are_skipped_instead_of_failing() {
    let conn = setup_db();
    store_app(
        &conn,
        &tracked_app("app-code", "Code.exe", "c:\\apps\\code\\code.exe"),
    );
    store_day(
        &conn,
        "pc",
        DAY,
        json!({
            "a": ["app-code", ""],
            "t": ["Notes"],
            "s": [
                [0, 60, 0, -1, 0],
                [10, 20, 0],
                ["x", 1, 0, 0, 0],
                [70, 0, 0, 0, 0],
                [-5, 10, 0, 0, 0],
                [86_400, 10, 0, 0, 0],
                [100, 10, 5, 0, 0],
                [200, 10, 1, 0, 0],
                [i64::MAX, 10, 0, 0, 0]
            ]
        }),
    );

    let (from, to) = whole_day(DAY);
    let snapshot = answer(&conn, from, to);

    assert_eq!(snapshot.summary.total_foreground_ms, 60_000);
    assert_eq!(snapshot.summary.session_count, 1);
    assert_eq!(snapshot.recent_sessions.len(), 1);
    assert_eq!(
        snapshot.recent_sessions[0].started_at,
        "2026-05-04T00:00:00.000Z"
    );
}

#[test]
fn a_day_outside_the_period_is_not_read() {
    let conn = setup_db();
    store_app(
        &conn,
        &tracked_app("app-code", "Code.exe", "c:\\apps\\code\\code.exe"),
    );
    store_day(
        &conn,
        "pc",
        EARLIER_DAY,
        json!({ "a": ["app-code"], "t": [], "s": [[0, 600, 0, -1, 0]] }),
    );

    let snapshot = answer(&conn, day_start(DAY), day_start(DAY) + 60_000);

    assert_eq!(snapshot.summary.total_runtime_ms, 0);
    assert_eq!(snapshot.daily_trend.len(), 1);
    assert_eq!(snapshot.daily_trend[0].date, DAY);
}

#[test]
fn the_recent_list_keeps_the_newest_stretches_and_stops_at_the_requested_length() {
    let conn = setup_db();
    store_app(
        &conn,
        &tracked_app("app-code", "Code.exe", "c:\\apps\\code\\code.exe"),
    );
    store_day(
        &conn,
        "pc",
        DAY,
        json!({
            "a": ["app-code"],
            "t": [],
            "s": [[0, 60, 0, -1, 0], [600, 60, 0, -1, 0], [1_200, 60, 0, -1, 0]]
        }),
    );

    let (from, to) = whole_day(DAY);
    let snapshot = super::super::load_usage_analytics_between(&conn, from, to, 10, 2, None)
        .expect("analytics answers");

    assert_eq!(snapshot.summary.session_count, 3);
    assert_eq!(snapshot.recent_sessions.len(), 2);
    assert_eq!(
        snapshot.recent_sessions[0].started_at,
        "2026-05-04T00:20:00.000Z"
    );
    assert_eq!(
        snapshot.recent_sessions[1].started_at,
        "2026-05-04T00:10:00.000Z"
    );
}
