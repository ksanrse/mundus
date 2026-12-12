//! What the answer reports from stored sessions: the days before a device had
//! compact history, read once, without counting a covered day twice.

use super::*;
use chrono::Utc;
use serde_json::json;

#[test]
fn stored_sessions_are_read_where_no_compact_day_covers_them() {
    let conn = setup_db();
    store_app(
        &conn,
        &tracked_app("app-code", "Code.exe", "c:\\apps\\code\\code.exe"),
    );
    store_session(
        &conn,
        "session-old",
        "pc",
        "app-code",
        (at(EARLIER_DAY, 10, 0), at(EARLIER_DAY, 10, 10)),
        (600_000, 0),
    );

    let (from, to) = whole_day(EARLIER_DAY);
    let snapshot = answer(&conn, from, to);

    assert_eq!(snapshot.summary.session_count, 1);
    assert_eq!(snapshot.summary.total_foreground_ms, 600_000);
    assert_eq!(snapshot.summary.total_idle_ms, 0);
    assert_eq!(snapshot.daily_trend.len(), 1);
    assert_eq!(snapshot.daily_trend[0].sessions, 1);
    assert_eq!(snapshot.top_apps[0].foreground_ms, 600_000);

    let recent = &snapshot.recent_sessions[0];
    assert_eq!(recent.id, "session-old");
    assert_eq!(recent.tracked_app_id, "app-code");
    assert_eq!(recent.device_name, "Test Device");
    assert_eq!(recent.platform, "windows");
    assert_eq!(recent.window_title.as_deref(), Some("Stored window"));
    assert_eq!(recent.foreground_ms, 600_000);
}

#[test]
fn a_day_with_compact_spans_is_read_from_the_spans_only() {
    let conn = setup_db();
    store_app(
        &conn,
        &tracked_app("app-code", "Code.exe", "c:\\apps\\code\\code.exe"),
    );
    // The same wall clock reached the store twice: as a session, before the
    // tracker wrote spans, and as the span that replaced it.
    store_session(
        &conn,
        "session-day",
        "pc",
        "app-code",
        (at(DAY, 10, 0), at(DAY, 10, 10)),
        (600_000, 0),
    );
    store_day(
        &conn,
        "pc",
        DAY,
        json!({ "a": ["app-code"], "t": [], "s": [[36_000, 600, 0, -1, 0]] }),
    );

    let (from, to) = whole_day(DAY);
    let snapshot = answer(&conn, from, to);

    assert_eq!(snapshot.summary.total_foreground_ms, 600_000);
    assert_eq!(snapshot.summary.session_count, 1);
    assert_eq!(snapshot.recent_sessions.len(), 1);
    assert_ne!(snapshot.recent_sessions[0].id, "session-day");
}

#[test]
fn a_session_is_prorated_at_the_period_edge() {
    let conn = setup_db();
    store_app(
        &conn,
        &tracked_app("app-code", "Code.exe", "c:\\apps\\code\\code.exe"),
    );
    store_session(
        &conn,
        "session-hour",
        "pc",
        "app-code",
        (at(DAY, 10, 0), at(DAY, 11, 0)),
        (3_600_000, 0),
    );

    // Half of the recorded hour lies inside the half-hour period.
    let snapshot = answer(&conn, at(DAY, 10, 0), at(DAY, 10, 30));

    assert_eq!(snapshot.summary.total_foreground_ms, 1_800_000);
    assert_eq!(snapshot.summary.total_runtime_ms, 1_800_000);
    assert_eq!(snapshot.recent_sessions[0].foreground_ms, 1_800_000);
    assert_eq!(
        snapshot.recent_sessions[0].ended_at.as_deref(),
        Some("2026-05-04T10:30:00.000Z")
    );
}

#[test]
fn events_are_counted_inside_the_period_only() {
    let conn = setup_db();
    store_app(
        &conn,
        &tracked_app("app-code", "Code.exe", "c:\\apps\\code\\code.exe"),
    );
    store_event(&conn, "event-inside", "app-code", at(DAY, 10, 0));
    store_event(&conn, "event-outside", "app-code", at(EARLIER_DAY, 10, 0));

    let (from, to) = whole_day(DAY);
    let snapshot = answer(&conn, from, to);

    assert_eq!(snapshot.summary.event_count, 1);
    // An event is not time: it never adds to the totals.
    assert_eq!(snapshot.summary.total_runtime_ms, 0);
}

#[test]
fn the_trailing_day_window_still_reads_stored_sessions() {
    let conn = setup_db();
    let mut app = tracked_app("app-demo", "demo.exe", "c:\\apps\\demo\\demo.exe");
    app.display_name = None;
    store_app(&conn, &app);
    let today = Utc::now().date_naive().format("%Y-%m-%d").to_string();
    store_session(
        &conn,
        "session-today",
        "pc",
        "app-demo",
        (at(&today, 10, 0), at(&today, 10, 30)),
        (1_200_000, 300_000),
    );

    let snapshot = super::super::load_usage_analytics(&conn, 3, 10, 24, None)
        .expect("the trailing window answers");

    assert_eq!(snapshot.summary.session_count, 1);
    assert_eq!(snapshot.summary.total_foreground_ms, 1_200_000);
    assert_eq!(snapshot.summary.total_idle_ms, 300_000);
    assert_eq!(snapshot.summary.total_runtime_ms, 1_500_000);
    assert_eq!(snapshot.daily_trend.len(), 3);
    assert_eq!(snapshot.daily_trend.last().expect("three days").sessions, 1);
    assert_eq!(snapshot.recent_sessions[0].id, "session-today");
    assert_eq!(snapshot.recent_sessions[0].display_name, "demo.exe");
    assert_eq!(snapshot.top_apps[0].foreground_ms, 1_200_000);
    assert_eq!(snapshot.hourly_heatmap[0].foreground_ms, 1_200_000);
}
