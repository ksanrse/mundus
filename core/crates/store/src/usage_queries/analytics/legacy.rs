//! The stored session rows of days no compact history covers.
//!
//! Sessions stopped being written when the tracker started storing spans, so
//! they are the only record of older activity. `LEGACY_SESSIONS_ONLY` is the
//! crate's rule for which rows are still theirs to count: a day a device
//! reported compact spans for is already that device's wall clock, so its
//! sessions for that day would count the same hour twice. Nothing is rewritten.
//!
//! A row belongs to the period by the part of its wall clock the period holds,
//! whichever day it started or ended on, and the time it recorded is split
//! where it crossed midnight or the top of an hour. It stays one session.

use super::accumulator::{StoredSession, Totals};
use super::window::{iso_timestamp, Window, MS_PER_DAY};
use crate::usage_queries::spans_and_title_totals::LEGACY_SESSIONS_ONLY;
use chrono::DateTime;
use rusqlite::{params, Connection};

/// Reads every stored session that still owns part of `window`.
pub(super) fn read(conn: &Connection, window: &Window, totals: &mut Totals) -> Result<(), String> {
    // A session is found by the part of its wall clock the period holds, not by
    // the day it ended on: one that began long before the period, or closed
    // well after it, still has time inside. Stored instants are RFC3339 UTC and
    // so order as text; a day of slack keeps any other offset inside the read,
    // and `trim` decides the exact overlap.
    let floor = iso_timestamp(window.from_ms.saturating_sub(MS_PER_DAY));
    let ceiling = iso_timestamp(window.to_ms.saturating_add(MS_PER_DAY));
    let sql = format!(
        "SELECT id, tracked_app_id, device_id, device_name, platform,
                started_at, ended_at, runtime_ms, foreground_ms, idle_ms,
                window_title, process_name
         FROM usage_sessions
         WHERE started_at < ?2
           AND COALESCE(ended_at, started_at) > ?1
           AND {LEGACY_SESSIONS_ONLY}
         ORDER BY started_at ASC, id ASC"
    );
    let mut statement = conn.prepare(&sql).map_err(|error| error.to_string())?;
    let rows = statement
        .query_map(params![floor, ceiling], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, String>(5)?,
                row.get::<_, Option<String>>(6)?,
                row.get::<_, Option<i64>>(7)?.unwrap_or(0),
                row.get::<_, Option<i64>>(8)?.unwrap_or(0),
                row.get::<_, Option<i64>>(9)?.unwrap_or(0),
                row.get::<_, Option<String>>(10)?,
                row.get::<_, String>(11)?,
            ))
        })
        .map_err(|error| error.to_string())?;

    for row in rows {
        let (
            id,
            app_id,
            device_id,
            device_name,
            platform,
            started_at,
            ended_at,
            runtime_ms,
            foreground_ms,
            idle_ms,
            title,
            process_name,
        ) = row.map_err(|error| error.to_string())?;
        if app_id.trim().is_empty() {
            continue;
        }
        let Some(started_ms) = parse_instant(&started_at) else {
            continue;
        };
        let ended_ms = ended_at
            .as_deref()
            .and_then(parse_instant)
            .unwrap_or(started_ms);
        let Some((start_ms, end_ms)) = trim(started_ms, ended_ms, window) else {
            continue;
        };
        // The row recorded one length; the part inside the period keeps the
        // same share of every duration it carries.
        let owned = end_ms.saturating_sub(start_ms);
        let recorded = ended_ms.saturating_sub(started_ms);
        totals.push_session(StoredSession {
            id,
            device_id,
            device_name,
            platform,
            app_id,
            process_name,
            title: title.filter(|value| !value.trim().is_empty()),
            start_ms,
            end_ms,
            runtime_ms: prorate(runtime_ms, owned, recorded),
            foreground_ms: prorate(foreground_ms, owned, recorded),
            idle_ms: prorate(idle_ms, owned, recorded),
        });
    }
    Ok(())
}

/// The part of a stored session the period holds. A session the tracker never
/// closed carries no duration; it is an instant, and only the period decides
/// whether it is inside.
fn trim(started_ms: i64, ended_ms: i64, window: &Window) -> Option<(i64, i64)> {
    if ended_ms <= started_ms {
        let inside = started_ms >= window.from_ms && started_ms < window.to_ms;
        return inside.then_some((started_ms, started_ms));
    }
    window.clip(started_ms, ended_ms)
}

/// The share of a stored session that lies inside the period, applied to each
/// duration it recorded. Wall clock is all the row offers, so a session that
/// crosses the edge of the period is split by the same ratio as its own length.
fn prorate(value_ms: i64, kept_ms: i64, recorded_ms: i64) -> i64 {
    if recorded_ms <= 0 || kept_ms >= recorded_ms {
        return value_ms;
    }
    i64::try_from((i128::from(value_ms) * i128::from(kept_ms)) / i128::from(recorded_ms))
        .unwrap_or(i64::MAX)
}

fn parse_instant(text: &str) -> Option<i64> {
    DateTime::parse_from_rfc3339(text.trim())
        .ok()
        .map(|instant| instant.timestamp_millis())
}
