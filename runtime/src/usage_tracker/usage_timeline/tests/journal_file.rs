//! What the journal file may contain: the privacy rule, damage handling, the
//! plausibility bounds, and a failing disk.

use super::super::journal;
use super::super::*;
use super::app;
use super::support::{ranges, step, timeline_in, DEVICE};
use std::fs;
use std::path::Path;

fn entry(started_at_unix: i64, ended_at_unix: i64, flags: i64, app: &str) -> journal::JournalEntry {
    journal::JournalEntry {
        started_at_unix,
        ended_at_unix,
        flags,
        tracked_app_id: app.to_string(),
    }
}

fn write_journal(dir: &Path, body: &str) -> std::path::PathBuf {
    let path = journal::journal_path(dir, DEVICE);
    let parent = path.parent().unwrap();
    fs::create_dir_all(parent).unwrap();
    fs::write(&path, body).unwrap();
    path
}

fn journalled_text(dir: &Path) -> String {
    let mut text = String::new();
    for entry in fs::read_dir(dir.join("usage-timeline")).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().and_then(|value| value.to_str()) == Some("log") {
            text.push_str(&fs::read_to_string(&path).unwrap());
        }
    }
    text
}

#[test]
fn no_window_title_reaches_the_disk() {
    let dir = tempfile::tempdir().unwrap();
    let mut title = app("app-a");
    title.window_title = Some("Secret Draft 42".to_string());
    title.is_idle = true;
    title.is_private = true;

    let mut timeline = timeline_in(dir.path());
    step(&mut timeline, Some(title.clone()), 1_000, true);
    // Mundus Core refuses the heartbeat, so the range is on disk or nowhere.
    step(&mut timeline, Some(title), 1_060, false);

    let text = journalled_text(dir.path());
    assert!(!text.contains("Secret"), "the journal kept a title: {text}");
    assert!(!text.contains("Draft"));
    // The app id, the flags and the range do reach it, or replay would be blind.
    assert!(text.contains("app-a"));
    assert!(text.contains("\t3\t"), "idle and private flags survive");
    assert!(text.contains("1000\t1060"));
}

#[test]
fn implausible_records_are_dropped_one_by_one() {
    let dir = tempfile::tempdir().unwrap();
    let now_unix = 900_000;
    let stale_end = now_unix - 7 * 24 * 60 * 60 - 60;
    let stale_start = stale_end - 60;
    let body = format!(
        "mundus-usage-timeline 1\n\
         o\t899940\t899999\t0\tapp-ok\n\
         o\t900060\t900120\t0\tapp-future\n\
         o\t899999\t899999\t0\tapp-empty\n\
         o\t899999\t899000\t0\tapp-backwards\n\
         o\t500000\t900000\t0\tapp-long\n\
         o\t899940\t899999\t8\tapp-flags\n\
         o\t{stale_start}\t{stale_end}\t0\tapp-stale\n\
         o\t899940\t899999\t0\tapp with space\n\
         t\t899940\t899999\t1\tapp-tail\n\
         garbage\n"
    );
    let path = write_journal(dir.path(), &body);

    let record = journal::load(&path, now_unix, MAX_OWED_FRAGMENTS);
    assert_eq!(record.owed, vec![entry(899_940, 899_999, 0, "app-ok")]);
    assert_eq!(record.tail, Some(entry(899_940, 899_999, 1, "app-tail")));
}

#[test]
fn a_file_that_is_not_ours_is_ignored() {
    let dir = tempfile::tempdir().unwrap();
    let path = write_journal(
        dir.path(),
        "mundus-usage-timeline 2\no\t899940\t899999\t0\tapp-ok\n",
    );
    let record = journal::load(&path, 900_000, MAX_OWED_FRAGMENTS);
    assert!(record.owed.is_empty());
    assert!(record.tail.is_none());

    let path = write_journal(dir.path(), "");
    let record = journal::load(&path, 900_000, MAX_OWED_FRAGMENTS);
    assert!(record.owed.is_empty());
    assert!(record.tail.is_none());
}

#[test]
fn a_missing_journal_is_an_empty_journal() {
    let dir = tempfile::tempdir().unwrap();
    let record = journal::load(&journal::journal_path(dir.path(), DEVICE), 900_000, 8);
    assert!(record.owed.is_empty());
    assert!(record.tail.is_none());
}

#[test]
fn a_journal_write_failure_leaves_the_timeline_working() {
    let dir = tempfile::tempdir().unwrap();
    // A file where the journal directory belongs: every write fails.
    let blocked = dir.path().join("blocked");
    fs::write(&blocked, b"not a directory").unwrap();

    let mut timeline = timeline_in(&blocked);
    let key = app("app-a");
    step(&mut timeline, Some(key.clone()), 1_000, true);
    assert_eq!(
        ranges(&step(&mut timeline, Some(key.clone()), 1_060, true)),
        vec![(1_000, 1_060)]
    );
    // The store is unaffected, an outage still queues, and nothing panics.
    assert!(step(&mut timeline, Some(key), 1_120, false).is_empty());
    assert_eq!(timeline.owed.len(), 1);
    assert!(!blocked.join("usage-timeline").exists());
}

#[test]
fn a_full_queue_still_writes_a_small_file() {
    let dir = tempfile::tempdir().unwrap();
    let mut timeline = timeline_in(dir.path());
    step(&mut timeline, Some(app("app-first")), 1_000, true);
    let mut now_unix = 1_005;
    for index in 0..MAX_OWED_FRAGMENTS {
        step(
            &mut timeline,
            Some(app(&format!("app-{index}"))),
            now_unix,
            false,
        );
        now_unix += 5;
    }

    let path = journal::journal_path(dir.path(), DEVICE);
    let bytes = fs::read(&path).unwrap().len();
    assert!(bytes > 0, "the queue never reached the disk");
    assert!(bytes < 16 * 1024, "journal grew to {bytes} bytes");
}

#[test]
fn the_journal_disappears_once_nothing_is_owed() {
    let dir = tempfile::tempdir().unwrap();
    let key = app("app-a");
    let mut timeline = timeline_in(dir.path());
    step(&mut timeline, Some(key.clone()), 1_000, true);
    step(&mut timeline, Some(key.clone()), 1_060, false);
    let path = journal::journal_path(dir.path(), DEVICE);
    assert!(path.exists());

    // The store takes the range, then the foreground closes: nothing left.
    step(&mut timeline, Some(key), 1_120, true);
    step(&mut timeline, None, 1_180, true);
    assert!(!path.exists());
}
