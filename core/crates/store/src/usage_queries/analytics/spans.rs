//! Reading the compact spans of `usage_days` for one period.
//!
//! A day row carries three dictionaries — `a` apps, `t` titles, `s` spans — and
//! the spans address them by index. Dictionaries are resolved inside the
//! payload of the row they came with, so the same index on two devices never
//! mixes apps or titles.

use super::accumulator::{Slice, Totals};
use super::window::{ms_from_seconds, parse_day_start_ms, Window};
use rusqlite::{params, Connection};
use serde_json::Value;

const SECONDS_PER_UTC_DAY: i64 = 86_400;
const IDLE_FLAG: i64 = 1;
const PRIVATE_FLAG: i64 = 1 << 1;

/// One stored span, still pointing into its own day payload.
struct CompactSpan<'a> {
    app_id: &'a str,
    start_second: i64,
    duration_seconds: i64,
    idle: bool,
    title: Option<&'a str>,
}

/// Reads one stored span against the dictionaries of its own day payload.
/// `None` means the span cannot be reported safely: wrong arity, non-numeric
/// fields, a duration that does not fit inside the UTC day, or an app index
/// without a dictionary entry.
///
/// A private span never yields its title: the flag is the person's own request
/// that the window stay unnamed, and a span that outlives its session must
/// honour it.
fn decode<'a>(payload: &'a Value, raw: &Value) -> Option<CompactSpan<'a>> {
    let fields = raw.as_array()?;
    if fields.len() != 5 {
        return None;
    }
    let start_second = fields[0].as_i64()?;
    let duration_seconds = fields[1].as_i64()?;
    let app_index = usize::try_from(fields[2].as_i64()?).ok()?;
    let title_index = fields[3].as_i64()?;
    let flags = fields[4].as_i64()?;
    if start_second < 0 || duration_seconds <= 0 {
        return None;
    }
    if start_second.checked_add(duration_seconds)? > SECONDS_PER_UTC_DAY {
        return None;
    }
    let app_id = payload
        .get("a")?
        .as_array()?
        .get(app_index)?
        .as_str()?
        .trim();
    if app_id.is_empty() {
        return None;
    }
    let title = if flags & PRIVATE_FLAG != 0 {
        None
    } else {
        usize::try_from(title_index)
            .ok()
            .and_then(|index| payload.get("t")?.as_array()?.get(index)?.as_str())
            .filter(|title| !title.trim().is_empty())
    };
    Some(CompactSpan {
        app_id,
        start_second,
        duration_seconds,
        idle: flags & IDLE_FLAG != 0,
        title,
    })
}

/// Adds every stored span inside `window` to `totals`, one day row at a time.
pub(super) fn read(conn: &Connection, window: &Window, totals: &mut Totals) -> Result<(), String> {
    let mut statement = conn
        .prepare(
            "SELECT device_id, day, payload_json
             FROM usage_days
             WHERE day BETWEEN ?1 AND ?2
             ORDER BY day ASC, device_id ASC",
        )
        .map_err(|error| error.to_string())?;
    let rows = statement
        .query_map(params![window.first_day(), window.last_day()], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
            ))
        })
        .map_err(|error| error.to_string())?;

    for row in rows {
        let (device_id, day, payload_json) = row.map_err(|error| error.to_string())?;
        let Some(day_start_ms) = parse_day_start_ms(&day) else {
            continue;
        };
        // A payload this reader cannot parse is one device's day, not the whole
        // answer: the rest of the period still reads.
        let Ok(payload) = serde_json::from_str::<Value>(&payload_json) else {
            continue;
        };
        let mut spans = payload
            .get("s")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|raw| decode(&payload, raw))
            .collect::<Vec<_>>();
        spans.sort_by(|left, right| {
            (left.start_second, left.app_id).cmp(&(right.start_second, right.app_id))
        });
        for span in spans {
            let start_ms = day_start_ms.saturating_add(ms_from_seconds(span.start_second));
            let end_ms = start_ms.saturating_add(ms_from_seconds(span.duration_seconds));
            let Some((start_ms, end_ms)) = window.clip(start_ms, end_ms) else {
                continue;
            };
            totals.push_span(Slice {
                device_id: device_id.clone(),
                app_id: span.app_id.to_string(),
                day: day.clone(),
                start_ms,
                end_ms,
                idle: span.idle,
                title: span.title.map(str::to_owned),
            });
        }
    }
    Ok(())
}
