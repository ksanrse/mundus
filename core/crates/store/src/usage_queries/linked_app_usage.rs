use super::process_projection::canonical_app_key;
use super::spans_and_title_totals::{later_instant, load_compact_spans, LEGACY_SESSIONS_ONLY};
use rusqlite::{params_from_iter, Connection};
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LinkedAppUsageSummary {
    pub seconds: i64,
    pub session_count: i64,
    pub last_seen_at: Option<String>,
}

/// Summarize active usage for app IDs linked to a source object. Legacy app IDs
/// may encode versioned executable paths, so include every tracked row with the
/// same canonical executable identity. Dangling link IDs remain in the query
/// to preserve historical behavior for usage rows that outlive tracked_apps.
///
/// Time comes from compact days, which hold current trackers' records, plus
/// sessions from a device and day that no compact row covers yet. Idle spans add
/// no seconds, so `seconds` is time the user spent in the linked apps.
pub fn summarize_linked_app_usage(
    conn: &Connection,
    source_object_id: &str,
    link_types: &[&str],
) -> Result<LinkedAppUsageSummary, String> {
    if link_types.is_empty() {
        return Ok(LinkedAppUsageSummary::default());
    }
    let link_type_placeholders = (2..=link_types.len() + 1)
        .map(|index| format!("?{index}"))
        .collect::<Vec<_>>()
        .join(", ");
    let link_sql = format!(
        "SELECT target_object_id FROM object_links
         WHERE source_object_id = ?1 AND link_type IN ({link_type_placeholders})"
    );
    let mut link_values = vec![source_object_id.to_string()];
    link_values.extend(link_types.iter().map(|link_type| (*link_type).to_string()));
    let linked_ids = conn
        .prepare(&link_sql)
        .map_err(|error| error.to_string())?
        .query_map(params_from_iter(link_values.iter()), |row| {
            row.get::<_, String>(0)
        })
        .map_err(|error| error.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| error.to_string())?;
    if linked_ids.is_empty() {
        return Ok(LinkedAppUsageSummary::default());
    }

    let mut stmt = conn
        .prepare("SELECT id, normalized_exe_path, process_name FROM tracked_apps")
        .map_err(|error| error.to_string())?;
    let tracked_apps = stmt
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
            ))
        })
        .map_err(|error| error.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| error.to_string())?;
    let identity_by_id: HashMap<String, String> = tracked_apps
        .iter()
        .map(|(id, path, process)| (id.clone(), canonical_app_key(path, process)))
        .collect();
    let linked_identities: HashSet<&str> = linked_ids
        .iter()
        .filter_map(|id| identity_by_id.get(id).map(String::as_str))
        .collect();
    let mut app_ids = linked_ids;
    for (id, _, _) in tracked_apps {
        if identity_by_id
            .get(&id)
            .is_some_and(|identity| linked_identities.contains(identity.as_str()))
            && !app_ids.contains(&id)
        {
            app_ids.push(id);
        }
    }

    let placeholders = (1..=app_ids.len())
        .map(|index| format!("?{index}"))
        .collect::<Vec<_>>()
        .join(", ");
    let sql = format!(
        "SELECT COALESCE(SUM(foreground_ms) / 1000, 0), COUNT(id),
                MAX(COALESCE(ended_at, started_at))
         FROM usage_sessions
         WHERE tracked_app_id IN ({placeholders})
           AND {LEGACY_SESSIONS_ONLY}"
    );
    let mut summary = conn
        .query_row(&sql, params_from_iter(app_ids.iter()), |row| {
            Ok(LinkedAppUsageSummary {
                seconds: row.get(0)?,
                session_count: row.get(1)?,
                last_seen_at: row.get(2)?,
            })
        })
        .map_err(|error| error.to_string())?;

    let linked_app_ids: HashSet<&str> = app_ids.iter().map(String::as_str).collect();
    for span in load_compact_spans(conn, false)? {
        if span.is_collection_down() || !linked_app_ids.contains(span.app_id.as_str()) {
            continue;
        }
        summary.seconds += span.active_seconds();
        if !span.is_idle() {
            summary.session_count += 1;
        }
        summary.last_seen_at = later_instant(summary.last_seen_at.take(), span.end_instant());
    }
    Ok(summary)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn usage_db(batch: &str) -> Connection {
        let conn = Connection::open_in_memory().expect("database opens");
        conn.execute_batch(
            "CREATE TABLE object_links (
                source_object_id TEXT NOT NULL, target_object_id TEXT NOT NULL,
                link_type TEXT NOT NULL
             );
             CREATE TABLE tracked_apps (
                id TEXT PRIMARY KEY, normalized_exe_path TEXT NOT NULL,
                process_name TEXT NOT NULL
             );
             CREATE TABLE usage_sessions (
                id TEXT PRIMARY KEY, tracked_app_id TEXT NOT NULL, device_id TEXT NOT NULL,
                foreground_ms INTEGER NOT NULL, started_at TEXT NOT NULL, ended_at TEXT
             );
             CREATE TABLE usage_days (
                id TEXT PRIMARY KEY, device_id TEXT NOT NULL, day TEXT NOT NULL,
                payload_json TEXT NOT NULL, updated_at TEXT NOT NULL
             );",
        )
        .expect("fixture creates");
        conn.execute_batch(batch).expect("fixture loads");
        conn
    }

    #[test]
    fn linked_app_usage_includes_version_splits_and_dangling_ids() {
        let conn = usage_db(
            "INSERT INTO object_links VALUES
                ('game', 'old-id', 'game'), ('game', 'missing-id', 'game-usage'),
                ('game', 'ignored-id', 'unrelated');
             INSERT INTO tracked_apps VALUES
                ('old-id', 'c:\\games\\demo\\app-1.0.1\\game.exe', 'game.exe'),
                ('new-id', 'c:\\games\\demo\\app-1.0.2\\game.exe', 'game.exe');
             INSERT INTO usage_sessions VALUES
                ('s1', 'old-id', 'device-a', 1800000, '2026-01-01', '2026-01-02'),
                ('s2', 'new-id', 'device-a', 600000, '2026-01-03', NULL),
                ('s3', 'missing-id', 'device-b', 300000, '2026-01-04', NULL);",
        );

        let result = summarize_linked_app_usage(&conn, "game", &["game", "game-usage"])
            .expect("linked usage loads");
        assert_eq!(result.seconds, 2700);
        assert_eq!(result.session_count, 3);
        assert_eq!(result.last_seen_at.as_deref(), Some("2026-01-04"));
        assert_eq!(
            summarize_linked_app_usage(&conn, "game", &[]).expect("empty types load"),
            LinkedAppUsageSummary::default()
        );
    }

    #[test]
    fn covered_days_replace_their_sessions_and_idle_spans_add_no_time() {
        let conn = usage_db(
            "INSERT INTO object_links VALUES ('game', 'new-id', 'game');
             INSERT INTO tracked_apps VALUES
                ('new-id', 'c:\\games\\demo\\game.exe', 'game.exe');
             INSERT INTO usage_sessions VALUES
                ('s1', 'new-id', 'device-a', 1800000, '2026-01-05', '2026-01-05'),
                ('s2', 'new-id', 'device-b', 60000, '2026-01-06', NULL);
             INSERT INTO usage_days VALUES
                ('usage-day:device-a:2026-01-05', 'device-a', '2026-01-05',
                 '{\"a\":[\"new-id\"],\"t\":[\"Game\"],\"s\":[[0,600,0,0,0],[700,300,0,0,1]]}',
                 '2026-01-05T00:20:00.000Z');",
        );

        let result =
            summarize_linked_app_usage(&conn, "game", &["game"]).expect("linked usage loads");
        // device-a's day is covered by spans: 600 active seconds, the 1800s
        // session for the same day is the same wall clock and is not added.
        // device-b has no compact row, so its 60s session still counts.
        assert_eq!(result.seconds, 660);
        assert_eq!(result.session_count, 2);
        assert_eq!(
            result.last_seen_at.as_deref(),
            Some("2026-01-06"),
            "the later of the span end and the uncovered session"
        );
    }
}
