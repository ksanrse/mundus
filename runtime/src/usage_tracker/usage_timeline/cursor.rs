//! Where the active state stands between two ticks.
//!
//! The cursor owns the two clocks a tick may attribute: the wall clock the next
//! fragment starts at, and the clock of the previous observation. A stall is the
//! gap between them exceeding the tracker's own tick budget, and that gap is
//! never credited.

use super::{UsageSpanFragment, UsageTimelineKey, USAGE_SPAN_HEARTBEAT_SECS};

#[derive(Debug, Clone)]
pub(super) struct UsageSpanCursor {
    pub(super) max_gap_secs: i64,
    pub(super) key: UsageTimelineKey,
    /// Wall clock the next fragment starts at: the end of the last persisted
    /// fragment, or the resume point after a skipped suspend.
    pub(super) pending_since_unix: i64,
    /// Wall clock of the previous tick — the window this tick may attribute.
    pub(super) observed_at_unix: i64,
}

impl UsageSpanCursor {
    /// Attribute this tick's window and return the fragment that is now due.
    pub(super) fn advance(&mut self, now_unix: i64) -> Option<UsageSpanFragment> {
        let started_at_unix = self.pending_since_unix;
        let ended_at_unix = self.attributable_end(now_unix);
        let stalled = now_unix.saturating_sub(self.observed_at_unix) > self.max_gap_secs;
        self.observed_at_unix = self.observed_at_unix.max(now_unix);
        if stalled {
            // Nothing between the last observation and the wake is attributed:
            // the next fragment starts at the wake clock.
            self.pending_since_unix = self.pending_since_unix.max(now_unix);
        }
        let pending = ended_at_unix.saturating_sub(started_at_unix);
        let due = stalled || pending >= USAGE_SPAN_HEARTBEAT_SECS;
        (due && pending > 0).then(|| UsageSpanFragment {
            key: self.key.clone(),
            started_at_unix,
            ended_at_unix,
        })
    }

    /// Everything observed up to this tick, never past it.
    pub(super) fn close(&self, now_unix: i64) -> Option<UsageSpanFragment> {
        let ended_at_unix = self.attributable_end(now_unix);
        (ended_at_unix > self.pending_since_unix).then(|| UsageSpanFragment {
            key: self.key.clone(),
            started_at_unix: self.pending_since_unix,
            ended_at_unix,
        })
    }

    /// The tail a crash would take with it: what this state has accrued since
    /// the store last heard from it.
    pub(super) fn unflushed_tail(&self) -> Option<UsageSpanFragment> {
        (self.observed_at_unix > self.pending_since_unix).then(|| UsageSpanFragment {
            key: self.key.clone(),
            started_at_unix: self.pending_since_unix,
            ended_at_unix: self.observed_at_unix,
        })
    }

    /// Wall-clock end this tick may credit: a stalled or suspended tracker must
    /// not stretch the span across the gap.
    fn attributable_end(&self, now_unix: i64) -> i64 {
        if now_unix.saturating_sub(self.observed_at_unix) > self.max_gap_secs {
            self.observed_at_unix
        } else {
            now_unix
        }
    }
}
