//! Compact usage days: one row per device and UTC day, holding the app and
//! title dictionaries plus spans as offsets from that day's midnight. Current
//! trackers write only `tracked_apps` and `usage_days`, so every reader that
//! used to sum `usage_sessions` reads its active time here instead.

use crate::usage_queries::{payload_spans, payload_strings};
use rusqlite::Connection;
use serde_json::Value;

#[cfg(test)]
mod tests;

/// Flag bit 0 — the span is idle, not time the user spent in the app.
const IDLE_FLAG: i64 = 1;
/// Flag bit 1 — the span is private; its title is never reported.
const PRIVATE_FLAG: i64 = 1 << 1;
/// Flag bit 2 — the span marks a period when collection was not running.
/// It carries no usage time; it exists so the dashboard can say "collection
/// was down here" instead of showing an unexplained gap. Gap markers never
/// count as active or idle time.
const COLLECTION_DOWN_FLAG: i64 = 1 << 2;

/// A stored span is an offset from its own UTC day's midnight, so no span can
/// reach past it.
const SECONDS_PER_UTC_DAY: i64 = 86_400;

/// Restricts a `usage_sessions` query to rows no compact day covers. A device
/// that reported a `usage_days` row for a day owns that day: its sessions for
/// the same day are the same wall clock already stored as spans. Splice this
/// into a `WHERE` clause; it takes no parameters.
///
/// The day a device's compact history begins is where that rule would drop
/// history the compact record never held, because coverage usually starts
/// mid-day: a session that closed at or before that day's first interval
/// cannot overlap anything stored as spans, so it stays. Everything else on a
/// covered day stays the compact record's — the same wall clock stored twice, a
/// session still open, one that ran into the first interval, one that closed
/// inside the second that interval begins on, and every session of a later
/// covered day.
///
/// So the exception asks three questions of one session: is it closed, did it
/// end on its device's earliest compact day, and did that day's earliest
/// interval start at or after its end. Each is an index lookup on `(device_id,
/// day)`; only the last reads a payload, and only for the sessions of that one
/// day.
///
/// A day's `$.s` is written sorted by start, so its first element is the day's
/// earliest interval and `$.s[0][0]` is that interval's offset; the `86399`
/// bound is the last second a start can fall on, and it also rejects a first
/// element that is not a number. The first day of a device has to carry a
/// readable interval to open coverage at all: a broken or empty first payload
/// keeps its sessions hidden instead of guessing a boundary.
pub(in crate::usage_queries) const LEGACY_SESSIONS_ONLY: &str = "(
    NOT EXISTS (
        SELECT 1
          FROM usage_days AS covered
         WHERE covered.device_id = usage_sessions.device_id
           AND covered.day >= SUBSTR(usage_sessions.started_at, 1, 10)
           AND covered.day <= SUBSTR(
               COALESCE(usage_sessions.ended_at, usage_sessions.started_at), 1, 10)
    )
    OR (
        usage_sessions.ended_at IS NOT NULL
        AND (SELECT MIN(earliest.day)
               FROM usage_days AS earliest
              WHERE earliest.device_id = usage_sessions.device_id
            ) = SUBSTR(usage_sessions.ended_at, 1, 10)
        AND EXISTS (
            SELECT 1
              FROM usage_days AS first_day
             WHERE first_day.device_id = usage_sessions.device_id
               AND first_day.day = SUBSTR(usage_sessions.ended_at, 1, 10)
               AND json_valid(first_day.payload_json)
               AND json_extract(first_day.payload_json, '$.s[0][0]') BETWEEN 0 AND 86399
               AND julianday(usage_sessions.started_at) < julianday(usage_sessions.ended_at)
               AND julianday(usage_sessions.ended_at) <= julianday(
                   first_day.day, json_extract(first_day.payload_json, '$.s[0][0]') || ' seconds')
        )
    )
)";

/// One compact span resolved against the dictionaries of its own day row.
/// `title` is `Some` only when the reader asked for titles and the span is not
/// private.
pub(in crate::usage_queries) struct CompactSpan {
    /// UTC date the span belongs to, `YYYY-MM-DD`.
    pub(in crate::usage_queries) day: String,
    pub(in crate::usage_queries) app_id: String,
    pub(in crate::usage_queries) start_second: i64,
    pub(in crate::usage_queries) duration_seconds: i64,
    pub(in crate::usage_queries) flags: i64,
    pub(in crate::usage_queries) title: Option<String>,
}

impl CompactSpan {
    pub(in crate::usage_queries) fn is_idle(&self) -> bool {
        self.flags & IDLE_FLAG != 0
    }

    /// The span marks a period when collection was not running. Gap markers
    /// carry no usage time and are excluded from every total.
    pub(in crate::usage_queries) fn is_collection_down(&self) -> bool {
        self.flags & COLLECTION_DOWN_FLAG != 0
    }

    /// Seconds the user actually spent here — focused and not idle. The compact
    /// counterpart of `usage_sessions.foreground_ms`. Gap markers contribute
    /// nothing: they mark downtime, they are not usage.
    pub(in crate::usage_queries) fn active_seconds(&self) -> i64 {
        if self.is_idle() || self.is_collection_down() {
            0
        } else {
            self.duration_seconds
        }
    }

    /// End of the span as the RFC3339 instant sessions store, so timestamps from
    /// both sources compare lexicographically.
    pub(in crate::usage_queries) fn end_instant(&self) -> Option<String> {
        let day_start = chrono::NaiveDate::parse_from_str(&self.day, "%Y-%m-%d")
            .ok()?
            .and_hms_opt(0, 0, 0)?
            .and_utc()
            .timestamp();
        let end = day_start
            .checked_add(self.start_second)?
            .checked_add(self.duration_seconds)?;
        Some(
            chrono::DateTime::from_timestamp(end, 0)?
                .format("%Y-%m-%dT%H:%M:%S%.3fZ")
                .to_string(),
        )
    }
}

/// Every stored compact span, decoded against its own day row's dictionaries.
/// One query for the whole store: callers aggregate in memory rather than ask
/// per app, device or day. Spans `usage.timeline` would skip — wrong arity, a
/// non-positive duration, a range outside the day, an app index without a
/// dictionary entry — are skipped here too.
pub(in crate::usage_queries) fn load_compact_spans(
    conn: &Connection,
    include_titles: bool,
) -> Result<Vec<CompactSpan>, String> {
    let mut statement = conn
        .prepare("SELECT day, payload_json FROM usage_days ORDER BY day ASC")
        .map_err(|error| error.to_string())?;
    let rows = statement
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })
        .map_err(|error| error.to_string())?;

    let mut spans = Vec::new();
    for row in rows {
        let (day, payload_json) = row.map_err(|error| error.to_string())?;
        let payload: Value = serde_json::from_str(&payload_json).unwrap_or(Value::Null);
        let apps = payload_strings(&payload, "a");
        let titles = payload_strings(&payload, "t");
        for raw in payload_spans(&payload) {
            let [start_second, duration_seconds, app_index, title_index, flags] = raw[..] else {
                continue;
            };
            if start_second < 0
                || start_second.saturating_add(duration_seconds) > SECONDS_PER_UTC_DAY
            {
                continue;
            }
            let Some(app_id) = usize::try_from(app_index)
                .ok()
                .and_then(|index| apps.get(index))
                .map(|app_id| app_id.trim())
                .filter(|app_id| !app_id.is_empty())
            else {
                continue;
            };
            let title = if include_titles && flags & PRIVATE_FLAG == 0 {
                usize::try_from(title_index)
                    .ok()
                    .and_then(|index| titles.get(index))
                    .filter(|title| !title.trim().is_empty())
                    .cloned()
            } else {
                None
            };
            spans.push(CompactSpan {
                day: day.clone(),
                app_id: app_id.to_string(),
                start_second,
                duration_seconds,
                flags,
                title,
            });
        }
    }
    Ok(spans)
}

/// Later of two RFC3339 instants. Both sources store the same shape, so the
/// comparison is chronological.
pub(in crate::usage_queries) fn later_instant(
    current: Option<String>,
    candidate: Option<String>,
) -> Option<String> {
    match (current, candidate) {
        (Some(current), Some(candidate)) => Some(current.max(candidate)),
        (None, candidate) => candidate,
        (current, None) => current,
    }
}
