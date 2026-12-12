use super::{dictionary_index, merge_usage_spans, payload_spans, payload_strings};
use domain::types::{UsageDay, UsageSpanWrite, UsageTitleTotal};
use rusqlite::Connection;
use serde_json::json;

mod compact_days;
mod untitled_replay;
pub(in crate::usage_queries) use compact_days::{
    later_instant, load_compact_spans, CompactSpan, LEGACY_SESSIONS_ONLY,
};
use untitled_replay::uncovered_seconds;

fn upsert_usage_day_fragment(
    conn: &Connection,
    write: &UsageSpanWrite,
    day: &str,
    day_start_unix: i64,
    fragment_start: i64,
    fragment_end: i64,
) -> Result<UsageDay, String> {
    let id = format!("usage-day:{}:{day}", write.device_id);
    let mut usage_day = crate::usage::load_usage_day(conn, &id)?.unwrap_or_else(|| UsageDay {
        id,
        device_id: write.device_id.clone(),
        day: day.to_string(),
        payload_json: json!({ "a": [], "t": [], "s": [] }),
        updated_at: write.updated_at.clone(),
    });
    let mut apps = payload_strings(&usage_day.payload_json, "a");
    let mut titles = payload_strings(&usage_day.payload_json, "t");
    let mut spans = payload_spans(&usage_day.payload_json);
    let start_second = fragment_start.saturating_sub(day_start_unix);
    let duration_seconds = fragment_end.saturating_sub(fragment_start);
    if write.window_title.is_none() {
        // A replayed range arrives without its title, so it adds only the
        // seconds the day does not already hold — see `untitled_replay`.
        let ranges = uncovered_seconds(
            &spans,
            start_second,
            start_second.saturating_add(duration_seconds),
        );
        if !ranges.is_empty() {
            let app_index = dictionary_index(&mut apps, &write.tracked_app_id);
            for (from, to) in ranges {
                spans.push(vec![
                    from,
                    to.saturating_sub(from),
                    app_index,
                    -1,
                    write.flags,
                ]);
            }
        }
    } else {
        let app_index = dictionary_index(&mut apps, &write.tracked_app_id);
        let title_index = write
            .window_title
            .as_deref()
            .map(|title| dictionary_index(&mut titles, title))
            .unwrap_or(-1);
        let replacement = vec![
            start_second,
            duration_seconds,
            app_index,
            title_index,
            write.flags,
        ];
        if let Some(existing) = spans
            .iter_mut()
            .find(|span| span[0] == start_second && span[2] == app_index)
        {
            *existing = replacement;
        } else {
            spans.push(replacement);
        }
    }
    usage_day.payload_json = json!({
        "a": apps,
        "t": titles,
        "s": merge_usage_spans(spans),
    });
    usage_day.updated_at.clone_from(&write.updated_at);
    crate::usage::upsert_usage_day(conn, &usage_day)?;
    Ok(usage_day)
}

pub fn upsert_usage_span(
    conn: &Connection,
    write: &UsageSpanWrite,
) -> Result<Vec<UsageDay>, String> {
    if write.ended_at_unix <= write.started_at_unix {
        return Ok(Vec::new());
    }
    let mut cursor = write.started_at_unix;
    let mut days = Vec::new();
    while cursor < write.ended_at_unix {
        let date = chrono::DateTime::from_timestamp(cursor, 0)
            .ok_or_else(|| format!("invalid usage span timestamp: {cursor}"))?
            .date_naive();
        let day = date.format("%Y-%m-%d").to_string();
        let day_start_unix = date
            .and_hms_opt(0, 0, 0)
            .ok_or_else(|| format!("invalid usage day: {day}"))?
            .and_utc()
            .timestamp();
        let fragment_end = write
            .ended_at_unix
            .min(day_start_unix.saturating_add(86_400));
        days.push(upsert_usage_day_fragment(
            conn,
            write,
            &day,
            day_start_unix,
            cursor,
            fragment_end,
        )?);
        cursor = fragment_end;
    }
    Ok(days)
}

/// Time behind window titles that match `query`. Only compact days carry
/// titles, so this reads spans. A private span resolves to no title at all, so
/// its text can never be matched or measured through this query.
pub fn get_usage_title_total(conn: &Connection, query: &str) -> Result<UsageTitleTotal, String> {
    let query = query.trim().to_lowercase();
    let mut total = UsageTitleTotal {
        active_seconds: 0,
        idle_seconds: 0,
    };
    if query.is_empty() {
        return Ok(total);
    }
    for span in load_compact_spans(conn, true)? {
        let Some(title) = span.title.as_deref() else {
            continue;
        };
        if !title.to_lowercase().contains(&query) {
            continue;
        }
        if span.is_idle() {
            total.idle_seconds = total.idle_seconds.saturating_add(span.duration_seconds);
        } else {
            total.active_seconds = total.active_seconds.saturating_add(span.duration_seconds);
        }
    }
    Ok(total)
}

pub(super) fn clamp_positive_i64(value: i64, fallback: i64) -> i64 {
    if value > 0 {
        value
    } else {
        fallback
    }
}
