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

#[cfg(windows)]
use {
    super::{ark_request, ActiveSession, TrackerIdentity},
    crate::ark_host::ArkHost,
    serde_json::json,
    std::sync::Arc,
};

/// A state that keeps being in the foreground persists its new time this often.
const USAGE_SPAN_HEARTBEAT_SECS: i64 = 60;
/// Fragments a failed write owes the store. An ARK outage must not grow tracker
/// memory; past this the oldest range is dropped.
const MAX_OWED_FRAGMENTS: usize = 4;

/// What distinguishes one usage span from another. Idle and private belong to
/// the identity: the dashboard shows idle on its own, and a private span keeps
/// its flag instead of being folded into normal time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct UsageTimelineKey {
    tracked_app_id: String,
    window_title: Option<String>,
    is_idle: bool,
    is_private: bool,
}

impl UsageTimelineKey {
    /// Bit 0 — idle, bit 1 — private: the `flags` column of a usage day span.
    fn flags(&self) -> i64 {
        i64::from(self.is_idle) | (i64::from(self.is_private) << 1)
    }

    #[cfg(target_os = "windows")]
    pub(super) fn from_session(session: &ActiveSession) -> Self {
        Self {
            tracked_app_id: session.tracked_app.id.clone(),
            window_title: session.persisted_window_title.clone(),
            is_idle: session.current_is_idle,
            is_private: session.current_is_private,
        }
    }
}

/// One wall-clock range of one state. Adjacent ranges with the same key are the
/// same span once the store merges them.
#[derive(Debug, Clone, PartialEq, Eq)]
struct UsageSpanFragment {
    key: UsageTimelineKey,
    started_at_unix: i64,
    ended_at_unix: i64,
}

/// Where the active state stands between two ticks.
#[derive(Debug, Clone)]
struct UsageSpanCursor {
    max_gap_secs: i64,
    key: UsageTimelineKey,
    /// Wall clock the next fragment starts at: the end of the last persisted
    /// fragment, or the resume point after a skipped suspend.
    pending_since_unix: i64,
    /// Wall clock of the previous tick — the window this tick may attribute.
    observed_at_unix: i64,
}

impl UsageSpanCursor {
    /// Attribute this tick's window and return the fragment that is now due.
    fn advance(&mut self, now_unix: i64) -> Option<UsageSpanFragment> {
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
    fn close(&self, now_unix: i64) -> Option<UsageSpanFragment> {
        let ended_at_unix = self.attributable_end(now_unix);
        (ended_at_unix > self.pending_since_unix).then(|| UsageSpanFragment {
            key: self.key.clone(),
            started_at_unix: self.pending_since_unix,
            ended_at_unix,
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

/// The foreground timeline: turns per-tick observations into the smallest
/// fragment the store does not have yet.
#[derive(Debug)]
pub(super) struct UsageTimeline {
    max_gap_secs: i64,
    active: Option<UsageSpanCursor>,
    /// Fragments a write still owes the store, oldest first.
    owed: Vec<UsageSpanFragment>,
}

impl UsageTimeline {
    pub(super) fn new(poll_interval: std::time::Duration) -> Self {
        let gap = super::maximum_tick_gap(poll_interval);
        Self {
            max_gap_secs: i64::try_from(gap.as_secs()).unwrap_or(i64::MAX),
            active: None,
            owed: Vec::new(),
        }
    }

    /// One tracker tick: apply the foreground state and this tick's window, then
    /// persist what the store is missing. A failed write stays queued and is
    /// retried by the next tick, so the caller only logs the error.
    #[cfg(windows)]
    pub(super) async fn record_tick(
        &mut self,
        ark: &Arc<ArkHost>,
        identity: &TrackerIdentity,
        current: Option<UsageTimelineKey>,
        now_unix: i64,
        updated_at: &str,
    ) -> Result<(), String> {
        self.observe(current, now_unix);
        while let Some(fragment) = self.owed.first().cloned() {
            persist_compact_usage_span(ark, identity, &fragment, updated_at).await?;
            self.commit();
        }
        Ok(())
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
    /// one slot and grows in place; distinct states queue behind each other.
    fn queue(&mut self, fragment: UsageSpanFragment) {
        if let Some(waiting) = self.owed.last_mut() {
            if waiting.key == fragment.key && waiting.started_at_unix == fragment.started_at_unix {
                *waiting = fragment;
                return;
            }
        }
        if self.owed.len() >= MAX_OWED_FRAGMENTS {
            self.owed.remove(0);
        }
        self.owed.push(fragment);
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

#[cfg(windows)]
async fn persist_compact_usage_span(
    ark: &Arc<ArkHost>,
    identity: &TrackerIdentity,
    fragment: &UsageSpanFragment,
    updated_at: &str,
) -> Result<(), String> {
    ark_request(
        ark,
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
