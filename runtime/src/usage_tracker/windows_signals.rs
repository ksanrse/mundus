//! The tracker's view of a platform transition, and the coalescing it lands in.
//!
//! A transition is a bit, not a queued message: a burst of foreground switches
//! between two observations is still one change, and an unlock that arrives
//! while the tracker is busy must not be forgotten. Draining the bits is
//! therefore the only way an event is consumed, and it reports each distinct
//! transition once, in a fixed order, so a lock-then-suspend sequence applies
//! deterministically.
//!
//! This module is the pure part: no Win32 calls, no threads. The pump in
//! `windows_events` only sets bits and wakes the waiting task.

use std::sync::atomic::AtomicU8;

use tokio::sync::Notify;

pub(super) const PENDING_FOREGROUND: u8 = 1 << 0;
pub(super) const PENDING_LOCKED: u8 = 1 << 1;
pub(super) const PENDING_UNLOCKED: u8 = 1 << 2;
pub(super) const PENDING_SUSPENDED: u8 = 1 << 3;
pub(super) const PENDING_RESUMED: u8 = 1 << 4;

/// One thing the platform reported since the previous observation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TrackerEvent {
    ForegroundChanged,
    SessionLocked,
    SessionUnlocked,
    Suspended,
    Resumed,
}

const PENDING_EVENTS: [(u8, TrackerEvent); 5] = [
    (PENDING_FOREGROUND, TrackerEvent::ForegroundChanged),
    (PENDING_LOCKED, TrackerEvent::SessionLocked),
    (PENDING_UNLOCKED, TrackerEvent::SessionUnlocked),
    (PENDING_SUSPENDED, TrackerEvent::Suspended),
    (PENDING_RESUMED, TrackerEvent::Resumed),
];

/// Bits the next drain must report, plus the wakeup that gets there.
#[derive(Debug, Default)]
pub(super) struct PendingSignals {
    pub(super) pending: AtomicU8,
    pub(super) notify: Notify,
}

/// Expands the pending bits into events. Repeated transitions of one kind
/// collapse into one bit, so a hundred foreground hooks between two
/// observations still report a single change.
pub(super) fn drain(pending: u8) -> Vec<TrackerEvent> {
    PENDING_EVENTS
        .iter()
        .filter(|(bit, _)| pending & bit != 0)
        .map(|(_, event)| *event)
        .collect()
}

/// Whether the tracker may attribute time to a foreground window.
///
/// Locked and asleep are separate flags, not one enum: a laptop that locks and
/// then sleeps is still locked when it wakes, and clearing one must not clear
/// the other. Time observed while either flag is set belongs to nobody.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Attribution {
    locked: bool,
    asleep: bool,
}

impl Attribution {
    /// Starts from the platform's own answer. The pump reports transitions
    /// only, so a tracker that starts on a locked machine would otherwise
    /// attribute the lock screen as foreground time until the first unlock.
    pub(super) fn starting(locked: Option<bool>) -> Self {
        Self {
            locked: locked.unwrap_or(false),
            asleep: false,
        }
    }

    /// Applies one platform event. Repeated events are idempotent, so a
    /// duplicated `WM_POWERBROADCAST` cannot double-count anything.
    pub(super) fn apply(&mut self, event: TrackerEvent) {
        match event {
            TrackerEvent::ForegroundChanged => {}
            TrackerEvent::SessionLocked => self.locked = true,
            TrackerEvent::SessionUnlocked => self.locked = false,
            TrackerEvent::Suspended => self.asleep = true,
            TrackerEvent::Resumed => self.asleep = false,
        }
    }

    /// No time may be attributed while the user is away or the machine is
    /// asleep, however short the gap.
    pub(super) fn is_paused(&self) -> bool {
        self.locked || self.asleep
    }

    /// Label for diagnostics: why attribution is paused, or that it is not.
    pub(super) fn reason(&self) -> &'static str {
        match (self.locked, self.asleep) {
            (true, true) => "locked+asleep",
            (true, false) => "locked",
            (false, true) => "asleep",
            (false, false) => "none",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lock_and_suspend_are_independent() {
        let mut attribution = Attribution::default();
        assert!(!attribution.is_paused());

        attribution.apply(TrackerEvent::SessionLocked);
        assert!(attribution.is_paused());
        assert_eq!(attribution.reason(), "locked");

        // A laptop that sleeps while locked wakes up still locked.
        attribution.apply(TrackerEvent::Suspended);
        assert_eq!(attribution.reason(), "locked+asleep");
        attribution.apply(TrackerEvent::Resumed);
        assert_eq!(attribution.reason(), "locked");
        assert!(attribution.is_paused());

        attribution.apply(TrackerEvent::SessionUnlocked);
        assert!(!attribution.is_paused());
        assert_eq!(attribution.reason(), "none");
    }

    #[test]
    fn repeated_events_are_idempotent() {
        let mut attribution = Attribution::default();
        for _ in 0..3 {
            attribution.apply(TrackerEvent::Suspended);
        }
        attribution.apply(TrackerEvent::Resumed);
        assert!(!attribution.is_paused());

        // An unlock without a lock must not invent a pause.
        attribution.apply(TrackerEvent::SessionUnlocked);
        assert!(!attribution.is_paused());

        attribution.apply(TrackerEvent::ForegroundChanged);
        assert!(!attribution.is_paused());
    }

    #[test]
    fn a_tracker_that_starts_locked_pauses_until_the_first_unlock() {
        let mut attribution = Attribution::starting(Some(true));
        assert!(attribution.is_paused());

        attribution.apply(TrackerEvent::SessionUnlocked);
        assert!(!attribution.is_paused());

        // An unknown answer keeps the previous behaviour and attributes time.
        assert!(!Attribution::starting(None).is_paused());
        assert!(!Attribution::starting(Some(false)).is_paused());
    }

    #[test]
    fn draining_reports_a_lock_before_a_following_suspend() {
        assert_eq!(
            drain(PENDING_SUSPENDED | PENDING_LOCKED),
            vec![TrackerEvent::SessionLocked, TrackerEvent::Suspended]
        );
        assert_eq!(
            drain(PENDING_RESUMED | PENDING_UNLOCKED | PENDING_FOREGROUND),
            vec![
                TrackerEvent::ForegroundChanged,
                TrackerEvent::SessionUnlocked,
                TrackerEvent::Resumed
            ]
        );
    }

    #[test]
    fn a_burst_of_transitions_collapses_to_one_event() {
        // Regression guard: the hook fires per window switch while the tracker
        // is busy; each kind must survive as one event, not one per callback.
        let signals = PendingSignals::default();
        for _ in 0..100 {
            signals
                .pending
                .fetch_or(PENDING_FOREGROUND, std::sync::atomic::Ordering::AcqRel);
        }
        let pending = signals.pending.swap(0, std::sync::atomic::Ordering::AcqRel);
        assert_eq!(drain(pending), vec![TrackerEvent::ForegroundChanged]);
        assert_eq!(drain(pending), vec![TrackerEvent::ForegroundChanged]);
        assert!(drain(0).is_empty());
    }
}
