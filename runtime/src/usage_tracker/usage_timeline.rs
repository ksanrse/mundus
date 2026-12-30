//! Foreground usage timeline — the incremental side of `usage.spans.upsert`.
//!
//! One foreground state (app + title + idle/private) is one span in the
//! dashboard, but it reaches the store as fragments: every flush sends only the
//! wall clock the store does not have yet, and `merge_usage_spans` joins
//! adjacent fragments of the same state back into one span. Rewriting
//! `[started_at, now]` on every heartbeat — what this module replaces — had two
//! consequences:
//!
//!   * a suspend was only slowed down, not excluded: the first heartbeat after
//!     the wake clamped the end, the next one wrote `[started_at, now]` again
//!     and backfilled the whole sleep;
//!   * a window focused for days rewrote its span from the start every minute,
//!     so every older usage day was touched and its sync version bumped.
//!
//! Sessions and spans share a gap threshold. Keep the observed tail before a
//! suspend and resume with a fresh interval after it.
//!
//! Two more things bound what a crash costs. The queue below is what the store
//! still owes, so it is both what an Mundus Core outage accumulates and what a restart
//! has to pick up; [`tail_journal`] mirrors it and the open heartbeat to a small
//! file in the Engine data dir, and the first tick of the next run replays it
//! before it observes anything new. Replay re-sends ranges, and the store
//! merges what it already has, so the same range twice is still one span. The
//! queue is capped instead of unbounded, and it says so in the log when it has
//! to let a range go, because a silent four-fragment cap is what this replaced.
//!
//! A restart credits nothing between the last observation and the new one: the
//! journal carries ranges, never "resume from here", and the fresh cursor starts
//! at the restart clock. A wall clock that moved backwards drops the records that
//! are now in the future rather than stretching an interval to reach them.

mod cursor;
mod journal;
mod tail_journal;

#[cfg(any(windows, target_os = "macos"))]
use {
    super::{mundus_core_request, ActiveSession, TrackerIdentity},
    crate::mundus_core_host::MundusCoreHost,
    serde_json::json,
    std::sync::Arc,
};
use {cursor::UsageSpanCursor, tail_journal::TailJournal};

/// A state that keeps being in the foreground persists its new time this often.
const USAGE_SPAN_HEARTBEAT_SECS: i64 = 60;
/// Ranges a failed write may owe the store. An Mundus Core outage must not grow tracker
/// memory, and the journal must not grow the data dir, but the bound is high
/// enough that a real outage keeps every state change instead of four.
const MAX_OWED_FRAGMENTS: usize = 64;

/// Sentinel app id for gap markers. Not a real tracked app; the store keeps
/// it in the day's app dictionary like any other id, and the dashboard
/// renders it as a "collection down" interval rather than an app row.
const COLLECTION_DOWN_APP_ID: &str = "tracker-down";

/// What distinguishes one usage span from another. Idle and private belong to
/// the identity: the dashboard shows idle on its own, and a private span keeps
/// its flag instead of being folded into normal time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct UsageTimelineKey {
    tracked_app_id: String,
    window_title: Option<String>,
    is_idle: bool,
    is_private: bool,
    is_collection_down: bool,
}

impl UsageTimelineKey {
    /// Bit 0 — idle, bit 1 — private, bit 2 — collection down: the `flags`
    /// column of a usage day span.
    fn flags(&self) -> i64 {
        i64::from(self.is_idle)
            | (i64::from(self.is_private) << 1)
            | (i64::from(self.is_collection_down) << 2)
    }

    /// The key for a gap marker: a period when the tracker was not running.
    /// It carries no title and no usage flags — only the collection-down bit.
    fn collection_down() -> Self {
        Self {
            tracked_app_id: COLLECTION_DOWN_APP_ID.to_string(),
            window_title: None,
            is_idle: false,
            is_private: false,
            is_collection_down: true,
        }
    }

    #[cfg(any(windows, target_os = "macos"))]
    pub(super) fn from_session(session: &ActiveSession) -> Self {
        Self {
            tracked_app_id: session.tracked_app.id.clone(),
            window_title: session.persisted_window_title.clone(),
            is_idle: session.current_is_idle,
            is_private: session.current_is_private,
            is_collection_down: false,
        }
    }
}

/// One wall-clock range of one state. Adjacent ranges with the same key are the
/// same span once the store merges them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct UsageSpanFragment {
    pub(super) key: UsageTimelineKey,
    pub(super) started_at_unix: i64,
    pub(super) ended_at_unix: i64,
}

/// The foreground timeline: turns per-tick observations into the smallest
/// fragment the store does not have yet.
#[derive(Debug)]
pub(super) struct UsageTimeline {
    max_gap_secs: i64,
    active: Option<UsageSpanCursor>,
    /// Fragments a write still owes the store, oldest first.
    owed: Vec<UsageSpanFragment>,
    journal: TailJournal,
    /// Whether a restart marks the downtime gap with a collection-down
    /// fragment. Off by default so journal-replay tests keep their original
    /// shape; the production tracker opts in.
    mark_gaps: bool,
}

impl UsageTimeline {
    pub(super) fn new(poll_interval: std::time::Duration) -> Self {
        Self::with_journal(poll_interval, TailJournal::in_engine_data_dir())
    }

    fn with_journal(poll_interval: std::time::Duration, journal: TailJournal) -> Self {
        let gap = super::maximum_tick_gap(poll_interval);
        Self {
            max_gap_secs: i64::try_from(gap.as_secs()).unwrap_or(i64::MAX),
            active: None,
            owed: Vec::new(),
            journal,
            mark_gaps: false,
        }
    }

    /// Enable collection-down gap markers: on the first tick after a restart,
    /// the downtime between the previous run's last observation and this one
    /// is queued as a marker fragment. The marker carries zero usage time.
    #[cfg(any(windows, target_os = "macos"))]
    pub(super) fn with_gap_markers(mut self) -> Self {
        self.mark_gaps = true;
        self
    }

    #[cfg(test)]
    fn with_journal_dir(poll_interval: std::time::Duration, dir: std::path::PathBuf) -> Self {
        Self::with_journal(poll_interval, TailJournal::in_dir(dir))
    }

    #[cfg(test)]
    fn with_gap_markers_for_test(mut self) -> Self {
        self.mark_gaps = true;
        self
    }

    /// One tracker tick: apply the foreground state and this tick's window, then
    /// persist what the store is missing. A failed write stays queued and is
    /// retried by the next tick, so the caller only logs the error.
    ///
    /// The tick may arrive on a heartbeat, on a foreground change, or on the
    /// fallback poll, so it can land several times in one second.
    #[cfg(any(windows, target_os = "macos"))]
    pub(super) async fn record_tick(
        &mut self,
        mundus_core: &Arc<MundusCoreHost>,
        identity: &TrackerIdentity,
        current: Option<UsageTimelineKey>,
        now_unix: i64,
        updated_at: &str,
    ) -> Result<(), String> {
        self.attach_journal(&identity.device_id, now_unix);
        self.observe(current, now_unix);
        // The queue is the part a crash would lose, so it reaches the disk
        // before the first write the store is allowed to refuse.
        self.flush_journal(now_unix, false);
        let mut committed = false;
        while let Some(fragment) = self.owed.first().cloned() {
            persist_compact_usage_span(mundus_core, identity, &fragment, updated_at).await?;
            self.commit();
            committed = true;
        }
        if committed {
            // A stale file would replay a range the store just took.
            self.flush_journal(now_unix, true);
        }
        Ok(())
    }

    /// Pick up the previous run's tail. Once, on the first tick, before this
    /// tick observes anything: replayed ranges keep their order.
    fn attach_journal(&mut self, device_id: &str, now_unix: i64) {
        if !self.journal.attach(device_id) {
            return;
        }
        let recovered = self.journal.load(now_unix);
        if recovered.is_empty() {
            return;
        }
        eprintln!(
            "[usage-tracker] usage timeline: replaying {} fragment(s) left by the previous run",
            recovered.len()
        );
        // The downtime between the previous run's last observation and this
        // one, computed before the recovered fragments are queued.
        let gap_start = recovered
            .iter()
            .map(|fragment| fragment.ended_at_unix)
            .max()
            .unwrap_or(now_unix);
        // A full journal can also carry one open tail. Apply the same
        // coalescing and logged eviction policy as during a live outage.
        let pending = std::mem::take(&mut self.owed);
        for fragment in recovered.into_iter().chain(pending) {
            self.queue(fragment);
        }
        // Mark the downtime after the recovered ranges. The gap is real time
        // the tracker was not running; marking it keeps the dashboard honest
        // without inventing usage. The no-fabrication principle holds: the
        // marker carries zero usage time.
        if self.mark_gaps && now_unix.saturating_sub(gap_start) > self.max_gap_secs {
            eprintln!(
                "[usage-tracker] usage timeline: marking collection-down gap [{}, {})",
                gap_start, now_unix
            );
            self.queue(UsageSpanFragment {
                key: UsageTimelineKey::collection_down(),
                started_at_unix: gap_start,
                ended_at_unix: now_unix,
            });
        }
    }

    fn flush_journal(&mut self, now_unix: i64, force: bool) {
        let tail = self
            .active
            .as_ref()
            .and_then(UsageSpanCursor::unflushed_tail);
        // The tail and the last owed fragment describe the same range until the
        // store answers; writing it twice would replay it twice.
        let tail = tail.filter(|tail| self.owed.last() != Some(tail));
        self.journal
            .flush(&self.owed, tail.as_ref(), now_unix, force);
    }

    /// End at the last confirmed sample when a pause happened between ticks.
    #[cfg(any(windows, target_os = "macos", test))]
    pub(super) fn interrupt(&mut self) {
        if let Some(tail) = self
            .active
            .take()
            .and_then(|cursor| cursor.unflushed_tail())
        {
            self.queue(tail);
        }
    }

    /// Graceful shutdown: close the open interval, persist everything the
    /// store is still owed, and leave the journal empty so the next run
    /// replays nothing. A restart after this leaves no unexplained hole —
    /// the tail reached the store before the process exited.
    #[cfg(any(windows, target_os = "macos"))]
    pub(super) async fn shutdown(
        &mut self,
        mundus_core: &Arc<MundusCoreHost>,
        identity: &TrackerIdentity,
        now_unix: i64,
        updated_at: &str,
    ) {
        // Close the open interval: its tail becomes an owed fragment.
        self.interrupt();
        // Mirror the queue to disk before the first write, so a crash inside
        // this shutdown still replays instead of losing the range.
        self.flush_journal(now_unix, false);
        while let Some(fragment) = self.owed.first().cloned() {
            if persist_compact_usage_span(mundus_core, identity, &fragment, updated_at)
                .await
                .is_err()
            {
                // The store refused the write; the journal already holds the
                // range, so the next run replays it. Stop here rather than
                // spinning on a store that is going away.
                break;
            }
            self.commit();
        }
        // Force the final journal state: empty when every fragment landed,
        // or holding what the store refused.
        self.flush_journal(now_unix, true);
    }

    fn observe(&mut self, current: Option<UsageTimelineKey>, now_unix: i64) {
        if self.active.as_ref().map(|cursor| &cursor.key) != current.as_ref() {
            let resume_at_unix = self
                .active
                .as_ref()
                .map_or(now_unix, |cursor| now_unix.max(cursor.pending_since_unix));
            if let Some(fragment) = self.active.take().and_then(|cursor| cursor.close(now_unix)) {
                self.queue(fragment);
            }
            self.active = current.map(|key| UsageSpanCursor {
                max_gap_secs: self.max_gap_secs,
                key,
                pending_since_unix: resume_at_unix,
                observed_at_unix: now_unix,
            });
            return;
        }
        let fragment = self
            .active
            .as_mut()
            .and_then(|cursor| cursor.advance(now_unix));
        if let Some(fragment) = fragment {
            self.queue(fragment);
        }
    }

    /// Queue a fragment the store has not accepted yet. A retried range keeps
    /// one slot and grows in place, a range that continues the last one joins
    /// it, and distinct states queue behind each other.
    fn queue(&mut self, fragment: UsageSpanFragment) {
        if let Some(waiting) = self.owed.last_mut() {
            if waiting.key == fragment.key && waiting.started_at_unix == fragment.started_at_unix {
                *waiting = fragment;
                return;
            }
            if waiting.key == fragment.key && waiting.ended_at_unix == fragment.started_at_unix {
                waiting.ended_at_unix = fragment.ended_at_unix;
                return;
            }
        }
        self.make_room();
        self.owed.push(fragment);
    }

    /// Keep the queue bounded. Adjacent ranges of one state still collapse at
    /// this point; only an outage that interleaves this many states has to give
    /// a range up, and that is never quiet.
    fn make_room(&mut self) {
        while self.owed.len() >= MAX_OWED_FRAGMENTS {
            if self.merge_adjacent_owed() {
                continue;
            }
            let dropped = self.owed.remove(0);
            eprintln!(
                "[usage-tracker] queue full: dropping [{}, {}) for {}",
                dropped.started_at_unix, dropped.ended_at_unix, dropped.key.tracked_app_id
            );
        }
    }

    fn merge_adjacent_owed(&mut self) -> bool {
        let mergeable = self.owed.len() > 1
            && self.owed[0].key == self.owed[1].key
            && self.owed[0].ended_at_unix == self.owed[1].started_at_unix;
        if !mergeable {
            return false;
        }
        let next = self.owed.remove(1);
        self.owed[0].ended_at_unix = next.ended_at_unix;
        true
    }

    /// The store accepted the oldest queued fragment.
    fn commit(&mut self) {
        if self.owed.is_empty() {
            return;
        }
        let fragment = self.owed.remove(0);
        if let Some(cursor) = self.active.as_mut() {
            if cursor.key == fragment.key {
                cursor.pending_since_unix = cursor.pending_since_unix.max(fragment.ended_at_unix);
            }
        }
    }
}

#[cfg(any(windows, target_os = "macos"))]
async fn persist_compact_usage_span(
    mundus_core: &Arc<MundusCoreHost>,
    identity: &TrackerIdentity,
    fragment: &UsageSpanFragment,
    updated_at: &str,
) -> Result<(), String> {
    mundus_core_request(
        mundus_core,
        "usage.spans.upsert",
        json!({
            "usage_span": {
                "deviceId": identity.device_id,
                "startedAtUnix": fragment.started_at_unix,
                "endedAtUnix": fragment.ended_at_unix,
                "trackedAppId": fragment.key.tracked_app_id,
                "windowTitle": fragment.key.window_title,
                "flags": fragment.key.flags(),
                "updatedAt": updated_at,
            }
        }),
    )
    .await
    .map(|_| ())
}

#[cfg(test)]
mod tests;
