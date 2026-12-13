//! Crash and restart: what a previous run leaves behind, and how the next run
//! picks it up without crediting the time the machine was off.

use super::super::*;
use super::app;
use super::support::{ranges, step, step_as, timeline_in};

#[test]
fn a_full_journal_keeps_the_newest_open_tail_after_restart() {
    let dir = tempfile::tempdir().unwrap();
    let mut before = timeline_in(dir.path());
    for i in 0..=MAX_OWED_FRAGMENTS {
        let key = app(&format!("app-{i}"));
        step(&mut before, Some(key), 1_000 + i as i64, false);
    }
    let last = 1_000 + MAX_OWED_FRAGMENTS as i64;
    let key = app(&format!("app-{MAX_OWED_FRAGMENTS}"));
    step(&mut before, Some(key), last + 5, false);
    assert_eq!(before.owed.len(), MAX_OWED_FRAGMENTS);
    drop(before);
    let mut after = timeline_in(dir.path());
    let replayed = step(&mut after, None, 2_000, true);
    assert_eq!(replayed.len(), MAX_OWED_FRAGMENTS);
    assert_eq!(ranges(&replayed).last(), Some(&(last, last + 5)));
}

#[test]
fn the_open_tail_survives_a_crash() {
    let dir = tempfile::tempdir().unwrap();
    let key = app("app-a");
    {
        let mut before = timeline_in(dir.path());
        assert!(step(&mut before, Some(key.clone()), 1_000, true).is_empty());
        // Thirty seconds in there is no heartbeat yet, so the tail exists only
        // in memory — this is exactly what a crash used to take.
        assert!(step(&mut before, Some(key.clone()), 1_030, true).is_empty());
        assert!(before.owed.is_empty());
    }

    let mut after = timeline_in(dir.path());
    let replayed = step(&mut after, None, 4_000, true);
    assert_eq!(ranges(&replayed), vec![(1_000, 1_030)]);
    // The journal never held a title, so the replayed range has none either.
    assert_eq!(replayed[0].key.window_title, None);

    // The downtime is not credited: the next state resumes at the restart
    // clock, not at the end of the recovered range.
    assert!(step(&mut after, Some(key.clone()), 4_060, true).is_empty());
    assert_eq!(
        ranges(&step(&mut after, Some(key), 4_120, true)),
        vec![(4_060, 4_120)]
    );
}

#[test]
fn an_ark_outage_keeps_every_fragment_not_just_four() {
    let dir = tempfile::tempdir().unwrap();
    let keys = (0..6)
        .map(|index| app(&format!("app-{index}")))
        .collect::<Vec<_>>();
    let queued = {
        let mut before = timeline_in(dir.path());
        step(&mut before, Some(keys[0].clone()), 1_000, true);
        let mut now_unix = 1_060;
        for key in &keys {
            // ARK is down for the whole outage.
            step(&mut before, Some(key.clone()), now_unix, false);
            now_unix += 10;
        }
        assert!(before.owed.len() > 4, "this is the loss the old cap caused");
        before.owed.clone()
    };

    let mut after = timeline_in(dir.path());
    let replayed = step(&mut after, None, 2_000, true);
    assert_eq!(ranges(&replayed), ranges(&queued));
    assert_eq!(
        replayed
            .iter()
            .map(|fragment| fragment.key.tracked_app_id.clone())
            .collect::<Vec<_>>(),
        queued
            .iter()
            .map(|fragment| fragment.key.tracked_app_id.clone())
            .collect::<Vec<_>>()
    );
    assert!(after.owed.is_empty());
}

#[test]
fn replay_repeats_until_the_store_accepts_it() {
    let dir = tempfile::tempdir().unwrap();
    let key = app("app-a");
    {
        let mut before = timeline_in(dir.path());
        step(&mut before, Some(key.clone()), 1_000, true);
        assert!(step(&mut before, Some(key.clone()), 1_060, false).is_empty());
        assert_eq!(before.owed.len(), 1);
    }

    // A restart that still cannot reach ARK must not consume the journal.
    let mut second = timeline_in(dir.path());
    assert!(step(&mut second, None, 2_000, false).is_empty());
    assert_eq!(second.owed.len(), 1);

    let mut third = timeline_in(dir.path());
    assert_eq!(
        ranges(&step(&mut third, None, 3_000, true)),
        vec![(1_000, 1_060)]
    );

    // Stored once, so there is nothing left to replay.
    let mut fourth = timeline_in(dir.path());
    assert!(step(&mut fourth, None, 4_000, true).is_empty());
    assert!(fourth.owed.is_empty());
}

#[test]
fn closing_the_foreground_before_a_crash_is_recovered() {
    let dir = tempfile::tempdir().unwrap();
    let key = app("app-a");
    {
        let mut before = timeline_in(dir.path());
        step(&mut before, Some(key), 1_000, true);
        // No foreground any more, and ARK refuses the closing range.
        assert!(step(&mut before, None, 1_020, false).is_empty());
        assert_eq!(before.owed.len(), 1);
    }

    let mut after = timeline_in(dir.path());
    assert_eq!(
        ranges(&step(&mut after, None, 5_000, true)),
        vec![(1_000, 1_020)]
    );
    assert!(after.owed.is_empty());
}

#[test]
fn the_queue_bound_keeps_the_newest_and_never_grows_past_it() {
    let dir = tempfile::tempdir().unwrap();
    let mut timeline = timeline_in(dir.path());
    step(&mut timeline, Some(app("app-first")), 1_000, true);
    let mut now_unix = 1_005;
    for index in 0..(MAX_OWED_FRAGMENTS + 5) {
        step(
            &mut timeline,
            Some(app(&format!("app-{index}"))),
            now_unix,
            false,
        );
        now_unix += 5;
    }

    assert_eq!(timeline.owed.len(), MAX_OWED_FRAGMENTS);
    // The oldest ranges gave way, the newest observation is intact.
    assert!(
        timeline.owed[0].started_at_unix > 1_000,
        "queue kept the dropped range: {:?}",
        ranges(&timeline.owed)
    );
    assert_eq!(
        timeline.owed.last().map(|fragment| fragment.ended_at_unix),
        Some(now_unix - 5)
    );

    // A restart recovers exactly what is still queued, no more and no less.
    let queued = ranges(&timeline.owed);
    let mut after = timeline_in(dir.path());
    assert_eq!(ranges(&step(&mut after, None, now_unix + 60, true)), queued);
}

#[test]
fn the_journal_is_scoped_to_one_device() {
    let dir = tempfile::tempdir().unwrap();
    let key = app("app-a");
    {
        let mut first = timeline_in(dir.path());
        step_as(&mut first, "device-a", Some(key), 1_000, true);
        assert!(step_as(&mut first, "device-a", None, 1_030, false).is_empty());
        assert_eq!(first.owed.len(), 1);
    }

    // Another device in the same data dir finds nothing to replay.
    let mut other = timeline_in(dir.path());
    assert!(step_as(&mut other, "device-b", None, 2_000, true).is_empty());
    assert!(other.owed.is_empty());

    let mut same = timeline_in(dir.path());
    assert_eq!(
        ranges(&step_as(&mut same, "device-a", None, 2_000, true)),
        vec![(1_000, 1_030)]
    );
}
