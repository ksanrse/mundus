use super::process_projection::{
    dedup_usage_process_candidates, load_names_echoed_by_titles, resolve_app_label,
};
use super::spans_and_title_totals::{
    later_instant, load_compact_spans, CompactSpan, LEGACY_SESSIONS_ONLY,
};
use domain::types::UsageProcessCandidate;
use rusqlite::Connection;
use std::collections::HashMap;

#[cfg(test)]
mod tests;

fn clamp_usage_process_limit(limit: i64) -> i64 {
    limit.clamp(1, 25)
}

pub(super) fn normalize_usage_binding_value(match_type: &str, value: &str) -> String {
    let trimmed = value.trim();
    if match_type == "exe_path" {
        trimmed.replace('/', "\\").to_lowercase()
    } else {
        trimmed.to_lowercase()
    }
}

fn build_usage_process_candidate(
    tracked_app_id: String,
    display_name: Option<String>,
    exe_path: Option<String>,
    process_name: Option<String>,
    last_seen_at: Option<String>,
    session_count: i64,
    name_echoed_by_title: bool,
) -> Option<UsageProcessCandidate> {
    let exe_path = exe_path.and_then(|value| {
        let trimmed = value.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_string())
        }
    });
    let process_name = process_name.and_then(|value| {
        let trimmed = value.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_string())
        }
    });
    let (binding_match_type, binding_match_value) = match (&exe_path, &process_name) {
        (Some(value), _) => ("exe_path".to_string(), value.clone()),
        (None, Some(value)) => ("process_name".to_string(), value.clone()),
        (None, None) => return None,
    };
    let binding_normalized_value =
        normalize_usage_binding_value(&binding_match_type, &binding_match_value);
    let display_name = resolve_app_label(
        display_name.as_deref(),
        process_name.as_deref(),
        exe_path.as_deref(),
        name_echoed_by_title,
    )
    .or_else(|| process_name.clone())
    .or_else(|| exe_path.clone())
    .unwrap_or_else(|| tracked_app_id.clone());

    Some(UsageProcessCandidate {
        tracked_app_id,
        display_name,
        exe_path,
        process_name,
        last_seen_at,
        session_count,
        binding_match_type,
        binding_match_value,
        binding_normalized_value,
    })
}

/// Last activity and the number of active intervals for one tracked app. An
/// active interval is the compact counterpart of a session that recorded
/// foreground time.
#[derive(Debug, Default)]
struct AppActivity {
    last_seen_at: Option<String>,
    session_count: i64,
}

impl AppActivity {
    fn add_compact_span(&mut self, span: &CompactSpan) {
        // Gap markers are not app usage: they must not create a phantom app
        // row or inflate a session count.
        if span.is_collection_down() {
            return;
        }
        self.last_seen_at = later_instant(self.last_seen_at.take(), span.end_instant());
        if !span.is_idle() {
            self.session_count += 1;
        }
    }
}

/// One pass per source: sessions a compact day does not cover, then every
/// compact span. Both key on tracked app id, so a picker row is a map lookup,
/// never another query.
fn load_usage_activity(conn: &Connection) -> Result<HashMap<String, AppActivity>, String> {
    let mut statement = conn
        .prepare(&format!(
            "SELECT tracked_app_id,
                    MAX(COALESCE(ended_at, started_at)) AS last_seen_at,
                    SUM(CASE WHEN runtime_ms > 0 THEN 1 ELSE 0 END) AS session_count
             FROM usage_sessions
             WHERE {LEGACY_SESSIONS_ONLY}
             GROUP BY tracked_app_id"
        ))
        .map_err(|error| error.to_string())?;
    let rows = statement
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, Option<String>>(1)?,
                row.get::<_, i64>(2)?,
            ))
        })
        .map_err(|error| error.to_string())?;
    let mut activity: HashMap<String, AppActivity> = HashMap::new();
    for row in rows {
        let (tracked_app_id, last_seen_at, session_count) =
            row.map_err(|error| error.to_string())?;
        activity.insert(
            tracked_app_id,
            AppActivity {
                last_seen_at,
                session_count,
            },
        );
    }
    for span in load_compact_spans(conn, false)? {
        activity
            .entry(span.app_id.clone())
            .or_default()
            .add_compact_span(&span);
    }
    Ok(activity)
}

fn matches_usage_process_pattern(
    pattern: &str,
    display_name: Option<&str>,
    process_name: Option<&str>,
    exe_path: Option<&str>,
) -> bool {
    [display_name, process_name, exe_path]
        .into_iter()
        .flatten()
        .any(|value| value.to_lowercase().contains(pattern))
}

fn usage_process_candidates(
    conn: &Connection,
    pattern: Option<&str>,
    limit: i64,
) -> Result<Vec<UsageProcessCandidate>, String> {
    let limit = usize::try_from(clamp_usage_process_limit(limit)).unwrap_or(usize::MAX);
    let activity = load_usage_activity(conn)?;
    if activity.is_empty() {
        return Ok(Vec::new());
    }
    let names_echoed_by_titles = load_names_echoed_by_titles(conn)?;
    let mut statement = conn
        .prepare(
            "SELECT id,
                    NULLIF(COALESCE(display_name, process_name, exe_path), '') AS display_name,
                    NULLIF(exe_path, '') AS exe_path,
                    NULLIF(process_name, '') AS process_name
             FROM tracked_apps",
        )
        .map_err(|error| error.to_string())?;
    let rows = statement
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, Option<String>>(1)?,
                row.get::<_, Option<String>>(2)?,
                row.get::<_, Option<String>>(3)?,
            ))
        })
        .map_err(|error| error.to_string())?;

    let mut candidates = Vec::new();
    for row in rows {
        let (tracked_app_id, display_name, exe_path, process_name) =
            row.map_err(|error| error.to_string())?;
        if let Some(pattern) = pattern {
            let matches = matches_usage_process_pattern(
                pattern,
                display_name.as_deref(),
                process_name.as_deref(),
                exe_path.as_deref(),
            );
            if !matches {
                continue;
            }
        }
        let Some(entry) = activity.get(&tracked_app_id) else {
            continue;
        };
        let candidate = build_usage_process_candidate(
            tracked_app_id.clone(),
            display_name,
            exe_path,
            process_name,
            entry.last_seen_at.clone(),
            entry.session_count,
            names_echoed_by_titles.contains(&tracked_app_id),
        );
        if let Some(candidate) = candidate {
            candidates.push(candidate);
        }
    }

    candidates.sort_by(|left, right| right.last_seen_at.cmp(&left.last_seen_at));
    candidates.truncate(limit);
    Ok(dedup_usage_process_candidates(candidates))
}

pub fn list_recent_usage_processes(
    conn: &Connection,
    limit: i64,
) -> Result<Vec<UsageProcessCandidate>, String> {
    usage_process_candidates(conn, None, limit)
}

pub fn search_usage_processes(
    conn: &Connection,
    query: &str,
    limit: i64,
) -> Result<Vec<UsageProcessCandidate>, String> {
    let trimmed = query.trim().to_lowercase();
    if trimmed.is_empty() {
        return list_recent_usage_processes(conn, limit);
    }
    usage_process_candidates(conn, Some(&trimmed), limit)
}
