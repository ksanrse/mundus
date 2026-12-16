use super::super::{sealed, CommandClass, CommandContext, DbError, StoreReadQuery};

fn serialize<T: serde::Serialize>(value: Result<T, String>) -> Result<serde_json::Value, DbError> {
    let value = value.map_err(DbError::Storage)?;
    serde_json::to_value(value).map_err(|error| DbError::Storage(error.to_string()))
}

#[derive(serde::Serialize)]
pub(crate) enum UsageReadQuery {
    TitleTotal(String),
    Analytics {
        range_days: i64,
        top_apps_limit: i64,
        recent_sessions_limit: i64,
        windows_dir: Option<String>,
    },
    /// The same snapshot over `[from_ms, to_ms)` in Unix milliseconds. The two
    /// window shapes are separate variants so a request cannot carry both.
    AnalyticsBetween {
        from_ms: i64,
        to_ms: i64,
        top_apps_limit: i64,
        recent_sessions_limit: i64,
        windows_dir: Option<String>,
    },
    AppLabels(Vec<String>),
    RecentProcesses(i64),
    SearchProcesses {
        query: String,
        limit: i64,
    },
    GamePlaytimeSummary {
        bindings: Vec<crate::types::UsageTimeBinding>,
        range_start: Option<String>,
        range_end: Option<String>,
    },
    Timeline {
        day: String,
        device_id: Option<String>,
        offset: i64,
        limit: i64,
        include_titles: bool,
    },
    /// Every stored day of `[from_day, to_day]` in one read: a page that shows
    /// a year cannot afford a round trip per day.
    TimelineRange {
        from_day: String,
        to_day: String,
        device_id: Option<String>,
        include_titles: bool,
    },
}

impl sealed::Sealed for UsageReadQuery {}

impl StoreReadQuery for UsageReadQuery {
    type Output = serde_json::Value;

    fn class(&self) -> CommandClass {
        CommandClass::Interactive
    }

    fn weight(&self) -> usize {
        super::serialized_weight(self)
    }

    fn read(
        self,
        context: &CommandContext,
        capabilities: &::store::ReadCapabilities<'_>,
    ) -> Result<Self::Output, DbError> {
        context.require_engine()?;
        match self {
            Self::TitleTotal(query) => serialize(capabilities.usage().title_total(&query)),
            Self::Analytics {
                range_days,
                top_apps_limit,
                recent_sessions_limit,
                windows_dir,
            } => serialize(capabilities.usage().analytics(
                range_days,
                top_apps_limit,
                recent_sessions_limit,
                windows_dir.as_deref(),
            )),
            Self::AnalyticsBetween {
                from_ms,
                to_ms,
                top_apps_limit,
                recent_sessions_limit,
                windows_dir,
            } => serialize(capabilities.usage().analytics_between(
                from_ms,
                to_ms,
                top_apps_limit,
                recent_sessions_limit,
                windows_dir.as_deref(),
            )),
            Self::AppLabels(ids) => serialize(capabilities.usage().app_labels(&ids)),
            Self::RecentProcesses(limit) => serialize(capabilities.usage().recent_processes(limit)),
            Self::SearchProcesses { query, limit } => {
                serialize(capabilities.usage().search_processes(&query, limit))
            }
            Self::GamePlaytimeSummary {
                bindings,
                range_start,
                range_end,
            } => serialize(capabilities.usage().usage_summary(
                &bindings,
                range_start.as_deref(),
                range_end.as_deref(),
            )),
            Self::Timeline {
                day,
                device_id,
                offset,
                limit,
                include_titles,
            } => serialize(capabilities.usage().timeline(
                &day,
                device_id.as_deref(),
                offset,
                limit,
                include_titles,
            )),
            Self::TimelineRange {
                from_day,
                to_day,
                device_id,
                include_titles,
            } => serialize(capabilities.usage().timeline_range(
                &from_day,
                &to_day,
                device_id.as_deref(),
                include_titles,
            )),
        }
    }
}
