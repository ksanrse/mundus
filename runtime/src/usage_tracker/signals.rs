//! The tracker's view of a platform transition, and the coalescing it lands in.
//!
//! A transition is a state, not a queued message: the last transition of an
//! axis is the one that survives, so a burst of foreground switches between two
//! observations is still one change, and an unlock that is locked again before
//! the next observation leaves attribution paused. Draining the state is
//! therefore the only way an event is consumed, and it reports each axis once,
//! in a fixed order, so a lock-then-suspend sequence applies deterministically.
//!
//! This module is the pure part: no Win32 calls, no threads. The pump in
//! `windows_events` only records transitions and wakes the waiting task.

use std::sync::atomic::{AtomicU8, Ordering};

use tokio::sync::Notify;

/// A foreground switch happened. Repeated switches before the next drain
/// collapse into this one bit: they are one change, not one event each.
const PENDING_FOREGROUND: u8 = 1 << 0;

/// Each two-bit field holds the direction of its axis' last transition; zero
/// means the axis did not move since the previous drain. A later transition
/// overwrites an earlier one, so the state that survives is the one the machine
/// ended in, whatever order the callbacks ran in.
const LOCK_SHIFT: u32 = 1;
const POWER_SHIFT: u32 = 3;
const AXIS_MASK: u8 = 0b11;
/// The axis moved towards "away from the machine": locked, or suspended.
const AXIS_ENGAGED: u8 = 1;
/// The axis moved back: unlocked, or resumed.
const AXIS_RELEASED: u8 = 2;

/// One thing the platform reported since the previous observation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TrackerEvent {
    ForegroundChanged,
    SessionLocked,
    SessionUnlocked,
    Suspended,
    Resumed,
}

/// The transitions the next drain must report, plus the wakeup that gets there.
#[derive(Debug, Default)]
pub(super) struct PendingSignals {
    pending: AtomicU8,
    notify: Notify,
}

impl PendingSignals {
    /// Records a transition and wakes the tracker. Called from OS callbacks, so
    /// it must not allocate, block or unwind.
    pub(super) fn raise(&self, event: TrackerEvent) {
        match event {
            TrackerEvent::ForegroundChanged => {
                self.pending.fetch_or(PENDING_FOREGROUND, Ordering::AcqRel);
            }
            TrackerEvent::SessionLocked => set_axis(&self.pending, LOCK_SHIFT, AXIS_ENGAGED),
            TrackerEvent::SessionUnlocked => set_axis(&self.pending, LOCK_SHIFT, AXIS_RELEASED),
            TrackerEvent::Suspended => set_axis(&self.pending, POWER_SHIFT, AXIS_ENGAGED),
            TrackerEvent::Resumed => set_axis(&self.pending, POWER_SHIFT, AXIS_RELEASED),
        }
        self.notify.notify_one();
    }

    /// Resolves on the next transition. Safe to race against a timer: a
    /// transition recorded before the wait starts leaves a permit behind.
    pub(super) async fn changed(&self) {
        self.notify.notified().await;
    }

    /// Everything reported since the previous call.
    pub(super) fn take(&self) -> Vec<TrackerEvent> {
        drain(self.pending.swap(0, Ordering::AcqRel))
    }
}

/// Replaces one axis field without disturbing the others. A single
/// compare-and-swap keeps the write whole against the drain, so a transition
/// that arrives while the tracker is draining waits for the next tick instead
/// of being lost.
fn set_axis(pending: &AtomicU8, shift: u32, direction: u8) {
    let mask = AXIS_MASK << shift;
    let _ = pending.try_update(Ordering::AcqRel, Ordering::Acquire, |current| {
        Some((current & !mask) | (direction << shift))
    });
}

/// Expands the pending state into events, one per axis, in a fixed order.
fn drain(pending: u8) -> Vec<TrackerEvent> {
    let mut events = Vec::with_capacity(3);
    if pending & PENDING_FOREGROUND != 0 {
        events.push(TrackerEvent::ForegroundChanged);
    }
    match (pending >> LOCK_SHIFT) & AXIS_MASK {
        AXIS_ENGAGED => events.push(TrackerEvent::SessionLocked),
        AXIS_RELEASED => events.push(TrackerEvent::SessionUnlocked),
        _ => {}
    }
    match (pending >> POWER_SHIFT) & AXIS_MASK {
        AXIS_ENGAGED => events.push(TrackerEvent::Suspended),
        AXIS_RELEASED => events.push(TrackerEvent::Resumed),
        _ => {}
    }
    events
}

/// Whether a tick has to ask the desktop for the lock state.
///
/// `WM_WTSSESSION_CHANGE` is the precise source, but it needs a registration
/// that a remote or service session can refuse. Without it no lock event ever
/// arrives, so a poll that read the lock only at startup would never notice a
/// lock — and, worse, would stay paused forever after a missed unlock. A
/// transition that did arrive in this very tick wins over the query: at that
/// moment the query can still report the desktop the transition is leaving.
pub(super) fn needs_desktop_lock_probe(events: &[TrackerEvent], lock_events: bool) -> bool {
    let transitioned = events.iter().any(|event| {
        matches!(
            event,
            TrackerEvent::SessionLocked | TrackerEvent::SessionUnlocked
        )
    });
    !transitioned && !lock_events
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

    /// Takes the desktop's answer for the lock, leaving the sleep flag alone:
    /// only a resume event ends sleep, and only this query can end a lock that
    /// the notification never reported. `None` — the platform refused to
    /// answer — keeps the previous guess instead of inventing an unlock.
    pub(super) fn reconcile_locked(&mut self, locked: Option<bool>) {
        if let Some(locked) = locked {
            self.locked = locked;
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

    fn raised(reports: &[TrackerEvent]) -> Vec<TrackerEvent> {
        let signals = PendingSignals::default();
        for event in reports {
            signals.raise(*event);
        }
        signals.take()
    }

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
    fn the_last_transition_of_an_axis_wins_whatever_the_order() {
        // Unlock and lock inside one tick must leave the machine locked; the
        // reverse must leave it unlocked. A fixed pair of bits would report
        // both and let the drain order decide instead of the platform.
        assert_eq!(
            raised(&[TrackerEvent::SessionUnlocked]),
            vec![TrackerEvent::SessionUnlocked]
        );
        assert_eq!(
            raised(&[TrackerEvent::SessionUnlocked, TrackerEvent::SessionLocked]),
            vec![TrackerEvent::SessionLocked]
        );
        assert_eq!(
            raised(&[
                TrackerEvent::SessionLocked,
                TrackerEvent::SessionUnlocked,
                TrackerEvent::SessionLocked
            ]),
            vec![TrackerEvent::SessionLocked]
        );
    }

    #[test]
    fn a_suspend_and_a_resume_in_one_tick_charge_no_pause() {
        // The machine went to sleep and came back between two ticks: nothing
        // was missed, so the tick that observes both must not pause.
        let events = raised(&[TrackerEvent::Suspended, TrackerEvent::Resumed]);
        assert_eq!(events, vec![TrackerEvent::Resumed]);
        let mut attribution = Attribution::default();
        for event in &events {
            attribution.apply(*event);
        }
        assert!(!attribution.is_paused());

        // The opposite order is a machine that just fell asleep.
        let events = raised(&[TrackerEvent::Resumed, TrackerEvent::Suspended]);
        assert_eq!(events, vec![TrackerEvent::Suspended]);
        let mut attribution = Attribution::default();
        for event in &events {
            attribution.apply(*event);
        }
        assert!(attribution.is_paused());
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
    fn reconciling_the_lock_keeps_the_sleep_flag() {
        let mut attribution = Attribution::default();
        attribution.apply(TrackerEvent::Suspended);

        // A poll that finds the workstation unlocked ends the lock and nothing
        // else: the machine is still asleep.
        attribution.reconcile_locked(Some(false));
        assert_eq!(attribution.reason(), "asleep");

        attribution.reconcile_locked(Some(true));
        assert_eq!(attribution.reason(), "locked+asleep");

        // The platform refused to answer: the previous lock stands.
        attribution.reconcile_locked(None);
        assert_eq!(attribution.reason(), "locked+asleep");
    }

    #[test]
    fn a_locked_workstation_is_probed_only_without_lock_notifications() {
        // With `WM_WTSSESSION_CHANGE` registered, the events are the witness.
        assert!(!needs_desktop_lock_probe(&[], true));
        assert!(!needs_desktop_lock_probe(
            &[TrackerEvent::ForegroundChanged],
            true
        ));
        assert!(!needs_desktop_lock_probe(
            &[TrackerEvent::SessionLocked],
            true
        ));

        // Without the registration no lock event can arrive, so every tick has
        // to look. Regression: reading the lock only at startup never noticed
        // a lock, and never noticed the unlock that ends it.
        assert!(needs_desktop_lock_probe(&[], false));
        assert!(needs_desktop_lock_probe(
            &[TrackerEvent::ForegroundChanged, TrackerEvent::Resumed],
            false
        ));

        // A transition that did arrive decides its own tick: the query can
        // still see the desktop being left.
        assert!(!needs_desktop_lock_probe(
            &[TrackerEvent::SessionUnlocked],
            false
        ));
    }

    #[test]
    fn draining_reports_a_lock_before_a_following_suspend() {
        let both = (AXIS_ENGAGED << LOCK_SHIFT) | (AXIS_ENGAGED << POWER_SHIFT);
        assert_eq!(
            drain(both),
            vec![TrackerEvent::SessionLocked, TrackerEvent::Suspended]
        );
        let mixed =
            PENDING_FOREGROUND | (AXIS_RELEASED << LOCK_SHIFT) | (AXIS_RELEASED << POWER_SHIFT);
        assert_eq!(
            drain(mixed),
            vec![
                TrackerEvent::ForegroundChanged,
                TrackerEvent::SessionUnlocked,
                TrackerEvent::Resumed
            ]
        );
        assert!(drain(0).is_empty());
    }

    #[test]
    fn a_burst_of_transitions_collapses_to_one_event() {
        // Regression guard: the hook fires per window switch while the tracker
        // is busy; each kind must survive as one event, not one per callback.
        assert_eq!(
            raised(&[TrackerEvent::ForegroundChanged; 100]),
            vec![TrackerEvent::ForegroundChanged]
        );
        assert_eq!(
            raised(&[TrackerEvent::SessionLocked; 5]),
            vec![TrackerEvent::SessionLocked]
        );
    }
}
