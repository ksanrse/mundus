use super::*;

/// The delay before restart attempt `crash_streak` (1-based). The first
/// attempts use [`RESTART_DELAYS`]; past them the delay doubles from the last
/// entry until it hits [`MAX_RESTART_DELAY`]. The supervisor never stops
/// restarting — the collection path must survive a core that cannot stay up.
pub(crate) fn restart_delay(crash_streak: usize) -> Duration {
    let index = crash_streak.saturating_sub(1);
    if let Some(delay) = RESTART_DELAYS.get(index).copied() {
        return delay;
    }
    let last = RESTART_DELAYS[RESTART_DELAYS.len() - 1];
    // Past the initial delays the backoff doubles from the last entry:
    // attempt 4 waits 30s*2, attempt 5 waits 30s*4, and so on.
    let doublings = index.saturating_sub(RESTART_DELAYS.len() - 1) as u32;
    last.saturating_mul(2u32.saturating_pow(doublings))
        .min(MAX_RESTART_DELAY)
}

pub(crate) async fn wait_before_restart(
    state_path: &Path,
    crash_streak: usize,
    core_pid: Option<u32>,
    last_exit: Option<&ExitMetadata>,
) -> bool {
    let delay = restart_delay(crash_streak);
    write_state(state_path, "restarting", crash_streak, core_pid, last_exit);
    crate::observability::stderr(format!(
        "[mundus-engine] restart attempt {} in {}s",
        crash_streak,
        delay.as_secs()
    ));
    tokio::select! {
        _ = tokio::time::sleep(delay) => true,
        _ = tokio::signal::ctrl_c() => false,
    }
}

pub(crate) fn next_crash_streak(current: usize, ran_for: Duration) -> usize {
    if ran_for >= SUCCESSFUL_RUN {
        1
    } else {
        current.saturating_add(1)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ExitKind {
    #[cfg(test)]
    Intentional,
    Unexpected,
}

pub(crate) fn crash_streak_after_exit(current: usize, ran_for: Duration, kind: ExitKind) -> usize {
    match kind {
        #[cfg(test)]
        ExitKind::Intentional => current,
        ExitKind::Unexpected => next_crash_streak(current, ran_for),
    }
}

pub(crate) fn duration_ms(duration: Duration) -> u64 {
    duration.as_millis().min(u64::MAX as u128) as u64
}
