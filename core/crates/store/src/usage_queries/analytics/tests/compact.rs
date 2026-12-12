//! What the answer reports when the period is covered by compact spans.

use super::*;
use serde_json::json;

#[test]
fn compact_spans_answer_every_field_of_the_snapshot() {
    let conn = setup_db();
    let mut code = tracked_app("app-code", "Code.exe", "c:\\apps\\code\\code.exe");
    code.display_name = Some("Visual Studio Code".to_string());
    store_app(&conn, &code);
    store_day(
        &conn,
        "pc",
        DAY,
        json!({
            "a": ["app-code"],
            "t": ["main.rs - Visual Studio Code"],
            "s": [[36_000, 600, 0, 0, 0], [36_600, 300, 0, -1, 1], [36_900, 1_200, 0, 0, 0]]
        }),
    );

    let (from, to) = whole_day(DAY);
    let snapshot = answer(&conn, from, to);

    assert_eq!(snapshot.summary.tracked_app_count, 1);
    assert_eq!(snapshot.summary.session_count, 1);
    assert_eq!(snapshot.summary.event_count, 0);
    assert_eq!(snapshot.summary.total_foreground_ms, 1_800_000);
    assert_eq!(snapshot.summary.total_idle_ms, 300_000);
    assert_eq!(snapshot.summary.total_runtime_ms, 2_100_000);
    assert_eq!(
        snapshot.summary.first_recorded_at.as_deref(),
        Some("2026-05-04T10:00:00.000Z")
    );
    assert_eq!(
        snapshot.summary.last_recorded_at.as_deref(),
        Some("2026-05-04T10:35:00.000Z")
    );

    assert_eq!(snapshot.daily_trend.len(), 1);
    let day = &snapshot.daily_trend[0];
    assert_eq!(day.date, DAY);
    assert_eq!(day.foreground_ms, 1_800_000);
    assert_eq!(day.idle_ms, 300_000);
    assert_eq!(day.sessions, 1);

    assert_eq!(snapshot.hourly_heatmap.len(), 1);
    let cell = &snapshot.hourly_heatmap[0];
    assert_eq!((cell.weekday, cell.hour), (1, 10));
    assert_eq!(cell.foreground_ms, 1_800_000);

    assert_eq!(snapshot.top_apps.len(), 1);
    let top = &snapshot.top_apps[0];
    assert_eq!(top.id, "app-code");
    assert_eq!(top.display_name, "Visual Studio Code");
    assert_eq!(top.process_name, "Code.exe");
    assert_eq!(top.normalized_path, "c:\\apps\\code\\code.exe");
    assert_eq!(top.foreground_ms, 1_800_000);
    assert_eq!(top.idle_ms, 300_000);
    assert_eq!(top.sessions, 1);
    assert_eq!(
        top.last_seen_at.as_deref(),
        Some("2026-05-04T10:35:00.000Z")
    );

    assert_eq!(snapshot.recent_sessions.len(), 1);
    let recent = &snapshot.recent_sessions[0];
    assert_eq!(recent.tracked_app_id, "app-code");
    assert_eq!(recent.display_name, "Visual Studio Code");
    assert_eq!(recent.device_name, "pc");
    assert_eq!(recent.platform, "windows");
    assert_eq!(recent.started_at, "2026-05-04T10:00:00.000Z");
    assert_eq!(recent.ended_at.as_deref(), Some("2026-05-04T10:35:00.000Z"));
    assert_eq!(recent.foreground_ms, 1_800_000);
    assert_eq!(recent.idle_ms, 300_000);
    assert_eq!(recent.runtime_ms, 2_100_000);
    assert_eq!(
        recent.window_title.as_deref(),
        Some("main.rs - Visual Studio Code")
    );
}

#[test]
fn idle_time_is_counted_apart_and_ranks_below_active_time() {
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
        "pc",
        DAY,
        json!({
            "a": ["app-code", "app-notes"],
            "t": [],
            "s": [[0, 600, 0, -1, 0], [600, 3_000, 0, -1, 1], [3_600, 700, 1, -1, 0]]
        }),
    );

    let (from, to) = whole_day(DAY);
    let snapshot = answer(&conn, from, to);

    assert_eq!(snapshot.summary.total_foreground_ms, 1_300_000);
    assert_eq!(snapshot.summary.total_idle_ms, 3_000_000);
    assert_eq!(snapshot.summary.total_runtime_ms, 4_300_000);

    let notes = &snapshot.top_apps[0];
    assert_eq!(notes.process_name, "Notes.exe");
    assert_eq!(notes.foreground_ms, 700_000);
    assert_eq!(notes.idle_ms, 0);

    // Code held the foreground longer, but most of it was a walked-away window.
    let code = &snapshot.top_apps[1];
    assert_eq!(code.process_name, "Code.exe");
    assert_eq!(code.foreground_ms, 600_000);
    assert_eq!(code.idle_ms, 3_000_000);
}

#[test]
fn a_gap_between_spans_opens_a_new_session() {
    let conn = setup_db();
    store_app(
        &conn,
        &tracked_app("app-code", "Code.exe", "c:\\apps\\code\\code.exe"),
    );
    store_day(
        &conn,
        "pc",
        DAY,
        json!({ "a": ["app-code"], "t": [], "s": [[0, 60, 0, -1, 0], [120, 60, 0, -1, 0]] }),
    );

    let (from, to) = whole_day(DAY);
    let snapshot = answer(&conn, from, to);

    assert_eq!(snapshot.summary.session_count, 2);
    assert_eq!(snapshot.summary.total_foreground_ms, 120_000);
    assert_eq!(snapshot.daily_trend[0].sessions, 2);
    assert_eq!(snapshot.top_apps[0].sessions, 2);

    assert_eq!(snapshot.recent_sessions.len(), 2);
    assert_eq!(
        snapshot.recent_sessions[0].started_at,
        "2026-05-04T00:02:00.000Z"
    );
    assert_eq!(snapshot.recent_sessions[0].foreground_ms, 60_000);
    assert_eq!(
        snapshot.recent_sessions[1].started_at,
        "2026-05-04T00:00:00.000Z"
    );
}

#[test]
fn a_private_span_keeps_its_time_and_loses_its_title() {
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
        "pc",
        DAY,
        json!({
            "a": ["app-code", "app-notes"],
            "t": ["Private document"],
            "s": [
                [0, 600, 0, 0, 2],
                [600, 600, 0, -1, 0],
                [1_200, 60, 1, 0, 0]
            ]
        }),
    );

    let (from, to) = whole_day(DAY);
    let snapshot = answer(&conn, from, to);

    let private = snapshot
        .recent_sessions
        .iter()
        .find(|row| row.tracked_app_id == "app-code")
        .expect("the private app is reported");
    assert_eq!(private.foreground_ms, 1_200_000);
    assert_eq!(private.window_title, None);

    let open = snapshot
        .recent_sessions
        .iter()
        .find(|row| row.tracked_app_id == "app-notes")
        .expect("the named app is reported");
    assert_eq!(open.window_title.as_deref(), Some("Private document"));
}
