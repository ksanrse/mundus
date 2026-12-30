//! The on-disk mirror of the timeline tail: format, path and file I/O.
//!
//! A tracker tick hands the store only the wall clock the store is missing, so
//! between two writes the newest observation lives in memory alone. That is the
//! minute a crash used to eat, together with the whole queue an Mundus Core outage had
//! built up. This file keeps that tail in the Engine data dir and gives it back
//! on the next start.
//!
//! What a record holds: the app id, the span flags (idle, private) and a
//! wall-clock range. The window title is deliberately absent. It is the private
//! part of a span, the store already owns it, and a side file is the wrong place
//! for a second plaintext copy. A fragment that comes back from here is
//! therefore untitled: its time and its flags survive, its title does not.
//!
//! Shape: a versioned first line, then one tab-separated line per range, capped
//! at the queue bound plus the open tail. The file is replaced atomically and
//! read only while it fits [`MAX_JOURNAL_BYTES`]. One file per device id, so a
//! data directory shared between devices cannot replay another one's tail.
//!
//! Two bounds follow from that, and both are deliberate. A record that is now in
//! the future is dropped rather than clamped, because a wall clock that moved
//! back must not stretch a range to reach it, and a record older than
//! [`MAX_ENTRY_AGE_SECS`] is dropped because a journal that old means the Engine
//! did not run. The writer rewrites the file right after the store accepts a
//! range, so replay normally starts where the store stopped; a crash inside that
//! one window can leave an untitled copy of the last heartbeat beside the titled
//! span it duplicates.

use std::fmt::Write as _;
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use super::{UsageSpanFragment, UsageTimelineKey};

/// Directory inside the Engine data dir. Separate from `ark.db` on purpose: this
/// file is disposable, the store is not.
const JOURNAL_DIR_NAME: &str = "usage-timeline";
/// Versioned first line. A file that starts with anything else is not ours.
const JOURNAL_HEADER: &str = "mundus-usage-timeline 1";
/// Record tags: a range the store still owes, and the open tail of the state in
/// the foreground.
const OWED_TAG: &str = "o";
const TAIL_TAG: &str = "t";
/// Flags are bit 0 idle, bit 1 private, bit 2 collection-down.
const MAX_FLAGS: i64 = 7;
/// Longest range a record may carry. Anything longer is clock garbage rather
/// than observation, and replaying it would mint phantom hours.
const MAX_ENTRY_SECS: i64 = 6 * 60 * 60;
/// How old a record may be and still be worth replaying. A journal this stale
/// means the Engine did not run for a week, so the tracker never had anything to
/// add to it.
const MAX_ENTRY_AGE_SECS: i64 = 7 * 24 * 60 * 60;
/// The file is small by construction; a bigger one is damaged and is ignored.
const MAX_JOURNAL_BYTES: u64 = 64 * 1024;
/// Tracked app ids are hex digests; keep the parser strict enough that a damaged
/// line cannot smuggle a title or a path into the next run.
const MAX_APP_ID_BYTES: usize = 128;

/// One wall-clock range of one state, without the title.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct JournalEntry {
    pub(super) started_at_unix: i64,
    pub(super) ended_at_unix: i64,
    pub(super) flags: i64,
    pub(super) tracked_app_id: String,
}

/// What one journal file holds: the ranges a write owes the store, oldest
/// first, and the tail of the state that is still in the foreground.
#[derive(Debug, Default)]
pub(super) struct JournalRecord {
    pub(super) owed: Vec<JournalEntry>,
    pub(super) tail: Option<JournalEntry>,
}

impl JournalEntry {
    pub(super) fn from_fragment(fragment: &UsageSpanFragment) -> Self {
        Self {
            started_at_unix: fragment.started_at_unix,
            ended_at_unix: fragment.ended_at_unix,
            flags: fragment.key.flags(),
            tracked_app_id: fragment.key.tracked_app_id.clone(),
        }
    }

    /// The title is gone by construction, so a replayed range carries none.
    pub(super) fn into_fragment(self) -> UsageSpanFragment {
        UsageSpanFragment {
            key: UsageTimelineKey {
                tracked_app_id: self.tracked_app_id,
                window_title: None,
                is_idle: self.flags & 1 == 1,
                is_private: self.flags & 2 == 2,
                is_collection_down: self.flags & 4 == 4,
            },
            started_at_unix: self.started_at_unix,
            ended_at_unix: self.ended_at_unix,
        }
    }

    /// Whether this record describes observation rather than a damaged line or a
    /// clock that moved: a real length, a real flag set, no future, not stale.
    fn is_plausible(&self, now_unix: i64) -> bool {
        (0..=MAX_FLAGS).contains(&self.flags)
            && self.started_at_unix < self.ended_at_unix
            && self.ended_at_unix.saturating_sub(self.started_at_unix) <= MAX_ENTRY_SECS
            && self.ended_at_unix <= now_unix
            && now_unix.saturating_sub(self.ended_at_unix) <= MAX_ENTRY_AGE_SECS
    }
}

/// `<data-dir>/usage-timeline/tail-<device token>.log`.
pub(super) fn journal_path(data_dir: &Path, device_id: &str) -> PathBuf {
    data_dir
        .join(JOURNAL_DIR_NAME)
        .join(format!("tail-{}.log", device_token(device_id)))
}

/// Short, file-name-safe stand-in for the device id: the id itself is longer
/// than a portable file name allows, and it says nothing else worth keeping.
fn device_token(device_id: &str) -> String {
    let digest = Sha256::digest(device_id.as_bytes());
    let mut token = String::with_capacity(16);
    for byte in digest.iter().take(8) {
        let _ = write!(token, "{byte:02x}");
    }
    token
}

/// The Engine data dir, or nothing when the platform gives us no answer. The
/// Engine resolves it at start, so this is the same directory it is running in.
pub(super) fn engine_data_dir() -> Option<PathBuf> {
    crate::data_dir::mundus_data_dir()
        .ok()
        .map(data_guard::DataPath::into_path_buf)
}

pub(super) fn encode(owed: &[JournalEntry], tail: Option<&JournalEntry>) -> String {
    let mut body = String::with_capacity(64 + owed.len() * 80);
    body.push_str(JOURNAL_HEADER);
    body.push('\n');
    for entry in owed {
        push_entry(&mut body, OWED_TAG, entry);
    }
    if let Some(entry) = tail {
        push_entry(&mut body, TAIL_TAG, entry);
    }
    body
}

fn push_entry(body: &mut String, tag: &str, entry: &JournalEntry) {
    let _ = writeln!(
        body,
        "{tag}\t{}\t{}\t{}\t{}",
        entry.started_at_unix, entry.ended_at_unix, entry.flags, entry.tracked_app_id
    );
}

fn parse_entry(tag: &str, fields: &[&str]) -> Option<JournalEntry> {
    let entry = JournalEntry {
        started_at_unix: fields.first()?.parse().ok()?,
        ended_at_unix: fields.get(1)?.parse().ok()?,
        flags: fields.get(2)?.parse().ok()?,
        tracked_app_id: (*fields.get(3)?).to_string(),
    };
    if tag != OWED_TAG && tag != TAIL_TAG {
        return None;
    }
    let app = &entry.tracked_app_id;
    if app.is_empty() || app.len() > MAX_APP_ID_BYTES {
        return None;
    }
    if !app
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
    {
        return None;
    }
    Some(entry)
}

/// Read one journal body. Damaged lines are dropped one by one; only a body
/// whose header is not ours is discarded whole.
pub(super) fn decode(text: &str, now_unix: i64, max_owed: usize) -> JournalRecord {
    let mut record = JournalRecord::default();
    let mut lines = text.lines();
    if lines.next().map(str::trim) != Some(JOURNAL_HEADER) {
        return record;
    }
    for line in lines {
        let fields = line.split('\t').collect::<Vec<_>>();
        let Some(tag) = fields.first().copied() else {
            continue;
        };
        let Some(entry) = parse_entry(tag, fields.get(1..).unwrap_or_default()) else {
            continue;
        };
        if !entry.is_plausible(now_unix) {
            continue;
        }
        match tag {
            OWED_TAG if record.owed.len() < max_owed => record.owed.push(entry),
            OWED_TAG => {}
            _ => record.tail = Some(entry),
        }
    }
    record
}

/// Read the journal of one device. A missing, unreadable or oversized file is an
/// empty journal: replay is an optimisation, never a precondition.
pub(super) fn load(path: &Path, now_unix: i64, max_owed: usize) -> JournalRecord {
    let oversized = fs::metadata(path).is_ok_and(|metadata| metadata.len() > MAX_JOURNAL_BYTES);
    if oversized {
        eprintln!("[usage-tracker] usage timeline journal is oversized, ignoring {path:?}");
        return JournalRecord::default();
    }
    match fs::read_to_string(path) {
        Ok(text) => decode(&text, now_unix, max_owed),
        Err(_) => JournalRecord::default(),
    }
}

/// Replace the journal atomically: a crash leaves either the old body or the new
/// one, never half of each. `sync` asks the OS to reach the disk, which matters
/// when the body is real observation nobody has stored yet.
pub(super) fn store(path: &Path, body: &str, sync: bool) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let temp = path.with_extension("tmp");
    {
        let mut file = fs::File::create(&temp)?;
        file.write_all(body.as_bytes())?;
        if sync {
            file.sync_all()?;
        }
    }
    if let Err(error) = fs::rename(&temp, path) {
        let _ = fs::remove_file(&temp);
        return Err(error);
    }
    Ok(())
}

/// Drop the journal once it has nothing left to say.
pub(super) fn discard(path: &Path) -> std::io::Result<()> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}
