use domain::types::{UsageTimeline, UsageTimelineItem};
use rusqlite::{params, Connection};
use serde_json::Value;

/// Page size a caller gets when it does not ask for one.
pub const DEFAULT_USAGE_TIMELINE_LIMIT: i64 = 200;
/// Hard ceiling on one response: the timeline is a read, not an export.
const MAX_USAGE_TIMELINE_LIMIT: i64 = 1_000;
/// The widest range `usage.timeline.range` answers: three years plus a margin,
/// the same bound the Activity page puts on its own ranges.
const MAX_RANGE_DAYS: i64 = 1_100;

const SECONDS_PER_UTC_DAY: i64 = 86_400;
const IDLE_FLAG: i64 = 1;
const PRIVATE_FLAG: i64 = 1 << 1;
/// Flag bit 2 — the span marks a period when collection was not running.
/// It carries no usage time; the dashboard renders it as a gap marker.
const COLLECTION_DOWN_FLAG: i64 = 1 << 2;

struct TimelineSpan {
    device_id: String,
    app_id: String,
    start_second: i64,
    duration_seconds: i64,
    flags: i64,
    title: Option<String>,
}

fn validate_day(day: &str) -> Result<(), String> {
    let exact = chrono::NaiveDate::parse_from_str(day, "%Y-%m-%d")
        .ok()
        .is_some_and(|date| date.format("%Y-%m-%d").to_string() == day);
    if exact {
        Ok(())
    } else {
        Err(format!(
            "usage.timeline day must be an exact UTC date in YYYY-MM-DD form, got '{day}'"
        ))
    }
}

fn validate_page(offset: i64, limit: i64) -> Result<(), String> {
    if offset < 0 {
        return Err(format!(
            "usage.timeline offset must be zero or greater, got {offset}"
        ));
    }
    if !(1..=MAX_USAGE_TIMELINE_LIMIT).contains(&limit) {
        return Err(format!(
            "usage.timeline limit must be between 1 and {MAX_USAGE_TIMELINE_LIMIT}, got {limit}"
        ));
    }
    Ok(())
}

/// Reads one stored span against the dictionaries of its own day payload.
/// `None` means the span cannot be reported safely: wrong arity, non-numeric
/// fields, a duration that does not fit inside the UTC day, or an app index
/// without a dictionary entry.
fn decode_span(
    device_id: &str,
    payload: &Value,
    raw: &Value,
    include_titles: bool,
) -> Option<TimelineSpan> {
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
    let end_second = start_second.checked_add(duration_seconds)?;
    if end_second > SECONDS_PER_UTC_DAY {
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
    let private = flags & PRIVATE_FLAG != 0;
    let title = if include_titles && !private {
        usize::try_from(title_index)
            .ok()
            .and_then(|index| payload.get("t")?.as_array()?.get(index)?.as_str())
            .filter(|title| !title.trim().is_empty())
            .map(str::to_owned)
    } else {
        None
    };
    Some(TimelineSpan {
        device_id: device_id.to_string(),
        app_id: app_id.to_string(),
        start_second,
        duration_seconds,
        flags,
        title,
    })
}

/// Chronological page of compact spans for one UTC day. Each device resolves
/// its own `a`/`t` dictionaries, so equal indices across devices never mix.
/// The offset is an index into the ordered snapshot of the day as it is now —
/// a concurrent write can move items between pages.
pub fn load_usage_timeline(
    conn: &Connection,
    day: &str,
    device_id: Option<&str>,
    offset: i64,
    limit: i64,
    include_titles: bool,
) -> Result<UsageTimeline, String> {
    validate_day(day)?;
    validate_page(offset, limit)?;

    let mut statement = conn
        .prepare(
            "SELECT device_id, payload_json
             FROM usage_days
             WHERE day = ?1 AND (?2 IS NULL OR device_id = ?2)
             ORDER BY device_id ASC",
        )
        .map_err(|error| error.to_string())?;
    let rows = statement
        .query_map(params![day, device_id], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })
        .map_err(|error| error.to_string())?;

    let mut spans = Vec::new();
    for row in rows {
        let (device, payload_json) = row.map_err(|error| error.to_string())?;
        let payload: Value = serde_json::from_str(&payload_json).unwrap_or(Value::Null);
        let Some(raw_spans) = payload.get("s").and_then(Value::as_array) else {
            continue;
        };
        for raw in raw_spans {
            if let Some(span) = decode_span(&device, &payload, raw, include_titles) {
                spans.push(span);
            }
        }
    }

    spans.sort_by(|left, right| {
        (
            left.start_second,
            left.device_id.as_str(),
            left.app_id.as_str(),
        )
            .cmp(&(
                right.start_second,
                right.device_id.as_str(),
                right.app_id.as_str(),
            ))
    });

    let total = spans.len();
    let start = usize::try_from(offset).unwrap_or(usize::MAX);
    let limit = usize::try_from(limit).unwrap_or_default();
    let items = spans
        .into_iter()
        .skip(start)
        .take(limit)
        .map(|span| UsageTimelineItem {
            device_id: span.device_id,
            app_id: span.app_id,
            start_second: span.start_second,
            duration_seconds: span.duration_seconds,
            idle: span.flags & IDLE_FLAG != 0,
            private: span.flags & PRIVATE_FLAG != 0,
            collection_down: span.flags & COLLECTION_DOWN_FLAG != 0,
            title: span.title,
        })
        .collect::<Vec<_>>();
    let consumed = start.saturating_add(items.len());
    let next_offset = (consumed < total)
        .then(|| i64::try_from(consumed).ok())
        .flatten();

    Ok(UsageTimeline {
        day: day.to_string(),
        items,
        next_offset,
    })
}

/// Every stored day between `from_day` and `to_day`, both ends included: one
/// query for a whole range, because a page that shows a year cannot pay a
/// round trip per day (a year of single-day reads ran to ten seconds).
///
/// A day is one row per device, and its spans are read whole: the tracker
/// writes compacted intervals, so a day is tens of rows, not thousands, and a
/// page that clipped them would undercount its own totals.
pub fn load_usage_timeline_range(
    conn: &Connection,
    from_day: &str,
    to_day: &str,
    device_id: Option<&str>,
    include_titles: bool,
) -> Result<Vec<UsageTimeline>, String> {
    validate_day(from_day)?;
    validate_day(to_day)?;
    if from_day > to_day {
        return Err(format!(
            "usage.timeline.range needs from_day <= to_day, got '{from_day}' and '{to_day}'"
        ));
    }
    let width = (chrono::NaiveDate::parse_from_str(to_day, "%Y-%m-%d")
        .map_err(|error| error.to_string())?
        - chrono::NaiveDate::parse_from_str(from_day, "%Y-%m-%d")
            .map_err(|error| error.to_string())?)
    .num_days();
    if width >= MAX_RANGE_DAYS {
        return Err(format!(
            "usage.timeline.range spans {width} days; the limit is {MAX_RANGE_DAYS}"
        ));
    }

    let mut statement = conn
        .prepare(
            "SELECT day, device_id, payload_json
             FROM usage_days
             WHERE day >= ?1 AND day <= ?2 AND (?3 IS NULL OR device_id = ?3)
             ORDER BY day ASC, device_id ASC",
        )
        .map_err(|error| error.to_string())?;
    let rows = statement
        .query_map(params![from_day, to_day, device_id], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
            ))
        })
        .map_err(|error| error.to_string())?;

    let mut days: Vec<UsageTimeline> = Vec::new();
    for row in rows {
        let (day, device, payload_json) = row.map_err(|error| error.to_string())?;
        let payload: Value = serde_json::from_str(&payload_json).unwrap_or(Value::Null);
        let Some(raw_spans) = payload.get("s").and_then(Value::as_array) else {
            continue;
        };
        let items = raw_spans
            .iter()
            .filter_map(|raw| decode_span(&device, &payload, raw, include_titles))
            .map(|span| UsageTimelineItem {
                device_id: span.device_id,
                app_id: span.app_id,
                start_second: span.start_second,
                duration_seconds: span.duration_seconds,
                idle: span.flags & IDLE_FLAG != 0,
                private: span.flags & PRIVATE_FLAG != 0,
                collection_down: span.flags & COLLECTION_DOWN_FLAG != 0,
                title: span.title,
            })
            .collect::<Vec<_>>();
        if items.is_empty() {
            continue;
        }
        match days.last_mut() {
            Some(timeline) if timeline.day == day => timeline.items.extend(items),
            _ => days.push(UsageTimeline {
                day,
                items,
                next_offset: None,
            }),
        }
    }

    for timeline in &mut days {
        timeline.items.sort_by(|left, right| {
            (
                left.start_second,
                left.device_id.as_str(),
                left.app_id.as_str(),
            )
                .cmp(&(
                    right.start_second,
                    right.device_id.as_str(),
                    right.app_id.as_str(),
                ))
        });
    }
    Ok(days)
}
