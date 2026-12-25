//! One tracker tick for the journal tests: the same order `record_tick` uses,
//! with Mundus Core replaced by a flag the test flips.

use super::super::*;
use std::path::Path;
use std::time::Duration;

pub(super) const TICK: Duration = Duration::from_secs(5);
pub(super) const DEVICE: &str = "usage-tracker-device-a";

pub(super) fn timeline_in(dir: &Path) -> UsageTimeline {
    UsageTimeline::with_journal_dir(TICK, dir.to_path_buf())
}

pub(super) fn step(
    timeline: &mut UsageTimeline,
    current: Option<UsageTimelineKey>,
    now_unix: i64,
    store_ok: bool,
) -> Vec<UsageSpanFragment> {
    step_as(timeline, DEVICE, current, now_unix, store_ok)
}

/// Observe, journal, then let the store take what it can. Returns the fragments
/// a healthy store received, in order.
pub(super) fn step_as(
    timeline: &mut UsageTimeline,
    device: &str,
    current: Option<UsageTimelineKey>,
    now_unix: i64,
    store_ok: bool,
) -> Vec<UsageSpanFragment> {
    timeline.attach_journal(device, now_unix);
    timeline.observe(current, now_unix);
    timeline.flush_journal(now_unix, false);
    if !store_ok {
        return Vec::new();
    }
    let mut written = Vec::new();
    while let Some(fragment) = timeline.owed.first().cloned() {
        written.push(fragment);
        timeline.commit();
    }
    if !written.is_empty() {
        timeline.flush_journal(now_unix, true);
    }
    written
}

pub(super) fn ranges(written: &[UsageSpanFragment]) -> Vec<(i64, i64)> {
    written
        .iter()
        .map(|fragment| (fragment.started_at_unix, fragment.ended_at_unix))
        .collect()
}
