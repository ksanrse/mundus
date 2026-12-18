//! Where the journal file goes and how often it is written.
//!
//! The tail is only worth a disk write when losing it would cost real
//! observation, so the file is refreshed on two clocks: every second while the
//! queue holds fragments the store has refused (a crash then loses at most that
//! second), and every [`TAIL_FLUSH_SECS`] for the open heartbeat. The open-tail
//! flush is deliberately short (2s): a hard crash should cost at most a couple
//! of seconds of observation, not ten. The cost is one small atomic file
//! replace every 2s while a foreground window is open — the body is a few
//! hundred bytes and unchanged bodies are skipped, so the steady-state write
//! rate is one file replace per state change plus one per 2s of accumulated
//! tail. The 60-second heartbeat still bounds what the store is owed.
//! Rewriting an unchanged body is skipped.

use std::path::PathBuf;

use super::journal::{self, JournalEntry};
use super::{UsageSpanFragment, MAX_OWED_FRAGMENTS};

/// Refresh rate for a queue the store still owes.
const OWED_FLUSH_SECS: i64 = 1;
/// Refresh rate for the open tail alone. Short enough that a hard crash costs
/// at most this many seconds of unflushed observation; the disk cost is one
/// small atomic replace per interval, skipped when the body is unchanged.
const TAIL_FLUSH_SECS: i64 = 2;

/// Where the journal lives. Resolved once, on the first tick, because the
/// device id and the Engine data dir are only known then.
#[derive(Debug)]
enum Target {
    EngineDataDir,
    /// Tests name the directory; the tracker lets the Engine data dir decide.
    #[cfg(test)]
    Dir(PathBuf),
}

#[derive(Debug)]
pub(super) struct TailJournal {
    target: Target,
    path: Option<PathBuf>,
    attached: bool,
    last_write_unix: Option<i64>,
    last_body: Option<String>,
    failures: u64,
}

impl TailJournal {
    pub(super) fn in_engine_data_dir() -> Self {
        Self::new(Target::EngineDataDir)
    }

    #[cfg(test)]
    pub(super) fn in_dir(dir: PathBuf) -> Self {
        Self::new(Target::Dir(dir))
    }

    fn new(target: Target) -> Self {
        Self {
            target,
            path: None,
            attached: false,
            last_write_unix: None,
            last_body: None,
            failures: 0,
        }
    }

    /// Resolve the file for this device. True only on the call that resolves it,
    /// which is the one call that may replay what the previous run left behind;
    /// false means "no journal" for this run.
    pub(super) fn attach(&mut self, device_id: &str) -> bool {
        if self.attached {
            return false;
        }
        self.attached = true;
        let dir = match &self.target {
            Target::EngineDataDir => journal::engine_data_dir(),
            #[cfg(test)]
            Target::Dir(dir) => Some(dir.clone()),
        };
        match dir {
            Some(dir) => self.path = Some(journal::journal_path(&dir, device_id)),
            None => eprintln!(
                "[usage-tracker] usage timeline journal: no data dir, tail is not durable"
            ),
        }
        self.path.is_some()
    }

    /// Ranges the previous run left behind, oldest first, tail last.
    pub(super) fn load(&self, now_unix: i64) -> Vec<UsageSpanFragment> {
        let Some(path) = self.path.as_deref() else {
            return Vec::new();
        };
        let record = journal::load(path, now_unix, MAX_OWED_FRAGMENTS);
        let mut recovered = record
            .owed
            .into_iter()
            .map(JournalEntry::into_fragment)
            .collect::<Vec<_>>();
        if let Some(tail) = record.tail {
            recovered.push(tail.into_fragment());
        }
        recovered
    }

    /// Write the tail unless the clock says it is not time yet, or the body is
    /// the one already on disk. `force` ignores the clock: the caller has just
    /// changed what the store accepted, and a stale file would replay it.
    pub(super) fn flush(
        &mut self,
        owed: &[UsageSpanFragment],
        tail: Option<&UsageSpanFragment>,
        now_unix: i64,
        force: bool,
    ) {
        let Some(path) = self.path.clone() else {
            return;
        };
        let urgent = force || !owed.is_empty();
        if !force && !self.due(now_unix, urgent) {
            return;
        }
        let entries = owed
            .iter()
            .map(JournalEntry::from_fragment)
            .collect::<Vec<_>>();
        let tail_entry = tail.map(JournalEntry::from_fragment);
        let body = journal::encode(&entries, tail_entry.as_ref());
        if self.last_body.as_deref() == Some(body.as_str()) {
            return;
        }
        let outcome = if owed.is_empty() && tail_entry.is_none() {
            journal::discard(&path)
        } else {
            // Reaching the disk matters for observation nobody has stored yet;
            // the routine tail refresh can stay in the page cache.
            journal::store(&path, &body, !owed.is_empty())
        };
        match outcome {
            Ok(()) => {
                self.last_write_unix = Some(now_unix);
                self.last_body = Some(body);
                self.failures = 0;
            }
            Err(error) => {
                self.failures = self.failures.saturating_add(1);
                if self.failures == 1 || self.failures.is_multiple_of(64) {
                    eprintln!(
                        "[usage-tracker] usage timeline journal write failed {} time(s): {error}",
                        self.failures
                    );
                }
            }
        }
    }

    fn due(&self, now_unix: i64, urgent: bool) -> bool {
        match self.last_write_unix {
            None => true,
            // The wall clock went backwards, so it cannot order the writes any
            // more; do not let it hold the journal hostage until it catches up.
            Some(last) if now_unix < last => true,
            Some(last) if urgent => now_unix.saturating_sub(last) >= OWED_FLUSH_SECS,
            Some(last) => now_unix.saturating_sub(last) >= TAIL_FLUSH_SECS,
        }
    }
}
