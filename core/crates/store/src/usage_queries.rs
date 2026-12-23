use serde_json::Value;

mod analytics;
mod app_labels;
pub use app_labels::load_app_labels;
mod linked_app_usage;
mod process_projection;
mod process_queries;
mod spans_and_title_totals;
mod summary;
mod summary_queries;
mod timeline;

pub use analytics::{load_usage_analytics, load_usage_analytics_between};
pub use linked_app_usage::{summarize_linked_app_usage, LinkedAppUsageSummary};
pub use process_projection::{canonical_app_key, is_system_path, merge_top_apps};
pub use process_queries::{list_recent_usage_processes, search_usage_processes};
pub use spans_and_title_totals::{get_usage_title_total, upsert_usage_span};
pub use summary::load_usage_summary;
pub use timeline::{load_usage_timeline, load_usage_timeline_range, DEFAULT_USAGE_TIMELINE_LIMIT};

pub(super) fn payload_strings(payload: &Value, key: &str) -> Vec<String> {
    payload
        .get(key)
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

pub(super) fn payload_spans(payload: &Value) -> Vec<Vec<i64>> {
    payload
        .get("s")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_array)
                .filter_map(|span| span.iter().map(Value::as_i64).collect::<Option<Vec<_>>>())
                .filter(|span| span.len() == 5 && span[1] > 0)
                .collect()
        })
        .unwrap_or_default()
}

pub(super) fn dictionary_index(values: &mut Vec<String>, value: &str) -> i64 {
    if let Some(index) = values.iter().position(|item| item == value) {
        index as i64
    } else {
        values.push(value.to_string());
        (values.len() - 1) as i64
    }
}

pub(super) fn merge_usage_spans(mut spans: Vec<Vec<i64>>) -> Vec<Vec<i64>> {
    spans.sort_by_key(|span| span[0]);
    let mut merged: Vec<Vec<i64>> = Vec::with_capacity(spans.len());
    for span in spans {
        if let Some(previous) = merged.last_mut() {
            let previous_end = previous[0].saturating_add(previous[1]);
            if previous[2..] == span[2..] && span[0] <= previous_end {
                let span_end = span[0].saturating_add(span[1]);
                previous[1] = previous[1].max(span_end.saturating_sub(previous[0]));
                continue;
            }
        }
        merged.push(span);
    }
    merged
}

#[cfg(test)]
mod tests {
    use super::merge_usage_spans;

    /// A span is `[start, duration, app index, title index, flags]`.
    /// Flag bit 2 (value 4) marks a collection-down gap marker.
    const GAP: i64 = 4;

    #[test]
    fn gap_markers_never_merge_into_usage_spans() {
        // A usage span and an adjacent gap marker share an edge but differ in
        // app index and flags, so they stay separate rows.
        let spans = vec![
            vec![0, 60, 0, 0, 0],     // usage: app 0, flags 0
            vec![60, 30, 1, -1, GAP], // gap marker: sentinel app, flags 4
            vec![90, 60, 0, 0, 0],    // usage resumes: app 0, flags 0
        ];
        let merged = merge_usage_spans(spans);
        assert_eq!(merged.len(), 3, "gap marker must not merge: {merged:?}");
        assert_eq!(merged[1][4], GAP);
    }

    #[test]
    fn adjacent_gap_markers_merge_into_one() {
        // Two gap markers of the same sentinel app and flags that touch merge
        // into one, the same way adjacent usage fragments of one state do.
        let spans = vec![vec![0, 30, 1, -1, GAP], vec![30, 30, 1, -1, GAP]];
        let merged = merge_usage_spans(spans);
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0], vec![0, 60, 1, -1, GAP]);
    }

    #[test]
    fn a_gap_marker_does_not_bridge_two_usage_spans() {
        // Usage, gap, usage of the same app: the gap marker sits between them
        // and neither usage span reaches across it.
        let spans = vec![
            vec![0, 60, 0, 0, 0],
            vec![60, 30, 1, -1, GAP],
            vec![90, 60, 0, 0, 0],
        ];
        let merged = merge_usage_spans(spans);
        assert_eq!(merged.len(), 3);
        // The two usage spans stay separate: the gap is not usage time.
        assert_eq!(merged[0][1], 60);
        assert_eq!(merged[2][1], 60);
    }
}
