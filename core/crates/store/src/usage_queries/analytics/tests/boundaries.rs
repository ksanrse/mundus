//! Where one stretch of time sits inside the buckets a report groups by: the
//! UTC hour, the UTC day, and the end of the period. A stretch owes each bucket
//! the part of its own length that falls there, and the buckets never lose or
//! invent a millisecond against the total.

use super::*;
use serde_json::json;

/// Every heatmap cell as `((weekday, hour), active_ms)`, in report order.
fn heatmap(snapshot: &UsageAnalyticsSnapshot) -> Vec<((i64, i64), i64)> {
    snapshot
        .hourly_heatmap
        .iter()
        .map(|cell| ((cell.weekday, cell.hour), cell.foreground_ms))
        .collect()
}

fn heatmap_total(snapshot: &UsageAnalyticsSnapshot) -> i64 {
    snapshot
        .hourly_heatmap
        .iter()
        .map(|cell| cell.foreground_ms)
        .sum()
}

/// The one application these cases track.
fn code_app(conn: &Connection) {
    store_app(
        conn,
        &tracked_app("app-code", "Code.exe", "c:\\\\apps\\\\code\\\\code.exe"),
    );
}

/// The two whole UTC days the midnight cases need.
fn two_days() -> (i64, i64) {
    (
        day_start(EARLIER_DAY),
        day_start(DAY) + super::super::window::MS_PER_DAY,
    )
}

#[test]
fn a_compact_span_owes_each_hour_it_crossed_its_own_part() {
    let conn = setup_db();
    code_app(&conn);
    // One focused stretch from 10:00 to 12:00, so two whole hours.
    store_day(
        &conn,
        "pc",
        DAY,
        json!({ "a": ["app-code"], "t": [], "s": [[36_000, 7_200, 0, -1, 0]] }),
    );

    let (from, to) = whole_day(DAY);
    let snapshot = answer(&conn, from, to);

    assert_eq!(
        heatmap(&snapshot),
        vec![((1, 10), 3_600_000), ((1, 11), 3_600_000)]
    );
    assert_eq!(
        heatmap_total(&snapshot),
        snapshot.summary.total_foreground_ms
    );
    // The stretch is still one session, however many hours it touched.
    assert_eq!(snapshot.summary.session_count, 1);
    assert_eq!(snapshot.daily_trend[0].foreground_ms, 7_200_000);
}

#[test]
fn idle_time_never_reaches_the_heatmap() {
    let conn = setup_db();
    code_app(&conn);
    // 09:55 to 10:55 with the person away for all of it.
    store_day(
        &conn,
        "pc",
        DAY,
        json!({ "a": ["app-code"], "t": [], "s": [[35_700, 3_600, 0, -1, 1]] }),
    );

    let (from, to) = whole_day(DAY);
    let snapshot = answer(&conn, from, to);

    assert_eq!(snapshot.summary.total_idle_ms, 3_600_000);
    assert_eq!(snapshot.summary.total_foreground_ms, 0);
    assert_eq!(snapshot.summary.session_count, 1);
    assert!(snapshot.hourly_heatmap.is_empty());
    for day in &snapshot.daily_trend {
        assert_eq!(day.foreground_ms, 0);
    }
    assert_eq!(snapshot.daily_trend[0].idle_ms, 3_600_000);
}

#[test]
fn a_compact_span_is_split_at_the_millisecond() {
    let conn = setup_db();
    code_app(&conn);
    // 10:30:00 to 11:00:30, read from 10:45:00.500.
    store_day(
        &conn,
        "pc",
        DAY,
        json!({ "a": ["app-code"], "t": [], "s": [[37_800, 1_830, 0, -1, 0]] }),
    );

    let snapshot = answer(&conn, at(DAY, 10, 45) + 500, at(DAY, 11, 30));

    assert_eq!(snapshot.summary.total_foreground_ms, 929_500);
    assert_eq!(
        heatmap(&snapshot),
        vec![((1, 10), 899_500), ((1, 11), 30_000)]
    );
    assert_eq!(snapshot.summary.session_count, 1);
}

#[test]
fn a_session_that_crosses_midnight_is_split_over_both_days_and_hours() {
    let conn = setup_db();
    code_app(&conn);
    store_session(
        &conn,
        "session-midnight",
        "pc",
        "app-code",
        (at(EARLIER_DAY, 23, 30), at(DAY, 0, 30)),
        (3_600_000, 0),
    );

    let (from, to) = two_days();
    let snapshot = answer(&conn, from, to);

    assert_eq!(snapshot.summary.session_count, 1);
    assert_eq!(snapshot.summary.total_foreground_ms, 3_600_000);
    assert_eq!(
        heatmap(&snapshot),
        vec![((0, 23), 1_800_000), ((1, 0), 1_800_000)]
    );

    let days = &snapshot.daily_trend;
    assert_eq!(days.len(), 2);
    assert_eq!(days[0].date, EARLIER_DAY);
    assert_eq!(days[0].foreground_ms, 1_800_000);
    assert_eq!(days[1].date, DAY);
    assert_eq!(days[1].foreground_ms, 1_800_000);

    // Midnight splits the time, not the session: it stays one, counted once.
    assert_eq!(days.iter().map(|day| day.sessions).sum::<i64>(), 1);
    assert_eq!(snapshot.recent_sessions.len(), 1);
    assert_eq!(
        snapshot.recent_sessions[0].started_at,
        "2026-05-03T23:30:00.000Z"
    );
}

#[test]
fn a_split_session_keeps_its_sums_through_rounding() {
    let conn = setup_db();
    code_app(&conn);
    // Four equal hours over two days, with totals no boundary divides evenly.
    store_session(
        &conn,
        "session-odd",
        "pc",
        "app-code",
        (at(EARLIER_DAY, 22, 0), at(DAY, 2, 0)),
        (3_600_001, 3),
    );

    let (from, to) = two_days();
    let snapshot = answer(&conn, from, to);

    assert_eq!(snapshot.summary.total_foreground_ms, 3_600_001);
    assert_eq!(snapshot.summary.total_idle_ms, 3);
    assert_eq!(snapshot.summary.session_count, 1);

    assert_eq!(
        heatmap(&snapshot),
        vec![
            ((0, 22), 900_000),
            ((0, 23), 900_000),
            ((1, 0), 900_000),
            ((1, 1), 900_001),
        ]
    );
    assert_eq!(heatmap_total(&snapshot), 3_600_001);

    let days = &snapshot.daily_trend;
    assert_eq!(days[0].foreground_ms, 1_800_000);
    assert_eq!(days[1].foreground_ms, 1_800_001);
    assert_eq!(
        days.iter().map(|day| day.foreground_ms).sum::<i64>(),
        snapshot.summary.total_foreground_ms
    );
    // Idle time is split by the same rule and totals the same three ms.
    assert_eq!(days[0].idle_ms, 1);
    assert_eq!(days[1].idle_ms, 2);
    assert_eq!(
        days.iter().map(|day| day.idle_ms).sum::<i64>(),
        snapshot.summary.total_idle_ms
    );
}

#[test]
fn a_session_ending_after_the_period_is_found_by_its_overlap() {
    let conn = setup_db();
    code_app(&conn);
    // Six days long, ending far outside the period: the day it ended on says
    // nothing about whether it ran inside.
    store_session(
        &conn,
        "session-long",
        "pc",
        "app-code",
        (at(EARLIER_DAY, 22, 0), at("2026-05-10", 2, 0)),
        (532_800_000, 0),
    );

    let (from, to) = two_days();
    let snapshot = answer(&conn, from, to);

    // The period holds 26 hours of the row, and keeps the same share of it.
    assert_eq!(snapshot.summary.total_foreground_ms, 93_600_000);
    assert_eq!(snapshot.summary.session_count, 1);
    assert_eq!(snapshot.recent_sessions.len(), 1);
    assert_eq!(
        snapshot.recent_sessions[0].ended_at.as_deref(),
        Some("2026-05-05T00:00:00.000Z")
    );

    let days = &snapshot.daily_trend;
    assert_eq!(days[0].foreground_ms, 7_200_000);
    assert_eq!(days[1].foreground_ms, 86_400_000);
    assert_eq!(heatmap_total(&snapshot), 93_600_000);
    assert_eq!(snapshot.hourly_heatmap.len(), 26);
}

#[test]
fn a_session_that_never_closed_keeps_the_time_recorded_against_it() {
    let conn = setup_db();
    code_app(&conn);
    // The tracker was killed before it wrote an end: the row is an instant that
    // still carries the time measured before it.
    store_open_session(
        &conn,
        "session-open",
        "pc",
        "app-code",
        at(DAY, 10, 20),
        (1_200_000, 300_000),
    );

    let (from, to) = whole_day(DAY);
    let snapshot = answer(&conn, from, to);

    assert_eq!(snapshot.summary.session_count, 1);
    assert_eq!(snapshot.summary.total_foreground_ms, 1_200_000);
    assert_eq!(snapshot.summary.total_idle_ms, 300_000);
    assert_eq!(heatmap(&snapshot), vec![((1, 10), 1_200_000)]);
    assert_eq!(snapshot.daily_trend[0].foreground_ms, 1_200_000);
    assert_eq!(snapshot.daily_trend[0].idle_ms, 300_000);
    assert_eq!(
        snapshot.recent_sessions[0].ended_at.as_deref(),
        Some("2026-05-04T10:20:00.000Z")
    );
}

#[test]
fn a_session_is_cut_at_the_end_of_the_period() {
    let conn = setup_db();
    code_app(&conn);
    store_session(
        &conn,
        "session-cut",
        "pc",
        "app-code",
        (at(DAY, 9, 30), at(DAY, 11, 30)),
        (7_200_000, 0),
    );

    // Half the session lies before 10:30, and none of it after counts.
    let snapshot = answer(&conn, day_start(DAY), at(DAY, 10, 30));

    assert_eq!(snapshot.summary.total_foreground_ms, 3_600_000);
    assert_eq!(
        heatmap(&snapshot),
        vec![((1, 9), 1_800_000), ((1, 10), 1_800_000)]
    );
    assert_eq!(snapshot.daily_trend[0].foreground_ms, 3_600_000);
    assert_eq!(snapshot.summary.session_count, 1);
}
