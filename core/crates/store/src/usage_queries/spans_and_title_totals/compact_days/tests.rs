//! Which stored sessions `LEGACY_SESSIONS_ONLY` gives to the compact record,
//! and which ones it keeps: the days no compact row covers, plus the sessions
//! that closed before a device's compact history began.

use super::LEGACY_SESSIONS_ONLY;
use domain::types::{UsageDay, UsageSession};
use rusqlite::{params, Connection};
use serde_json::{json, Value};

/// The UTC day a device's compact history begins on. Coverage starts at noon.
const FIRST_DAY: &str = "2026-05-04";
/// The day after it: covered, but not the day coverage begins on.
const SECOND_DAY: &str = "2026-05-05";
/// Two days after it: no compact row at all.
const THIRD_DAY: &str = "2026-05-06";
/// The day before any compact row: stored sessions only.
const DAY_BEFORE: &str = "2026-05-03";

fn usage_db() -> Connection {
    let connection = Connection::open_in_memory().expect("in-memory database opens");
    crate::open::init_schema(&connection).expect("schema initializes");
    connection
}

/// One compact day row. A span is `[start, duration, app index, title index,
/// flags]`, its start an offset from that day's midnight.
fn store_day(connection: &Connection, device: &str, day: &str, spans: Value) {
    crate::usage::upsert_usage_day(
        connection,
        &UsageDay {
            id: format!("usage-day:{device}:{day}"),
            device_id: device.to_string(),
            day: day.to_string(),
            payload_json: json!({ "a": ["code", "browser"], "t": [], "s": spans }),
            updated_at: format!("{day}T00:00:00.000Z"),
        },
    )
    .expect("usage day is stored");
}

/// A day row whose payload is not JSON at all. `upsert_usage_day` serializes a
/// value, so a payload that never was one needs the raw insert.
fn store_broken_day(connection: &Connection, device: &str, day: &str, payload: &str) {
    connection
        .execute(
            "INSERT INTO usage_days (id, device_id, day, payload_json, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                format!("usage-day:{device}:{day}"),
                device,
                day,
                payload,
                format!("{day}T00:00:00.000Z")
            ],
        )
        .expect("broken usage day is stored");
}

/// A session the tracker never closed: where it stopped is unknown.
fn store_open_session(connection: &Connection, id: &str, device: &str, started_at: &str) {
    store_session(connection, id, device, started_at, None);
}

/// A closed session, the shape every stored session had before compact days.
fn store_closed_session(
    connection: &Connection,
    id: &str,
    device: &str,
    started_at: &str,
    ended_at: &str,
) {
    store_session(connection, id, device, started_at, Some(ended_at));
}

fn store_session(
    connection: &Connection,
    id: &str,
    device: &str,
    started_at: &str,
    ended_at: Option<&str>,
) {
    crate::usage::upsert_usage_session(
        connection,
        &UsageSession {
            id: id.to_string(),
            tracked_app_id: "code".to_string(),
            device_id: device.to_string(),
            device_name: "Test Device".to_string(),
            platform: "windows".to_string(),
            started_at: started_at.to_string(),
            ended_at: ended_at.map(str::to_string),
            runtime_ms: 600_000,
            foreground_ms: 600_000,
            idle_ms: 0,
            window_title: Some("Stored window".to_string()),
            process_name: "Code.exe".to_string(),
            exe_path: "C:\\Apps\\Code.exe".to_string(),
            pid_start: Some(1),
            pid_end: Some(1),
            meta_json: json!({}),
        },
    )
    .expect("session is stored");
}

/// An instant of `day` in the shape the trackers store.
fn at(day: &str, hour: u32, minute: u32, second: u32) -> String {
    format!("{day}T{hour:02}:{minute:02}:{second:02}.000Z")
}

/// The ids the rule keeps, oldest first.
fn kept(connection: &Connection) -> Vec<String> {
    let mut statement = connection
        .prepare(&format!(
            "SELECT id FROM usage_sessions WHERE {LEGACY_SESSIONS_ONLY}
             ORDER BY started_at ASC, id ASC"
        ))
        .expect("the rule prepares");
    statement
        .query_map([], |row| row.get::<_, String>(0))
        .expect("the rule runs")
        .collect::<Result<Vec<_>, _>>()
        .expect("kept ids read")
}

/// The device most tests use: compact coverage begins at noon of
/// [`FIRST_DAY`], and [`SECOND_DAY`] is covered from 09:00.
fn covered_device(connection: &Connection) {
    store_day(
        connection,
        "pc",
        FIRST_DAY,
        json!([[43_200, 600, 0, -1, 0], [44_100, 300, 1, -1, 0]]),
    );
    store_day(
        connection,
        "pc",
        SECOND_DAY,
        json!([[32_400, 600, 0, -1, 0]]),
    );
}

#[test]
fn a_device_without_compact_days_keeps_every_session() {
    let connection = usage_db();
    store_closed_session(
        &connection,
        "session-morning",
        "pc",
        &at(DAY_BEFORE, 10, 0, 0),
        &at(DAY_BEFORE, 10, 10, 0),
    );
    store_open_session(
        &connection,
        "session-still-open",
        "pc",
        &at(DAY_BEFORE, 11, 0, 0),
    );

    assert_eq!(kept(&connection), ["session-morning", "session-still-open"]);
}

#[test]
fn a_covered_day_hides_the_same_wall_clock_stored_twice() {
    let connection = usage_db();
    covered_device(&connection);
    // The hour the day's spans already hold, written before spans existed.
    store_closed_session(
        &connection,
        "session-duplicate",
        "pc",
        &at(FIRST_DAY, 12, 0, 0),
        &at(FIRST_DAY, 12, 10, 0),
    );

    assert!(kept(&connection).is_empty());
}

#[test]
fn a_session_that_closed_before_the_first_interval_stays() {
    let connection = usage_db();
    covered_device(&connection);
    store_closed_session(
        &connection,
        "session-morning",
        "pc",
        &at(FIRST_DAY, 9, 0, 0),
        &at(FIRST_DAY, 10, 0, 0),
    );
    store_closed_session(
        &connection,
        "session-afternoon",
        "pc",
        &at(FIRST_DAY, 13, 0, 0),
        &at(FIRST_DAY, 13, 30, 0),
    );

    assert_eq!(kept(&connection), ["session-morning"]);
}

#[test]
fn a_session_ending_exactly_at_the_boundary_has_no_overlap() {
    let connection = usage_db();
    covered_device(&connection);
    // Both ends are exclusive. Even a millisecond past noon overlaps.
    store_closed_session(
        &connection,
        "session-last-second-earlier",
        "pc",
        &at(FIRST_DAY, 11, 50, 0),
        &at(FIRST_DAY, 11, 59, 59),
    );
    store_closed_session(
        &connection,
        "session-until-noon",
        "pc",
        &at(FIRST_DAY, 11, 50, 0),
        &at(FIRST_DAY, 12, 0, 0),
    );
    store_closed_session(
        &connection,
        "session-past-noon",
        "pc",
        &at(FIRST_DAY, 11, 50, 0),
        &format!("{FIRST_DAY}T12:00:00.001Z"),
    );

    assert_eq!(
        kept(&connection),
        ["session-last-second-earlier", "session-until-noon"]
    );
}

#[test]
fn a_session_that_runs_into_the_first_interval_is_hidden() {
    let connection = usage_db();
    covered_device(&connection);
    // Half of the session lies before noon and half of it inside the spans, so
    // the overlapping hour belongs to the compact record.
    store_closed_session(
        &connection,
        "session-overlap",
        "pc",
        &at(FIRST_DAY, 11, 30, 0),
        &at(FIRST_DAY, 12, 30, 0),
    );

    assert!(kept(&connection).is_empty());
}

#[test]
fn an_open_session_on_the_first_covered_day_is_hidden() {
    let connection = usage_db();
    covered_device(&connection);
    // Nothing closed it, so where it stopped is unknown: the day is the
    // compact record's.
    store_open_session(&connection, "session-open", "pc", &at(FIRST_DAY, 9, 0, 0));

    assert!(kept(&connection).is_empty());
}

#[test]
fn a_morning_on_a_later_covered_day_is_hidden() {
    let connection = usage_db();
    covered_device(&connection);
    // The second day's spans start at 09:00, but the exception belongs to the
    // day coverage began on, so this one is still the compact record's.
    store_closed_session(
        &connection,
        "session-later-morning",
        "pc",
        &at(SECOND_DAY, 8, 0, 0),
        &at(SECOND_DAY, 8, 30, 0),
    );

    assert!(kept(&connection).is_empty());
}

#[test]
fn a_session_crossing_midnight_into_the_first_covered_day_stays() {
    let connection = usage_db();
    covered_device(&connection);
    // The night before coverage is stored sessions only: no compact row covers
    // it, and the part after midnight ends before the day's first interval.
    store_closed_session(
        &connection,
        "session-midnight",
        "pc",
        &at(DAY_BEFORE, 23, 0, 0),
        &at(FIRST_DAY, 0, 30, 0),
    );

    assert_eq!(kept(&connection), ["session-midnight"]);
}

#[test]
fn a_session_crossing_midnight_out_of_a_covered_day_is_hidden() {
    let connection = usage_db();
    covered_device(&connection);
    // The day it ended on reports no compact row of its own, but the session
    // starts inside a covered one, so counting it would count that evening
    // twice.
    store_closed_session(
        &connection,
        "session-into-uncovered-day",
        "pc",
        &at(FIRST_DAY, 23, 0, 0),
        &at(THIRD_DAY, 1, 0, 0),
    );

    assert!(kept(&connection).is_empty());
}

#[test]
fn the_rule_is_read_per_device() {
    let connection = usage_db();
    covered_device(&connection);
    // Same instant, same afternoon, another device: its calendar has no compact
    // row, and this device's coverage says nothing about it.
    store_closed_session(
        &connection,
        "session-other-device",
        "laptop",
        &at(FIRST_DAY, 12, 0, 0),
        &at(FIRST_DAY, 12, 10, 0),
    );
    store_closed_session(
        &connection,
        "session-covered-device",
        "pc",
        &at(FIRST_DAY, 12, 0, 0),
        &at(FIRST_DAY, 12, 10, 0),
    );

    assert_eq!(kept(&connection), ["session-other-device"]);
}

#[test]
fn a_first_day_without_a_readable_interval_cannot_open_coverage() {
    let connection = usage_db();
    // The earliest row carries no interval, so coverage cannot open there, and
    // the morning of the first day that does read stays the compact record's
    // too: the boundary is never guessed from a payload that has none.
    store_day(&connection, "pc", DAY_BEFORE, json!([]));
    store_day(
        &connection,
        "pc",
        FIRST_DAY,
        json!([[43_200, 600, 0, -1, 0]]),
    );
    store_closed_session(
        &connection,
        "session-morning-after-empty-day",
        "pc",
        &at(FIRST_DAY, 9, 0, 0),
        &at(FIRST_DAY, 10, 0, 0),
    );

    assert!(kept(&connection).is_empty());
}

#[test]
fn a_payload_that_is_not_json_hides_its_sessions_instead_of_failing() {
    let connection = usage_db();
    store_broken_day(&connection, "pc", FIRST_DAY, "not json at all");
    store_closed_session(
        &connection,
        "session-broken-day",
        "pc",
        &at(FIRST_DAY, 10, 0, 0),
        &at(FIRST_DAY, 10, 10, 0),
    );

    assert!(kept(&connection).is_empty());
}

#[test]
fn the_rule_reaches_compact_days_through_the_index_only() {
    let connection = usage_db();
    covered_device(&connection);
    let mut statement = connection
        .prepare(&format!(
            "EXPLAIN QUERY PLAN
             SELECT id FROM usage_sessions WHERE {LEGACY_SESSIONS_ONLY}"
        ))
        .expect("the plan prepares");
    let steps = statement
        .query_map([], |row| row.get::<_, String>(3))
        .expect("the plan runs")
        .collect::<Result<Vec<_>, _>>()
        .expect("plan steps read");

    let compact: Vec<&String> = steps
        .iter()
        .filter(|step| step.contains("usage_days"))
        .collect();
    assert_eq!(compact.len(), 3, "one lookup per question: {steps:?}");
    for step in compact {
        assert!(
            step.starts_with("SEARCH"),
            "a compact day is read by index, never scanned per session: {step}"
        );
    }
    for step in steps.iter().filter(|step| step.starts_with("SCAN")) {
        assert!(
            step.contains("usage_sessions"),
            "the session table is the only table scanned: {step}"
        );
    }
}
