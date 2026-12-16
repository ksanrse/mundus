use super::UsageReadCapabilities;
use domain::types::{UsageProcessCandidate, UsageTimeBinding};

impl UsageReadCapabilities<'_> {
    pub fn title_total(&self, query: &str) -> Result<domain::types::UsageTitleTotal, String> {
        crate::usage_queries::get_usage_title_total(self.connection, query)
    }

    pub fn analytics(
        &self,
        range_days: i64,
        top_apps_limit: i64,
        recent_sessions_limit: i64,
        windows_dir: Option<&str>,
    ) -> Result<domain::types::UsageAnalyticsSnapshot, String> {
        crate::usage_queries::load_usage_analytics(
            self.connection,
            range_days,
            top_apps_limit,
            recent_sessions_limit,
            windows_dir,
        )
    }

    /// The same snapshot over `[from_ms, to_ms)` in Unix milliseconds, so a
    /// caller can ask for an exact interval instead of a trailing day count.
    pub fn analytics_between(
        &self,
        from_ms: i64,
        to_ms: i64,
        top_apps_limit: i64,
        recent_sessions_limit: i64,
        windows_dir: Option<&str>,
    ) -> Result<domain::types::UsageAnalyticsSnapshot, String> {
        crate::usage_queries::load_usage_analytics_between(
            self.connection,
            from_ms,
            to_ms,
            top_apps_limit,
            recent_sessions_limit,
            windows_dir,
        )
    }

    pub fn recent_processes(&self, limit: i64) -> Result<Vec<UsageProcessCandidate>, String> {
        crate::usage_queries::list_recent_usage_processes(self.connection, limit)
    }

    pub fn search_processes(
        &self,
        query: &str,
        limit: i64,
    ) -> Result<Vec<UsageProcessCandidate>, String> {
        crate::usage_queries::search_usage_processes(self.connection, query, limit)
    }

    pub fn usage_summary(
        &self,
        bindings: &[UsageTimeBinding],
        range_start: Option<&str>,
        range_end: Option<&str>,
    ) -> Result<domain::types::UsageTimeSummary, String> {
        crate::usage_queries::load_usage_summary(self.connection, bindings, range_start, range_end)
    }

    pub fn app_labels(
        &self,
        ids: &[String],
    ) -> Result<std::collections::BTreeMap<String, domain::types::UsageAppLabel>, String> {
        crate::usage_queries::load_app_labels(self.connection, ids)
    }

    pub fn timeline(
        &self,
        day: &str,
        device_id: Option<&str>,
        offset: i64,
        limit: i64,
        include_titles: bool,
    ) -> Result<domain::types::UsageTimeline, String> {
        crate::usage_queries::load_usage_timeline(
            self.connection,
            day,
            device_id,
            offset,
            limit,
            include_titles,
        )
    }

    /// Every stored day of `[from_day, to_day]`, one query.
    pub fn timeline_range(
        &self,
        from_day: &str,
        to_day: &str,
        device_id: Option<&str>,
        include_titles: bool,
    ) -> Result<Vec<domain::types::UsageTimeline>, String> {
        crate::usage_queries::load_usage_timeline_range(
            self.connection,
            from_day,
            to_day,
            device_id,
            include_titles,
        )
    }
}
