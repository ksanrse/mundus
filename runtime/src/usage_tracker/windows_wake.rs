//! When the tracker looks again: the idle deadline and the fallback poll.
//!
//! Everything else the tracker reacts to arrives as an event. Idle is the one
//! state Win32 reports as elapsed time rather than as an event: `GetLastInputInfo`
//! returns the tick of the last input, so the instant a user becomes idle is
//! known in advance. Sleeping until that instant puts the idle boundary within a
//! second of the truth, and the fallback poll stays the only recurring wakeup.

use std::time::{Duration, Instant};

/// Shortest pause between two observations. A burst of foreground switches
/// would otherwise produce a tick per switch, and sub-second spans are noise in
/// the timeline.
pub(super) const MIN_TICK_GAP: Duration = Duration::from_millis(250);

/// One idle reading: how long the machine has gone without input.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct IdleState {
    idle_for: Duration,
}

impl IdleState {
    /// Reads the platform idle clock. A failure leaves the tracker without an
    /// idle deadline for this tick; the fallback poll still catches the
    /// transition.
    pub(super) fn current() -> Result<Self, String> {
        super::windows_capture::current_idle_duration().map(Self::from_idle_for)
    }

    /// Test seam: a reading is exactly the input gap it reports.
    pub(super) const fn from_idle_for(idle_for: Duration) -> Self {
        Self { idle_for }
    }

    /// Idle is a threshold on the input gap, so a gap already at the threshold
    /// counts: the same comparison the foreground capture applies.
    pub(super) fn is_idle(&self, threshold: Duration) -> bool {
        self.idle_for >= threshold
    }

    /// Time left before this reading reaches `threshold`, or `None` when the
    /// machine is already idle — there is no deadline to sleep to.
    pub(super) fn becomes_idle_in(&self, threshold: Duration) -> Option<Duration> {
        threshold
            .checked_sub(self.idle_for)
            .filter(|left| !left.is_zero())
    }
}

/// The next instant the tracker looks again: the idle boundary when it comes
/// first, the fallback poll otherwise, and never sooner than [`MIN_TICK_GAP`].
///
/// The floor is what keeps the loop out of a busy spin. A deadline that has
/// already passed — a clock that jumped, a configured poll of zero — would
/// otherwise complete a sleep immediately, and the next observation would
/// compute the same expired deadline.
pub(super) fn next_wake(
    now: Instant,
    fallback: Duration,
    becomes_idle_in: Option<Duration>,
) -> Instant {
    let floor = now.checked_add(MIN_TICK_GAP).unwrap_or(now);
    let poll_at = now.checked_add(fallback).unwrap_or(floor);
    let idle_at = becomes_idle_in
        .and_then(|left| now.checked_add(left))
        .unwrap_or(poll_at);
    idle_at.min(poll_at).max(floor)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(ms: u64) -> Instant {
        Instant::now() + Duration::from_millis(ms)
    }

    #[test]
    fn idle_boundary_wins_over_the_fallback_poll() {
        let now = at(0);
        let wake = next_wake(
            now,
            Duration::from_secs(5),
            Some(Duration::from_millis(900)),
        );
        assert_eq!(wake, now + Duration::from_millis(900));
    }

    #[test]
    fn fallback_poll_covers_an_awake_machine() {
        let now = at(0);
        let wake = next_wake(now, Duration::from_secs(5), None);
        assert_eq!(wake, now + Duration::from_secs(5));
    }

    #[test]
    fn the_fallback_poll_keeps_a_later_idle_boundary_in_check() {
        // Idle arrives in six seconds, but the poll still looks every two: the
        // poll is the safety net for a missed event, not a hint.
        let now = at(0);
        let wake = next_wake(now, Duration::from_secs(2), Some(Duration::from_secs(6)));
        assert_eq!(wake, now + Duration::from_secs(2));
    }

    #[test]
    fn an_imminent_idle_boundary_cannot_spin_the_loop() {
        // Regression guard: a deadline one millisecond away, or zero, must not
        // turn into a zero-length sleep that re-arms itself immediately.
        let now = at(0);
        for idle_in in [Duration::ZERO, Duration::from_millis(1)] {
            let wake = next_wake(now, Duration::from_secs(5), Some(idle_in));
            assert_eq!(wake, now + MIN_TICK_GAP);
        }
    }

    #[test]
    fn a_zero_poll_interval_still_pauses() {
        let now = at(0);
        let wake = next_wake(now, Duration::ZERO, None);
        assert_eq!(wake, now + MIN_TICK_GAP);
    }

    #[test]
    fn every_wakeup_is_strictly_in_the_future() {
        let now = at(0);
        for fallback in [
            Duration::ZERO,
            Duration::from_millis(1),
            Duration::from_secs(30),
        ] {
            for idle_in in [None, Some(Duration::ZERO), Some(Duration::from_secs(1))] {
                assert!(next_wake(now, fallback, idle_in) > now);
            }
        }
    }

    #[test]
    fn idle_starts_exactly_at_the_threshold() {
        let threshold = Duration::from_secs(180);
        assert!(!IdleState::from_idle_for(threshold - Duration::from_millis(1)).is_idle(threshold));
        assert!(IdleState::from_idle_for(threshold).is_idle(threshold));
        assert!(IdleState::from_idle_for(threshold + Duration::from_secs(1)).is_idle(threshold));
    }

    #[test]
    fn becomes_idle_in_counts_down_to_the_threshold() {
        let threshold = Duration::from_secs(180);
        assert_eq!(
            IdleState::from_idle_for(Duration::from_secs(179)).becomes_idle_in(threshold),
            Some(Duration::from_secs(1))
        );
        assert_eq!(
            IdleState::from_idle_for(threshold - Duration::from_millis(1))
                .becomes_idle_in(threshold),
            Some(Duration::from_millis(1))
        );
        assert_eq!(
            IdleState::from_idle_for(threshold).becomes_idle_in(threshold),
            None
        );
        assert_eq!(
            IdleState::from_idle_for(threshold + Duration::from_secs(60))
                .becomes_idle_in(threshold),
            None
        );
        assert_eq!(
            IdleState::from_idle_for(Duration::ZERO).becomes_idle_in(threshold),
            Some(threshold)
        );
    }
}
