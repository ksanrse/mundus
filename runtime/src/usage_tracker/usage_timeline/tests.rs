//! State-machine tests for the foreground usage timeline.

use super::*;

#[test]
fn resuming_between_samples_does_not_charge_a_short_pause() {
    let mut timeline = UsageTimeline::new(std::time::Duration::from_secs(5));
    let key = app("editor");
    tick(&mut timeline, Some(key.clone()), 100, true);
    tick(&mut timeline, Some(key.clone()), 105, true);
    timeline.interrupt();
    timeline.interrupt();
    assert_eq!(
        ranges(&tick(&mut timeline, Some(key), 120, true)),
        vec![(100, 105)]
    );
    assert_eq!(
        ranges(&tick(&mut timeline, None, 125, true)),
        vec![(120, 125)]
    );
}

fn app(id: &str) -> UsageTimelineKey {
    UsageTimelineKey {
        tracked_app_id: id.to_string(),
        window_title: Some("demo".to_string()),
        is_idle: false,
        is_private: false,
        is_collection_down: false,
    }
}

/// One tracker tick as `record_tick` runs it: observe, then write what the
/// store is missing unless `store_ok` is false. Returns the fragments a
/// healthy store would have received.
fn tick(
    timeline: &mut UsageTimeline,
    current: Option<UsageTimelineKey>,
    now_unix: i64,
    store_ok: bool,
) -> Vec<UsageSpanFragment> {
    timeline.observe(current, now_unix);
    if !store_ok {
        return Vec::new();
    }
    let mut written = Vec::new();
    while let Some(fragment) = timeline.owed.first().cloned() {
        written.push(fragment);
        timeline.commit();
    }
    written
}

fn ranges(written: &[UsageSpanFragment]) -> Vec<(i64, i64)> {
    written
        .iter()
        .map(|fragment| (fragment.started_at_unix, fragment.ended_at_unix))
        .collect()
}

#[test]
fn contiguous_heartbeats_persist_only_the_new_tail() {
    let mut timeline = UsageTimeline::new(std::time::Duration::from_secs(5));
    let key = app("app");
    assert!(tick(&mut timeline, Some(key.clone()), 1_000, true).is_empty());
    assert!(tick(&mut timeline, Some(key.clone()), 1_030, true).is_empty());
    assert_eq!(
        ranges(&tick(&mut timeline, Some(key.clone()), 1_060, true)),
        vec![(1_000, 1_060)]
    );
    // The next heartbeat continues where the store stopped: resending
    // [1_000, …] is what rewrote every older usage day each minute.
    assert_eq!(
        ranges(&tick(&mut timeline, Some(key.clone()), 1_120, true)),
        vec![(1_060, 1_120)]
    );
    // Losing the foreground closes the tail and stops the timeline.
    assert_eq!(
        ranges(&tick(&mut timeline, None, 1_140, true)),
        vec![(1_120, 1_140)]
    );
    assert!(tick(&mut timeline, None, 1_200, true).is_empty());
    assert!(timeline.owed.is_empty());
}

#[test]
fn identical_state_after_suspend_skips_the_sleep() {
    let mut timeline = UsageTimeline::new(std::time::Duration::from_secs(5));
    let key = app("app");
    tick(&mut timeline, Some(key.clone()), 1_000, true);
    tick(&mut timeline, Some(key.clone()), 1_060, true);
    // Preserve the observed tail, but none of the gap after the last tick.
    tick(&mut timeline, Some(key.clone()), 1_065, true);
    let wake_unix = 1_065 + 90;
    assert_eq!(
        ranges(&tick(&mut timeline, Some(key.clone()), wake_unix, true)),
        vec![(1_060, 1_065)]
    );
    // The next heartbeat must not backfill the sleep.
    assert_eq!(
        ranges(&tick(
            &mut timeline,
            Some(key.clone()),
            wake_unix + 60,
            true
        )),
        vec![(wake_unix, wake_unix + 60)]
    );
    // A state change right after the wake follows the same rule.
    assert_eq!(
        ranges(&tick(
            &mut timeline,
            Some(app("other")),
            wake_unix + 90,
            true
        )),
        vec![(wake_unix + 60, wake_unix + 90)]
    );
}

#[test]
fn failed_write_is_retried_with_the_same_start() {
    let mut timeline = UsageTimeline::new(std::time::Duration::from_secs(5));
    let key = app("app");
    tick(&mut timeline, Some(key.clone()), 1_000, true);
    assert!(tick(&mut timeline, Some(key.clone()), 1_060, false).is_empty());
    assert_eq!(timeline.owed.len(), 1);
    // The retry covers the same range, extended: the store replaces the day
    // fragment it never received instead of losing the first minute.
    assert_eq!(
        ranges(&tick(&mut timeline, Some(key.clone()), 1_065, true)),
        vec![(1_000, 1_065)]
    );
    assert!(timeline.owed.is_empty());
    tick(&mut timeline, Some(key.clone()), 1_110, true);
    assert_eq!(
        ranges(&tick(&mut timeline, Some(key.clone()), 1_130, true)),
        vec![(1_065, 1_130)]
    );
}

#[test]
fn queued_ranges_survive_an_outage_across_state_changes() {
    let mut timeline = UsageTimeline::new(std::time::Duration::from_secs(5));
    tick(&mut timeline, Some(app("app")), 1_000, true);
    assert!(tick(&mut timeline, Some(app("app")), 1_060, false).is_empty());
    assert!(tick(&mut timeline, Some(app("other")), 1_070, false).is_empty());
    assert!(tick(&mut timeline, Some(app("other")), 1_130, false).is_empty());
    assert_eq!(timeline.owed.len(), 2);
    // Both states are written, in order, once the store answers again.
    let written = tick(&mut timeline, Some(app("other")), 1_135, true);
    assert_eq!(ranges(&written), vec![(1_000, 1_070), (1_070, 1_135)]);
    assert_eq!(written[0].key, app("app"));
    assert_eq!(written[1].key, app("other"));
    assert!(timeline.owed.is_empty());
}

#[test]
fn idle_and_private_states_keep_their_own_spans() {
    assert_eq!(app("app").flags(), 0);
    let mut idle = app("app");
    idle.is_idle = true;
    assert_eq!(idle.flags(), 1);
    let mut private = app("app");
    private.is_private = true;
    assert_eq!(private.flags(), 2);

    // A private window never merges into the normal span of the same app.
    let mut timeline = UsageTimeline::new(std::time::Duration::from_secs(5));
    tick(&mut timeline, Some(app("app")), 1_000, true);
    let switched = tick(&mut timeline, Some(private.clone()), 1_060, true);
    assert_eq!(ranges(&switched), vec![(1_000, 1_060)]);
    assert_eq!(switched[0].key, app("app"));
    let back = tick(&mut timeline, Some(app("app")), 1_090, true);
    assert_eq!(ranges(&back), vec![(1_060, 1_090)]);
    assert_eq!(back[0].key, private);
}

#[test]
fn several_switches_inside_one_second_never_emit_an_empty_range() {
    let mut timeline = UsageTimeline::new(std::time::Duration::from_secs(5));
    let first = app("app");
    let second = app("other");
    // Event updates arrive on every focus change, so one second can carry three.
    assert!(tick(&mut timeline, Some(first.clone()), 1_000, true).is_empty());
    assert!(tick(&mut timeline, Some(second.clone()), 1_000, true).is_empty());
    assert!(tick(&mut timeline, Some(first.clone()), 1_000, true).is_empty());
    assert!(timeline.owed.is_empty());
    assert!(tick(&mut timeline, Some(first.clone()), 1_001, true).is_empty());
    // The second belongs to the state that held it: one range, no hole.
    assert_eq!(
        ranges(&tick(&mut timeline, Some(first), 1_060, true)),
        vec![(1_000, 1_060)]
    );
}

mod journal_file;
mod restart;
mod support;

#[test]
fn backward_clock_never_writes_a_negative_span() {
    let mut timeline = UsageTimeline::new(std::time::Duration::from_secs(5));
    let key = app("app");
    tick(&mut timeline, Some(key.clone()), 1_000, true);
    // The wall clock jumped back an hour: nothing to attribute.
    assert!(tick(&mut timeline, Some(key.clone()), 900, true).is_empty());
    tick(&mut timeline, Some(key.clone()), 1_050, true);
    // Once the clock returns past the pending range the timeline resumes
    // from where it stopped, without a negative or overlapping fragment.
    assert_eq!(
        ranges(&tick(&mut timeline, Some(key.clone()), 1_100, true)),
        vec![(1_000, 1_100)]
    );
}
