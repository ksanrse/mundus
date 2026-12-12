//! Fixtures for the analytics tests: one in-memory database, compact days and
//! stored sessions built the way the trackers wrote them.

use chrono::NaiveDate;
use domain::types::{TrackedApp, UsageAnalyticsSnapshot, UsageDay, UsageSession};
use rusqlite::Connection;
use serde_json::Value;

/// The UTC day every compact fixture is written under: a Monday.
pub(super) const DAY: &str = "2026-05-04";
/// The UTC day before it, used where two days have to differ.
pub(super) const EARLIER_DAY: &str = "2026-05-03";

pub(super) fn setup_db() -> Connection {
    let connection = Connection::open_in_memory().expect("in-memory database opens");
    connection
        .execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             PRAGMA foreign_keys = ON;
             PRAGMA busy_timeout = 5000;",
        )
        .expect("pragmas apply");
    crate::open::init_schema(&connection).expect("schema initializes");
    connection
}

/// Start of a UTC day, in unix milliseconds.
pub(super) fn day_start(day: &str) -> i64 {
    NaiveDate::parse_from_str(day, "%Y-%m-%d")
        .expect("fixture day parses")
        .and_hms_opt(0, 0, 0)
        .expect("midnight exists")
        .and_utc()
        .timestamp_millis()
}

/// The whole UTC day `day` as a half-open period.
pub(super) fn whole_day(day: &str) -> (i64, i64) {
    let start = day_start(day);
    (start, start + super::window::MS_PER_DAY)
}

/// An instant inside a UTC day.
pub(super) fn at(day: &str, hour: u32, minute: u32) -> i64 {
    day_start(day) + i64::from(hour) * 3_600_000 + i64::from(minute) * 60_000
}

pub(super) fn tracked_app(id: &str, process: &str, path: &str) -> TrackedApp {
    TrackedApp {
        id: id.to_string(),
        platform: "windows".to_string(),
        exe_path: path.to_string(),
        normalized_exe_path: path.to_lowercase(),
        process_name: process.to_string(),
        display_name: None,
        publisher: None,
        icon_ref: None,
        first_seen_at: "2026-01-01T00:00:00.000Z".to_string(),
        last_seen_at: "2026-01-01T00:00:00.000Z".to_string(),
    }
}

pub(super) fn store_app(conn: &Connection, app: &TrackedApp) {
    crate::usage::upsert_tracked_app(conn, app).expect("tracked app is stored");
}

/// Stores one compact day row: `a` app ids, `t` titles, `s` spans.
pub(super) fn store_day(conn: &Connection, device: &str, day: &str, payload: Value) {
    crate::usage::upsert_usage_day(
        conn,
        &UsageDay {
            id: format!("usage-day:{device}:{day}"),
            device_id: device.to_string(),
            day: day.to_string(),
            payload_json: payload,
            updated_at: "2026-05-04T00:00:00.000Z".to_string(),
        },
    )
    .expect("usage day is stored");
}

pub(super) fn store_session(
    conn: &Connection,
    id: &str,
    device: &str,
    app_id: &str,
    (start_ms, end_ms): (i64, i64),
    (foreground_ms, idle_ms): (i64, i64),
) {
    let instant = super::window::iso_timestamp;
    crate::usage::upsert_usage_session(
        conn,
        &UsageSession {
            id: id.to_string(),
            tracked_app_id: app_id.to_string(),
            device_id: device.to_string(),
            device_name: "Test Device".to_string(),
            platform: "windows".to_string(),
            started_at: instant(start_ms),
            ended_at: Some(instant(end_ms)),
            runtime_ms: foreground_ms + idle_ms,
            foreground_ms,
            idle_ms,
            window_title: Some("Stored window".to_string()),
            process_name: "demo.exe".to_string(),
            exe_path: "C:\\Apps\\Demo\\demo.exe".to_string(),
            pid_start: Some(1),
            pid_end: Some(1),
            meta_json: serde_json::json!({}),
        },
    )
    .expect("session is stored");
}

/// Stores one session the tracker never closed: it recorded time against the
/// instant it started, and carries no end.
pub(super) fn store_open_session(
    conn: &Connection,
    id: &str,
    device: &str,
    app_id: &str,
    started_ms: i64,
    (foreground_ms, idle_ms): (i64, i64),
) {
    let instant = super::window::iso_timestamp;
    crate::usage::upsert_usage_session(
        conn,
        &UsageSession {
            id: id.to_string(),
            tracked_app_id: app_id.to_string(),
            device_id: device.to_string(),
            device_name: "Test Device".to_string(),
            platform: "windows".to_string(),
            started_at: instant(started_ms),
            ended_at: None,
            runtime_ms: foreground_ms + idle_ms,
            foreground_ms,
            idle_ms,
            window_title: None,
            process_name: "demo.exe".to_string(),
            exe_path: "C:\\Apps\\Demo\\demo.exe".to_string(),
            pid_start: Some(1),
            pid_end: None,
            meta_json: serde_json::json!({}),
        },
    )
    .expect("open session is stored");
}

pub(super) fn store_event(conn: &Connection, id: &str, app_id: &str, occurred_ms: i64) {
    crate::usage::upsert_usage_event(
        conn,
        &domain::types::UsageEvent {
            id: id.to_string(),
            tracked_app_id: app_id.to_string(),
            usage_session_id: None,
            device_id: "pc".to_string(),
            device_name: "Test Device".to_string(),
            platform: "windows".to_string(),
            occurred_at: super::window::iso_timestamp(occurred_ms),
            kind: "foreground".to_string(),
            window_title: None,
            process_name: "demo.exe".to_string(),
            exe_path: "C:\\Apps\\Demo\\demo.exe".to_string(),
            pid: Some(1),
            is_foreground: true,
            is_idle: false,
            meta_json: serde_json::json!({}),
        },
    )
    .expect("event is stored");
}

/// One answer over an exact period.
pub(super) fn answer(conn: &Connection, from_ms: i64, to_ms: i64) -> UsageAnalyticsSnapshot {
    super::load_usage_analytics_between(conn, from_ms, to_ms, 10, 24, None)
        .expect("analytics answers")
}

mod boundaries;
mod compact;
mod legacy_history;
mod spans_edges;
