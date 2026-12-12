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

fn insert_session(conn: &Connection, id: &str, app_id: &str, device: &str, started_at: &str) {
    conn.execute(
        "INSERT INTO usage_sessions
            (id, tracked_app_id, device_id, device_name, platform, started_at, ended_at,
             runtime_ms, foreground_ms, idle_ms, process_name, exe_path)
         VALUES (?1, ?2, ?3, ?3, 'windows', ?4, NULL, 60, 60, 0, '', '')",
        params![id, app_id, device, started_at],
    )
    .expect("session inserts");
}

/// Writes through the real span path, so the reader sees exactly what a tracker
/// stores. `flags` bit 0 is idle.
fn insert_span(conn: &Connection, device: &str, app_id: &str, from: &str, to: &str, flags: i64) {
    let start = chrono::DateTime::parse_from_rfc3339(from)
        .expect("span start parses")
        .timestamp();
    let end = chrono::DateTime::parse_from_rfc3339(to)
        .expect("span end parses")
        .timestamp();
    let days = crate::usage_queries::upsert_usage_span(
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
    assert!(!days.is_empty(), "a span must land in a usage day");
}

#[test]
fn recent_processes_read_compact_spans_and_ignore_idle_intervals() {
    let conn = usage_db();
    insert_app(&conn, "code", "Code", "Code.exe", r"C:\Apps\Code.exe");
    insert_span(
        &conn,
        "device-a",
        "code",
        "2026-01-05T10:00:00Z",
        "2026-01-05T10:10:00Z",
        0,
    );
    insert_span(
        &conn,
        "device-a",
        "code",
        "2026-01-05T10:10:00Z",
        "2026-01-05T10:15:00Z",
        1,
    );

    let candidates = list_recent_usage_processes(&conn, 5).expect("recent processes load");
    assert_eq!(candidates.len(), 1);
    assert_eq!(candidates[0].tracked_app_id, "code");
    assert_eq!(candidates[0].display_name, "Code");
    assert_eq!(
        candidates[0].session_count, 1,
        "an idle span is not an active session"
    );
    assert_eq!(
        candidates[0].last_seen_at.as_deref(),
        Some("2026-01-05T10:15:00.000Z")
    );
    assert_eq!(candidates[0].binding_match_type, "exe_path");
}

#[test]
fn sessions_count_only_where_no_compact_day_covers_the_device_and_day() {
    let conn = usage_db();
    insert_app(
        &conn,
        "editor",
        "Editor",
        "Editor.exe",
        r"C:\Apps\Editor.exe",
    );
    // Same device and day as the span below: the span already holds this time.
    insert_session(
        &conn,
        "s-covered",
        "editor",
        "device-a",
        "2026-01-05T10:00:00.000Z",
    );
    // No compact row for this device, so the old session still counts.
    insert_session(
        &conn,
        "s-legacy",
        "editor",
        "device-old",
        "2026-01-04T09:00:00.000Z",
    );
    insert_span(
        &conn,
        "device-a",
        "editor",
        "2026-01-05T10:00:00Z",
        "2026-01-05T10:05:00Z",
        0,
    );

    let recent = list_recent_usage_processes(&conn, 5).expect("recent processes load");
    assert_eq!(recent.len(), 1);
    assert_eq!(
        recent[0].session_count, 2,
        "one compact interval plus one uncovered session"
    );
    assert_eq!(
        recent[0].last_seen_at.as_deref(),
        Some("2026-01-05T10:05:00.000Z")
    );

    let found = search_usage_processes(&conn, "editor.exe", 5).expect("search loads");
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].tracked_app_id, "editor");
    assert!(search_usage_processes(&conn, "missing", 5)
        .expect("search loads")
        .is_empty());
}
