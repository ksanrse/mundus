use super::spans_and_title_totals::{later_instant, load_compact_spans};
use super::summary_queries::{
    build_usage_binding_index, load_legacy_app_totals, load_legacy_daily_seconds,
    load_usage_binding_targets, UsageAppTotal,
};
use domain::types::{
    UsageTimeAggregate, UsageTimeBinding, UsageTimeDailyTotal, UsageTimeRangeTotal,
    UsageTimeSummary,
};
use rusqlite::Connection;
use std::collections::HashMap;

#[cfg(test)]
mod tests;

fn empty_usage_time_summary() -> UsageTimeSummary {
    UsageTimeSummary {
        aggregates: Vec::new(),
        daily_totals: Vec::new(),
        per_binding_totals: Vec::new(),
    }
}

/// Bound apps accumulate active time from both sources at once: compact spans
/// for every device and day a `usage_days` row covers, sessions only where they
/// do not. Idle spans add no time, so a total is time the user actually spent in
/// the app.
pub fn load_usage_summary(
    conn: &Connection,
    bindings: &[UsageTimeBinding],
    range_start: Option<&str>,
    range_end: Option<&str>,
) -> Result<UsageTimeSummary, String> {
    let index = build_usage_binding_index(bindings);
    let targets = load_usage_binding_targets(conn, &index)?;
    if targets.is_empty() {
        return Ok(empty_usage_time_summary());
    }
    let range = match (range_start, range_end) {
        (Some(start), Some(end)) => Some((start, end)),
        _ => None,
    };

    let mut totals_by_app: HashMap<String, UsageAppTotal> = HashMap::new();
    for (tracked_app_id, total) in load_legacy_app_totals(conn)? {
        if !targets.contains_key(&tracked_app_id) {
            continue;
        }
        let entry = totals_by_app.entry(tracked_app_id).or_default();
        entry.seconds += total.seconds;
        entry.session_count += total.session_count;
        entry.last_seen = later_instant(entry.last_seen.take(), total.last_seen);
    }

    let mut daily_by_app: HashMap<(String, String), i64> = HashMap::new();
    for span in load_compact_spans(conn, false)? {
        if span.is_collection_down() || !targets.contains_key(&span.app_id) {
            continue;
        }
        let entry = totals_by_app.entry(span.app_id.clone()).or_default();
        let active_seconds = span.active_seconds();
        entry.seconds += active_seconds;
        if !span.is_idle() {
            entry.session_count += 1;
        }
        entry.last_seen = later_instant(entry.last_seen.take(), span.end_instant());
        if let Some((range_start, range_end)) = range {
            let day = span.day.as_str();
            if day >= range_start && day <= range_end && active_seconds > 0 {
                *daily_by_app
                    .entry((span.app_id.clone(), span.day.clone()))
                    .or_insert(0) += active_seconds;
            }
        }
    }

    if let Some((range_start, range_end)) = range {
        for row in load_legacy_daily_seconds(conn, range_start, range_end)? {
            if targets.contains_key(&row.tracked_app_id) {
                *daily_by_app
                    .entry((row.tracked_app_id, row.date))
                    .or_insert(0) += row.seconds;
            }
        }
    }

    let mut aggregates_by_game: HashMap<String, UsageTimeAggregate> = HashMap::new();
    for (tracked_app_id, total) in &totals_by_app {
        let Some(target) = targets.get(tracked_app_id) else {
            continue;
        };
        let entry = aggregates_by_game
            .entry(target.binding_id.clone())
            .or_insert_with(|| UsageTimeAggregate {
                binding_id: target.binding_id.clone(),
                binding_name: target.binding_name.clone(),
                total_seconds: 0,
                session_count: 0,
                last_seen: None,
            });
        entry.total_seconds += total.seconds;
        entry.session_count += total.session_count;
        entry.last_seen = later_instant(entry.last_seen.take(), total.last_seen.clone());
    }
    let mut aggregates = aggregates_by_game.into_values().collect::<Vec<_>>();
    aggregates.sort_by(|left, right| {
        right
            .total_seconds
            .cmp(&left.total_seconds)
            .then_with(|| left.binding_name.cmp(&right.binding_name))
    });

    let mut daily_totals = Vec::new();
    let mut per_binding_totals = Vec::new();
    if range.is_some() {
        let mut daily_totals_by_date: HashMap<String, i64> = HashMap::new();
        let mut per_binding_totals_by_id: HashMap<String, UsageTimeRangeTotal> = HashMap::new();
        for ((tracked_app_id, date), seconds) in &daily_by_app {
            let Some(target) = targets.get(tracked_app_id) else {
                continue;
            };
            *daily_totals_by_date.entry(date.clone()).or_insert(0) += seconds;
            let entry = per_binding_totals_by_id
                .entry(target.binding_id.clone())
                .or_insert_with(|| UsageTimeRangeTotal {
                    binding_id: target.binding_id.clone(),
                    binding_name: target.binding_name.clone(),
                    seconds: 0,
                });
            entry.seconds += seconds;
        }
        daily_totals = daily_totals_by_date
            .into_iter()
            .map(|(date, seconds)| UsageTimeDailyTotal { date, seconds })
            .collect();
        daily_totals.sort_by(|left, right| left.date.cmp(&right.date));

        per_binding_totals = per_binding_totals_by_id.into_values().collect();
        per_binding_totals.sort_by(|left, right| {
            right
                .seconds
                .cmp(&left.seconds)
                .then_with(|| left.binding_name.cmp(&right.binding_name))
        });
    }

    Ok(UsageTimeSummary {
        aggregates,
        daily_totals,
        per_binding_totals,
    })
}
