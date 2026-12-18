//! One timeline item narrowed to what the Activity page reads, and the clip
//! that fits it inside the requested range.

use serde_json::Value;

use super::Range;

/// One span, narrowed to what this page reads: no device, no title.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Span {
    pub(super) start_ms: i64,
    pub(super) end_ms: i64,
    pub(super) idle: bool,
    /// The span marks a period when collection was not running. Gap markers
    /// carry no usage time; they are surfaced so the page can say "collection
    /// was down here" instead of showing an unexplained hole.
    pub(super) collection_down: bool,
}

/// The chart's columns: one per UTC day for a short range, one per UTC month
pub(super) fn span(day_start_ms: i64, item: &Value) -> Option<Span> {
    let start_second = item.get("startSecond").and_then(Value::as_i64)?;
    let duration_seconds = item.get("durationSeconds").and_then(Value::as_i64)?;
    if start_second < 0 || duration_seconds <= 0 {
        return None;
    }
    let idle = item.get("idle").and_then(Value::as_bool).unwrap_or(false);
    let collection_down = item
        .get("collectionDown")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let start_ms = day_start_ms + start_second * 1_000;
    Some(Span {
        start_ms,
        end_ms: start_ms + duration_seconds * 1_000,
        idle,
        collection_down,
    })
}

/// The part of a span that lies inside the range.
pub(super) fn clip(span: Span, range: &Range) -> Option<Span> {
    let start_ms = span.start_ms.max(range.from_ms);
    let end_ms = span.end_ms.min(range.to_ms);
    (end_ms > start_ms).then_some(Span {
        start_ms,
        end_ms,
        idle: span.idle,
        collection_down: span.collection_down,
    })
}
