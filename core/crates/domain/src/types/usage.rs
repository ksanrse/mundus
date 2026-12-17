use serde::{Deserialize, Serialize};

// Read models for usage analytics responses.

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct UsageSummary {
    pub tracked_app_count: i64,
    pub session_count: i64,
    pub event_count: i64,
    /// Visible wall-clock time across all sessions — raw data, NOT "time
    /// used" (it counts background-visible windows and is what inflated
    /// headlines pre-). Consumers presenting a total must read
    /// `total_foreground_ms`.
    pub total_runtime_ms: i64,
    /// The headline total: ACTIVE time — focused and not idle.
    pub total_foreground_ms: i64,
    pub total_idle_ms: i64,
    pub first_recorded_at: Option<String>,
    pub last_recorded_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DailyTrendPoint {
    pub date: String,
    pub foreground_ms: i64,
    pub idle_ms: i64,
    pub sessions: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct HourlyHeatmapCell {
    pub weekday: i64,
    pub hour: i64,
    pub foreground_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TopAppEntry {
    pub id: String,
    pub display_name: String,
    pub process_name: String,
    pub normalized_path: String,
    pub icon_ref: Option<String>,
    pub runtime_ms: i64,
    pub foreground_ms: i64,
    pub idle_ms: i64,
    pub sessions: i64,
    pub last_seen_at: Option<String>,
    /// Row's exe lives under %SystemRoot% — OS noise (explorer, sihost, …).
    /// UI hides these by default behind a toggle.
    pub is_system: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RecentSessionEntry {
    pub id: String,
    pub tracked_app_id: String,
    pub display_name: String,
    pub process_name: String,
    pub platform: String,
    pub device_name: String,
    pub started_at: String,
    pub ended_at: Option<String>,
    pub runtime_ms: i64,
    pub foreground_ms: i64,
    pub idle_ms: i64,
    pub window_title: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct UsageAnalyticsSnapshot {
    pub generated_at: String,
    pub summary: UsageSummary,
    pub daily_trend: Vec<DailyTrendPoint>,
    pub hourly_heatmap: Vec<HourlyHeatmapCell>,
    pub top_apps: Vec<TopAppEntry>,
    pub recent_sessions: Vec<RecentSessionEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct UsageProcessCandidate {
    pub tracked_app_id: String,
    pub display_name: String,
    pub exe_path: Option<String>,
    pub process_name: Option<String>,
    pub last_seen_at: Option<String>,
    pub session_count: i64,
    pub binding_match_type: String,
    pub binding_match_value: String,
    pub binding_normalized_value: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct UsageTimeBinding {
    pub binding_id: String,
    pub binding_name: String,
    pub match_type: String,
    pub match_value: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct UsageTimeAggregate {
    pub binding_id: String,
    pub binding_name: String,
    pub total_seconds: i64,
    pub session_count: i64,
    pub last_seen: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct UsageTimeDailyTotal {
    pub date: String,
    pub seconds: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct UsageTimeRangeTotal {
    pub binding_id: String,
    pub binding_name: String,
    pub seconds: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct UsageTimeSummary {
    pub aggregates: Vec<UsageTimeAggregate>,
    pub daily_totals: Vec<UsageTimeDailyTotal>,
    pub per_binding_totals: Vec<UsageTimeRangeTotal>,
}

/// One UTC day of compact usage spans, chronologically ordered across the
/// devices that reported that day.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct UsageTimeline {
    pub day: String,
    pub items: Vec<UsageTimelineItem>,
    /// Offset of the next page, `None` when this page is the last one.
    pub next_offset: Option<i64>,
}

/// A single compact span. `start_second` counts from the UTC midnight of the
/// requested day; `app_id` is the tracked app id, never an executable path.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct UsageTimelineItem {
    pub device_id: String,
    pub app_id: String,
    pub start_second: i64,
    pub duration_seconds: i64,
    pub idle: bool,
    pub private: bool,
    /// The span marks a period when collection was not running (the tracker
    /// was down). It carries no usage time; it exists so the dashboard can
    /// say "collection was down here" instead of showing an unexplained gap.
    #[serde(default)]
    pub collection_down: bool,
    /// Only present when the caller asked for titles and the span is not
    /// private.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

/// Display identity shared by version-specific ids of the same installed application.
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageAppLabel {
    pub canonical_id: String,
    pub display_name: String,
}
