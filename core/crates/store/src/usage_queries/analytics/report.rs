//! Turning one period's totals into the response.
//!
//! Applications are grouped by the canonical identity `usage.apps.labels`
//! answers with, so a versioned install that moved its exe reads as one row
//! here as it does in the labels and the timeline. Time stays with the ids
//! that recorded it; only the row that represents them is one.

use super::accumulator::{AppTime, Totals};
use super::window::{iso_timestamp, Window};
use crate::usage_queries::load_app_labels;
use crate::usage_queries::merge_top_apps;
use chrono::Utc;
use domain::types::{
    DailyTrendPoint, HourlyHeatmapCell, RecentSessionEntry, TopAppEntry, UsageAnalyticsSnapshot,
    UsageAppLabel, UsageSummary,
};
use rusqlite::{params, Connection};
use std::collections::{BTreeMap, HashMap, HashSet};

/// Builds the answer for one period. Runs still open are closed here, so every
/// stretch of time is counted exactly once.
pub(super) fn build(
    conn: &Connection,
    window: &Window,
    mut totals: Totals,
    top_apps_limit: i64,
    windows_dir: Option<&str>,
) -> Result<UsageAnalyticsSnapshot, String> {
    totals.finish();
    let app_ids = totals.apps.keys().cloned().collect::<Vec<_>>();
    let labels = load_app_labels(conn, &app_ids)?;
    let tracked = load_tracked_apps(conn)?;
    let summary = usage_summary(conn, window, &totals, &labels)?;
    let top_apps = top_apps(&totals, &labels, &tracked, top_apps_limit, windows_dir);
    let recent_sessions = recent_sessions(&totals, &labels, &tracked, &load_device_names(conn)?);
    Ok(UsageAnalyticsSnapshot {
        generated_at: Utc::now().format("%Y-%m-%dT%H:%M:%S%.3fZ").to_string(),
        summary,
        daily_trend: window
            .days()
            .map(|date| {
                let day = totals.days.get(&date).copied().unwrap_or_default();
                DailyTrendPoint {
                    date,
                    foreground_ms: day.foreground_ms,
                    idle_ms: day.idle_ms,
                    sessions: day.sessions,
                }
            })
            .collect(),
        hourly_heatmap: totals
            .hours
            .iter()
            .map(|(&(weekday, hour), &foreground_ms)| HourlyHeatmapCell {
                weekday,
                hour,
                foreground_ms,
            })
            .collect(),
        top_apps,
        recent_sessions,
    })
}

/// The headline totals. `total_runtime_ms` stays on the wire as raw recorded
/// wall clock: for a compact span that is its active and idle time together.
fn usage_summary(
    conn: &Connection,
    window: &Window,
    totals: &Totals,
    labels: &BTreeMap<String, UsageAppLabel>,
) -> Result<UsageSummary, String> {
    let canonical = totals
        .apps
        .keys()
        .map(|app_id| canonical_id(app_id, labels))
        .collect::<HashSet<_>>();
    Ok(UsageSummary {
        tracked_app_count: i64::try_from(canonical.len()).unwrap_or(i64::MAX),
        session_count: totals.sessions,
        event_count: count_events(conn, window)?,
        total_runtime_ms: totals.runtime_ms,
        total_foreground_ms: totals.foreground_ms,
        total_idle_ms: totals.idle_ms,
        first_recorded_at: totals.first_ms.map(iso_timestamp),
        last_recorded_at: totals.last_ms.map(iso_timestamp),
    })
}

/// The id a row is reported under: the representative `usage.apps.labels`
/// answers for this id, or the id itself when nothing is stored about it.
fn canonical_id(app_id: &str, labels: &BTreeMap<String, UsageAppLabel>) -> String {
    labels
        .get(app_id)
        .map_or_else(|| app_id.to_string(), |label| label.canonical_id.clone())
}

/// Per-application rows, merged under the canonical identity, ranked by active
/// time and cut to the requested length.
fn top_apps(
    totals: &Totals,
    labels: &BTreeMap<String, UsageAppLabel>,
    tracked: &HashMap<String, TrackedRow>,
    limit: i64,
    windows_dir: Option<&str>,
) -> Vec<TopAppEntry> {
    let mut sums: HashMap<String, AppTime> = HashMap::new();
    let mut display_names: HashMap<String, String> = HashMap::new();
    let mut representatives: HashMap<String, String> = HashMap::new();
    for (app_id, time) in &totals.apps {
        let canonical = canonical_id(app_id, labels);
        let sum = sums.entry(canonical.clone()).or_default();
        sum.runtime_ms = sum.runtime_ms.saturating_add(time.runtime_ms);
        sum.foreground_ms = sum.foreground_ms.saturating_add(time.foreground_ms);
        sum.idle_ms = sum.idle_ms.saturating_add(time.idle_ms);
        sum.sessions = sum.sessions.saturating_add(time.sessions);
        sum.last_seen_ms = sum.last_seen_ms.max(time.last_seen_ms);
        if let Some(label) = labels.get(app_id) {
            display_names
                .entry(canonical.clone())
                .or_insert_with(|| label.display_name.clone());
        }
        // The representative row is the canonical id itself when it recorded
        // time here; otherwise the group member seen most recently.
        let chosen = representatives
            .entry(canonical.clone())
            .or_insert_with(|| app_id.clone());
        let better = *chosen != canonical
            && (app_id == &canonical
                || totals
                    .apps
                    .get(chosen.as_str())
                    .is_none_or(|known| time.last_seen_ms > known.last_seen_ms));
        if better {
            chosen.clone_from(app_id);
        }
    }

    let rows = sums
        .into_iter()
        .map(|(canonical, time)| {
            let app_id = representatives
                .remove(&canonical)
                .unwrap_or_else(|| canonical.clone());
            let row = tracked.get(&app_id);
            TopAppEntry {
                display_name: display_names
                    .remove(&canonical)
                    .unwrap_or_else(|| app_id.clone()),
                id: canonical,
                process_name: row.map_or_else(|| app_id.clone(), |row| row.process_name.clone()),
                normalized_path: row.map_or_else(String::new, |row| row.normalized_path.clone()),
                icon_ref: row.and_then(|row| row.icon_ref.clone()),
                runtime_ms: time.runtime_ms,
                foreground_ms: time.foreground_ms,
                idle_ms: time.idle_ms,
                sessions: time.sessions,
                last_seen_at: (time.last_seen_ms > 0).then(|| iso_timestamp(time.last_seen_ms)),
                is_system: false,
            }
        })
        .collect::<Vec<_>>();
    merge_top_apps(
        rows,
        usize::try_from(limit.max(0)).unwrap_or(0),
        windows_dir,
    )
}

/// The newest stretches of time, one row per application and device.
fn recent_sessions(
    totals: &Totals,
    labels: &BTreeMap<String, UsageAppLabel>,
    tracked: &HashMap<String, TrackedRow>,
    devices: &HashMap<String, String>,
) -> Vec<RecentSessionEntry> {
    totals
        .recent
        .iter()
        .map(|run| {
            let row = tracked.get(&run.app_id);
            RecentSessionEntry {
                id: run.id.clone(),
                tracked_app_id: run.app_id.clone(),
                display_name: labels
                    .get(&run.app_id)
                    .map(|label| label.display_name.clone())
                    .or_else(|| run.process_name.clone())
                    .or_else(|| row.map(|row| row.process_name.clone()))
                    .unwrap_or_else(|| run.app_id.clone()),
                process_name: run
                    .process_name
                    .clone()
                    .or_else(|| row.map(|row| row.process_name.clone()))
                    .unwrap_or_default(),
                platform: run
                    .platform
                    .clone()
                    .or_else(|| row.map(|row| row.platform.clone()))
                    .unwrap_or_default(),
                device_name: run
                    .device_name
                    .clone()
                    .or_else(|| devices.get(&run.device_id).cloned())
                    .unwrap_or_else(|| run.device_id.clone()),
                started_at: iso_timestamp(run.start_ms),
                ended_at: Some(iso_timestamp(run.end_ms)),
                runtime_ms: run.runtime_ms,
                foreground_ms: run.foreground_ms,
                idle_ms: run.idle_ms,
                window_title: run.title.clone(),
            }
        })
        .collect()
}

/// The columns a top-apps row wears, read once for the whole answer.
struct TrackedRow {
    platform: String,
    process_name: String,
    normalized_path: String,
    icon_ref: Option<String>,
}

fn load_tracked_apps(conn: &Connection) -> Result<HashMap<String, TrackedRow>, String> {
    let mut statement = conn
        .prepare(
            "SELECT id, platform, process_name, normalized_exe_path, icon_ref
             FROM tracked_apps",
        )
        .map_err(|error| error.to_string())?;
    let rows = statement
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                TrackedRow {
                    platform: row.get(1)?,
                    process_name: row.get(2)?,
                    normalized_path: row.get(3)?,
                    icon_ref: row.get(4)?,
                },
            ))
        })
        .map_err(|error| error.to_string())?;
    let mut tracked = HashMap::new();
    for row in rows {
        let (id, entry) = row.map_err(|error| error.to_string())?;
        tracked.insert(id, entry);
    }
    Ok(tracked)
}

/// Names the devices a spanned session belongs to. A device that never joined
/// the registry is named by its id.
fn load_device_names(conn: &Connection) -> Result<HashMap<String, String>, String> {
    let mut statement = conn
        .prepare(
            "SELECT device_id, display_name
             FROM device_registry_projection
             WHERE display_name IS NOT NULL",
        )
        .map_err(|error| error.to_string())?;
    let rows = statement
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })
        .map_err(|error| error.to_string())?;
    let mut names = HashMap::new();
    for row in rows {
        let (device_id, display_name) = row.map_err(|error| error.to_string())?;
        names.insert(device_id, display_name);
    }
    Ok(names)
}

/// Events recorded inside the period. An event is not time, so it is counted
/// and never added to the totals.
fn count_events(conn: &Connection, window: &Window) -> Result<i64, String> {
    conn.query_row(
        "SELECT COUNT(*) FROM usage_events
         WHERE occurred_at >= ?1 AND occurred_at < ?2",
        params![iso_timestamp(window.from_ms), iso_timestamp(window.to_ms)],
        |row| row.get::<_, Option<i64>>(0),
    )
    .map(|count| count.unwrap_or(0))
    .map_err(|error| error.to_string())
}
