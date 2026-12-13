//! `usage.analytics` reads one window of recorded usage. The window is either
//! the trailing `range_days` days or an exact `[from_ms, to_ms)` interval; a
//! request names one form or the other, so the choice is a type here rather
//! than two optional fields that every later branch has to re-check.

use super::usage::usage_read;
use super::*;

/// Atlas asks for up to ten years of history. A wider window is not something
/// a client sends, and the daily trend materialises every day inside it.
const MAX_USAGE_ANALYTICS_RANGE_DAYS: i64 = 3_650;
const MS_PER_DAY: i64 = 86_400_000;
/// The window used when the request names neither form.
const DEFAULT_USAGE_ANALYTICS_RANGE_DAYS: i64 = 21;

/// The window a `usage.analytics` request asks for.
enum UsageAnalyticsWindow {
    /// The trailing `range_days` days ending today, both ends included.
    Days(i64),
    /// `from_ms` inclusive to `to_ms` exclusive, in Unix milliseconds.
    Between { from_ms: i64, to_ms: i64 },
}

/// Resolves the requested window, rejecting a request that mixes the two forms
/// or asks for one end of the interval without the other.
fn analytics_window(
    range_days: Option<i64>,
    from_ms: Option<i64>,
    to_ms: Option<i64>,
) -> Result<UsageAnalyticsWindow, String> {
    match (from_ms, to_ms) {
        (Some(from_ms), Some(to_ms)) => {
            if range_days.is_some() {
                return Err(
                    "usage.analytics takes either range_days or from_ms with to_ms, not both"
                        .to_owned(),
                );
            }
            if from_ms < 0 {
                return Err(format!(
                    "usage.analytics needs from_ms at or after the Unix epoch; got {from_ms}"
                ));
            }
            if from_ms >= to_ms {
                return Err(format!(
                    "usage.analytics needs from_ms below to_ms, since to_ms is exclusive; \
                     got from_ms={from_ms}, to_ms={to_ms}"
                ));
            }
            // Day keys sort lexicographically as YYYY-MM-DD. The exclusive
            // end can be the first millisecond of year 10000.
            if to_ms > 253_402_300_800_000 {
                return Err("usage.analytics requires dates through 9999-12-31".to_owned());
            }
            let span_ms = to_ms.saturating_sub(from_ms);
            if span_ms > MAX_USAGE_ANALYTICS_RANGE_DAYS * MS_PER_DAY {
                return Err(format!(
                    "usage.analytics covers at most {MAX_USAGE_ANALYTICS_RANGE_DAYS} days per \
                     request; that interval is wider"
                ));
            }
            Ok(UsageAnalyticsWindow::Between { from_ms, to_ms })
        }
        (None, None) => {
            let range_days = range_days
                .filter(|days| *days > 0)
                .unwrap_or(DEFAULT_USAGE_ANALYTICS_RANGE_DAYS);
            if range_days > MAX_USAGE_ANALYTICS_RANGE_DAYS {
                return Err(format!(
                    "usage.analytics covers at most {MAX_USAGE_ANALYTICS_RANGE_DAYS} range_days; \
                     got {range_days}"
                ));
            }
            Ok(UsageAnalyticsWindow::Days(range_days))
        }
        _ => {
            Err("usage.analytics needs from_ms and to_ms together; send both or neither".to_owned())
        }
    }
}

pub(super) async fn get_usage_analytics(
    state: &Arc<ServiceState>,
    range_days: Option<i64>,
    from_ms: Option<i64>,
    to_ms: Option<i64>,
    top_apps_limit: Option<i64>,
    recent_sessions_limit: Option<i64>,
) -> Result<Value, String> {
    let top_apps_limit = top_apps_limit.unwrap_or(8);
    let recent_sessions_limit = recent_sessions_limit.unwrap_or(24);
    // Resolved by the Engine at service construction, not from request data.
    let windows_dir = state.windows_dir.clone();
    let query = match analytics_window(range_days, from_ms, to_ms)? {
        UsageAnalyticsWindow::Days(range_days) => db::UsageReadQuery::Analytics {
            range_days,
            top_apps_limit,
            recent_sessions_limit,
            windows_dir,
        },
        UsageAnalyticsWindow::Between { from_ms, to_ms } => db::UsageReadQuery::AnalyticsBetween {
            from_ms,
            to_ms,
            top_apps_limit,
            recent_sessions_limit,
            windows_dir,
        },
    };
    usage_read(state, query).await
}
