//! `usage.analytics` — what one period adds up to.
//!
//! Time comes from the compact spans the tracker stores in `usage_days`: the
//! same rows `usage.timeline` pages through, read here as one pass over the
//! period instead of one day per call. Idle time is the span's own flag and is
//! counted apart, never as time in the app. Every span is clipped to the
//! period, so a stretch that began before it counts only for the part inside
//! and one that runs past its end stops there.
//!
//! Stored sessions predate that record. They are read where no compact span
//! covers the same instant, so a device migrating from sessions to spans keeps
//! its older history without counting any hour twice.

mod accumulator;
mod legacy;
mod report;
mod spans;
mod split;
mod window;

#[cfg(test)]
mod tests;

use super::spans_and_title_totals::clamp_positive_i64;
use accumulator::Totals;
use domain::types::UsageAnalyticsSnapshot;
use rusqlite::Connection;
use window::Window;

/// Reads the answer for `range_days` whole UTC days, the last one being today.
///
/// `windows_dir` is the real OS system dir (resolved engine-side via
/// `GetSystemWindowsDirectoryW`); `None` marks nothing as system — kernel must
/// not guess host paths from the environment.
pub fn load_usage_analytics(
    conn: &Connection,
    range_days: i64,
    top_apps_limit: i64,
    recent_sessions_limit: i64,
    windows_dir: Option<&str>,
) -> Result<UsageAnalyticsSnapshot, String> {
    let range_days = clamp_positive_i64(range_days, 21);
    let period = Window::trailing_utc_days(range_days);
    load_usage_analytics_between(
        conn,
        period.from_ms,
        period.to_ms,
        top_apps_limit,
        recent_sessions_limit,
        windows_dir,
    )
}

/// The answer for an exact period: `from_ms` is inside it, `to_ms` is not.
///
/// Callers that know the instants they want — a local calendar range, a
/// drilldown around one stretch — ask here instead of counting days back from
/// today.
pub fn load_usage_analytics_between(
    conn: &Connection,
    from_ms: i64,
    to_ms: i64,
    top_apps_limit: i64,
    recent_sessions_limit: i64,
    windows_dir: Option<&str>,
) -> Result<UsageAnalyticsSnapshot, String> {
    let period = Window::new(from_ms, to_ms)?;
    let top_apps_limit = clamp_positive_i64(top_apps_limit, 8);
    let mut totals = Totals::new(recent_sessions_cap(recent_sessions_limit));
    spans::read(conn, &period, &mut totals)?;
    legacy::read(conn, &period, &mut totals)?;
    report::build(conn, &period, totals, top_apps_limit, windows_dir)
}

/// The recent-session list is a preview of the newest stretches, not an export:
/// a request above the cap returns the cap.
fn recent_sessions_cap(recent_sessions_limit: i64) -> usize {
    let requested = clamp_positive_i64(recent_sessions_limit, 24);
    usize::try_from(requested.min(accumulator::MAX_RECENT_SESSIONS)).unwrap_or(1)
}
