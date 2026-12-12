use super::process_queries::normalize_usage_binding_value;
use super::spans_and_title_totals::LEGACY_SESSIONS_ONLY;
use domain::types::UsageTimeBinding;
use rusqlite::{params, Connection};
use std::collections::HashMap;

#[derive(Debug)]
pub(super) struct UsageTimeBindingIndex {
    names_by_id: HashMap<String, String>,
    ids_by_path: HashMap<String, String>,
    ids_by_process_name: HashMap<String, String>,
}

/// The binding one tracked app contributes its time to.
#[derive(Debug, Clone)]
pub(super) struct UsageBindingTarget {
    pub(super) binding_id: String,
    pub(super) binding_name: String,
}

/// Active time accumulated for one tracked app id.
#[derive(Debug, Default)]
pub(super) struct UsageAppTotal {
    pub(super) seconds: i64,
    pub(super) session_count: i64,
    pub(super) last_seen: Option<String>,
}

/// Seconds one tracked app recorded on one day.
#[derive(Debug)]
pub(super) struct UsageAppDailySeconds {
    pub(super) tracked_app_id: String,
    pub(super) date: String,
    pub(super) seconds: i64,
}

pub(super) fn build_usage_binding_index(bindings: &[UsageTimeBinding]) -> UsageTimeBindingIndex {
    let mut index = UsageTimeBindingIndex {
        names_by_id: HashMap::new(),
        ids_by_path: HashMap::new(),
        ids_by_process_name: HashMap::new(),
    };

    for binding in bindings {
        let binding_id = binding.binding_id.trim();
        if binding_id.is_empty() {
            continue;
        }

        let binding_name = binding.binding_name.trim();
        index.names_by_id.insert(
            binding_id.to_string(),
            if binding_name.is_empty() {
                binding_id.to_string()
            } else {
                binding_name.to_string()
            },
        );

        let normalized = normalize_usage_binding_value(&binding.match_type, &binding.match_value);
        if normalized.is_empty() {
            continue;
        }

        if binding.match_type == "exe_path" {
            index.ids_by_path.insert(normalized, binding_id.to_string());
        } else if binding.match_type == "process_name" {
            index
                .ids_by_process_name
                .insert(normalized, binding_id.to_string());
        }
    }

    index
}

pub(super) fn find_usage_binding_for_tracked_row(
    normalized_path: Option<&str>,
    normalized_process_name: Option<&str>,
    index: &UsageTimeBindingIndex,
) -> Option<(String, String)> {
    if let Some(path) = normalized_path {
        let normalized = normalize_usage_binding_value("exe_path", path);
        if let Some(binding_id) = index.ids_by_path.get(&normalized) {
            let binding_name = index
                .names_by_id
                .get(binding_id)
                .cloned()
                .unwrap_or_else(|| binding_id.clone());
            return Some((binding_id.clone(), binding_name));
        }
    }

    let process_name = normalized_process_name
        .map(|value| normalize_usage_binding_value("process_name", value))
        .unwrap_or_default();
    if process_name.is_empty() {
        return None;
    }

    index
        .ids_by_process_name
        .get(&process_name)
        .map(|binding_id| {
            let binding_name = index
                .names_by_id
                .get(binding_id)
                .cloned()
                .unwrap_or_else(|| binding_id.clone());
            (binding_id.clone(), binding_name)
        })
}

/// Resolve every tracked app once. Sessions and compact spans both identify an
/// app by `tracked_apps.id`, so a binding is looked up here instead of once per
/// usage row.
pub(super) fn load_usage_binding_targets(
    conn: &Connection,
    index: &UsageTimeBindingIndex,
) -> Result<HashMap<String, UsageBindingTarget>, String> {
    let mut statement = conn
        .prepare("SELECT id, normalized_exe_path, COALESCE(process_name, '') FROM tracked_apps")
        .map_err(|error| error.to_string())?;
    let rows = statement
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
            ))
        })
        .map_err(|error| error.to_string())?;

    let mut targets = HashMap::new();
    for row in rows {
        let (tracked_app_id, normalized_path, process_name) =
            row.map_err(|error| error.to_string())?;
        if let Some((binding_id, binding_name)) =
            find_usage_binding_for_tracked_row(Some(&normalized_path), Some(&process_name), index)
        {
            targets.insert(
                tracked_app_id,
                UsageBindingTarget {
                    binding_id,
                    binding_name,
                },
            );
        }
    }
    Ok(targets)
}

/// Sessions written before compact days cover nothing, so they still count —
/// but only for a device and day with no `usage_days` row of their own.
pub(super) fn load_legacy_app_totals(
    conn: &Connection,
) -> Result<Vec<(String, UsageAppTotal)>, String> {
    let mut statement = conn
        .prepare(&format!(
            "SELECT tracked_app_id,
                    CAST(COALESCE(SUM(foreground_ms), 0) / 1000 AS INTEGER) AS total_seconds,
                    SUM(CASE WHEN foreground_ms > 0 THEN 1 ELSE 0 END) AS session_count,
                    MAX(COALESCE(ended_at, started_at)) AS last_seen
             FROM usage_sessions
             WHERE {LEGACY_SESSIONS_ONLY}
             GROUP BY tracked_app_id"
        ))
        .map_err(|error| error.to_string())?;
    let rows = statement
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                UsageAppTotal {
                    seconds: row.get::<_, Option<i64>>(1)?.unwrap_or(0),
                    session_count: row.get::<_, Option<i64>>(2)?.unwrap_or(0),
                    last_seen: row.get(3)?,
                },
            ))
        })
        .map_err(|error| error.to_string())?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|error| error.to_string())
}

/// Legacy seconds per tracked app and day inside the requested date range.
pub(super) fn load_legacy_daily_seconds(
    conn: &Connection,
    range_start: &str,
    range_end: &str,
) -> Result<Vec<UsageAppDailySeconds>, String> {
    let mut statement = conn
        .prepare(&format!(
            "SELECT tracked_app_id,
                    SUBSTR(COALESCE(ended_at, started_at), 1, 10) AS date,
                    CAST(SUM(foreground_ms) / 1000 AS INTEGER) AS seconds
             FROM usage_sessions
             WHERE {LEGACY_SESSIONS_ONLY}
               AND SUBSTR(COALESCE(ended_at, started_at), 1, 10) BETWEEN ?1 AND ?2
             GROUP BY tracked_app_id, date
             HAVING seconds > 0"
        ))
        .map_err(|error| error.to_string())?;
    let rows = statement
        .query_map(params![range_start, range_end], |row| {
            Ok(UsageAppDailySeconds {
                tracked_app_id: row.get(0)?,
                date: row.get(1)?,
                seconds: row.get::<_, Option<i64>>(2)?.unwrap_or(0),
            })
        })
        .map_err(|error| error.to_string())?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|error| error.to_string())
}
