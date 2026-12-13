use super::*;
use domain::types::UsageSpanWrite;
use rusqlite::{params, Connection};

fn usage_db() -> Connection {
    let conn = Connection::open_in_memory().expect("in-memory database opens");
    crate::open::init_schema(&conn).expect("schema initializes");
    conn
}

fn insert_app(conn: &Connection, id: &str, display_name: &str, process_name: &str, path: &str) {
    conn.execute(
        "INSERT INTO tracked_apps
            (id, platform, exe_path, normalized_exe_path, process_name, display_name,
             first_seen_at, last_seen_at)
         VALUES (?1, 'windows', ?2, ?3, ?4, ?5, '2026-01-01T00:00:00.000Z',
                 '2026-01-01T00:00:00.000Z')",
        params![
            id,
            path,
            path.replace('/', "\\").to_lowercase(),
            process_name,
            display_name
        ],
    )
    .expect("tracked app inserts");
}

fn insert_session(
    conn: &Connection,
    id: &str,
    app_id: &str,
    device: &str,
    started_at: &str,
    ms: i64,
) {
    conn.execute(
        "INSERT INTO usage_sessions
            (id, tracked_app_id, device_id, device_name, platform, started_at, ended_at,
             runtime_ms, foreground_ms, idle_ms, process_name, exe_path)
         VALUES (?1, ?2, ?3, ?3, 'windows', ?4, NULL, ?5, ?5, 0, '', '')",
        params![id, app_id, device, started_at, ms],
    )
    .expect("session inserts");
}

fn insert_span(conn: &Connection, device: &str, app_id: &str, from: &str, to: &str, flags: i64) {
    let start = chrono::DateTime::parse_from_rfc3339(from)
        .expect("span start parses")
        .timestamp();
    let end = chrono::DateTime::parse_from_rfc3339(to)
        .expect("span end parses")
        .timestamp();
    crate::usage_queries::upsert_usage_span(
        conn,
        &UsageSpanWrite {
            device_id: device.to_string(),
            started_at_unix: start,
            ended_at_unix: end,
            tracked_app_id: app_id.to_string(),
            window_title: Some("Chronicle".to_string()),
            flags,
            updated_at: "2026-01-05T12:00:00.000Z".to_string(),
        },
    )
    .expect("span upserts");
}

fn chronicle_binding() -> UsageTimeBinding {
    UsageTimeBinding {
        binding_id: "chronicle".to_string(),
        binding_name: "Chronicle".to_string(),
        match_type: "exe_path".to_string(),
        match_value: r"C:\Games\Chronicle.exe".to_string(),
    }
}

#[test]
fn compact_time_and_uncovered_sessions_add_up_without_double_counting() {
    let conn = usage_db();
    insert_app(
        &conn,
        "chronicle",
        "Chronicle",
        "Chronicle.exe",
        r"C:\Games\Chronicle.exe",
    );
    // Covered day: a session recorded the same wall clock before compact days,
    // so it must not be added again.
    insert_session(
        &conn,
        "s-covered",
        "chronicle",
        "device-a",
        "2026-01-05T10:00:00.000Z",
        1_800_000,
    );
    insert_span(
        &conn,
        "device-a",
        "chronicle",
        "2026-01-05T10:00:00Z",
        "2026-01-05T10:30:00Z",
        0,
    );
    insert_span(
        &conn,
        "device-a",
        "chronicle",
        "2026-01-05T11:00:00Z",
        "2026-01-05T11:10:00Z",
        1,
    );
    // No compact row for this device, so its old session still supplies the day.
    insert_session(
        &conn,
        "s-legacy",
        "chronicle",
        "device-old",
        "2026-01-04T08:00:00.000Z",
        600_000,
    );
    // Outside the requested range: it counts in the aggregate, not the daily list.
    insert_span(
        &conn,
        "device-a",
        "chronicle",
        "2026-01-06T12:00:00Z",
        "2026-01-06T12:02:00Z",
        0,
    );

    let summary = load_usage_summary(
        &conn,
        &[chronicle_binding()],
        Some("2026-01-04"),
        Some("2026-01-05"),
    )
    .expect("summary loads");

    assert_eq!(summary.aggregates.len(), 1);
    let aggregate = &summary.aggregates[0];
    assert_eq!(aggregate.binding_id, "chronicle");
    assert_eq!(
        aggregate.total_seconds, 2_520,
        "1800 active + 120 out of range + 600 legacy; idle and the covered session add nothing"
    );
    assert_eq!(
        aggregate.session_count, 3,
        "two compact intervals plus one uncovered session"
    );
    assert_eq!(
        aggregate.last_seen.as_deref(),
        Some("2026-01-06T12:02:00.000Z")
    );

    assert_eq!(
        summary.daily_totals,
        vec![
            UsageTimeDailyTotal {
                date: "2026-01-04".to_string(),
                seconds: 600,
            },
            UsageTimeDailyTotal {
                date: "2026-01-05".to_string(),
                seconds: 1_800,
            },
        ]
    );
    assert_eq!(summary.per_binding_totals.len(), 1);
    assert_eq!(summary.per_binding_totals[0].seconds, 2_400);
}

#[test]
fn bindings_that_match_no_tracked_app_report_nothing() {
    let conn = usage_db();
    insert_app(
        &conn,
        "chronicle",
        "Chronicle",
        "Chronicle.exe",
        r"C:\Games\Chronicle.exe",
    );
    insert_span(
        &conn,
        "device-a",
        "chronicle",
        "2026-01-05T10:00:00Z",
        "2026-01-05T10:30:00Z",
        0,
    );

    let other = UsageTimeBinding {
        binding_id: "other".to_string(),
        binding_name: "Other".to_string(),
        match_type: "exe_path".to_string(),
        match_value: r"C:\Games\Other.exe".to_string(),
    };
    let summary = load_usage_summary(&conn, &[other], Some("2026-01-05"), Some("2026-01-05"))
        .expect("summary loads");

    assert!(summary.aggregates.is_empty());
    assert!(summary.daily_totals.is_empty());
    assert!(summary.per_binding_totals.is_empty());
}
