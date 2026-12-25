//! Bounded graceful shutdown.
//!
//! Every step of the server shutdown path has an explicit deadline, so the
//! worst graceful path is a known constant and the `stop` CLI can wait
//! safely longer than it. The lock file is removed only after the Mundus Core writer
//! has closed, so clients never observe a half-shut-down server as running.

use std::time::Duration;

/// Joining the control server task after the shutdown signal.
pub(crate) const CONTROL_STOP_TIMEOUT: Duration = Duration::from_secs(5);
/// Joining the pairing-state pump after the shutdown signal.
pub(crate) const PUMP_STOP_TIMEOUT: Duration = Duration::from_secs(5);
/// Bounded `sync.stop` call during shutdown; a stuck sync must not skip the
/// database close.
pub(crate) const SYNC_STOP_TIMEOUT: Duration = Duration::from_secs(10);
/// Deadline handed to `MundusCoreService::shutdown` for draining and closing the
/// database owner.
pub(crate) const MUNDUS_CORE_SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(30);

/// Worst-case graceful shutdown: every bounded step runs sequentially
/// (5 + 5 + 10 + 30 = 50s) plus margin for lock removal and process exit.
pub(crate) const GRACEFUL_SHUTDOWN_BUDGET: Duration = Duration::from_secs(60);

/// How long the `stop` CLI waits for the lock file to disappear. Safely
/// longer than [`GRACEFUL_SHUTDOWN_BUDGET`].
pub(crate) const CLI_STOP_TIMEOUT: Duration = Duration::from_secs(90);

#[cfg(test)]
mod tests {
    use super::{
        CLI_STOP_TIMEOUT, CONTROL_STOP_TIMEOUT, GRACEFUL_SHUTDOWN_BUDGET,
        MUNDUS_CORE_SHUTDOWN_TIMEOUT, PUMP_STOP_TIMEOUT, SYNC_STOP_TIMEOUT,
    };
    use std::time::Duration;

    #[test]
    fn cli_deadline_exceeds_the_worst_graceful_path() {
        let steps = CONTROL_STOP_TIMEOUT
            + PUMP_STOP_TIMEOUT
            + SYNC_STOP_TIMEOUT
            + MUNDUS_CORE_SHUTDOWN_TIMEOUT;
        assert!(
            GRACEFUL_SHUTDOWN_BUDGET >= steps,
            "budget {:?} must cover the summed steps {:?}",
            GRACEFUL_SHUTDOWN_BUDGET,
            steps
        );
        assert!(
            CLI_STOP_TIMEOUT > GRACEFUL_SHUTDOWN_BUDGET,
            "CLI stop {:?} must wait longer than the graceful budget {:?}",
            CLI_STOP_TIMEOUT,
            GRACEFUL_SHUTDOWN_BUDGET
        );
        assert_eq!(GRACEFUL_SHUTDOWN_BUDGET, Duration::from_secs(60));
        assert_eq!(CLI_STOP_TIMEOUT, Duration::from_secs(90));
    }
}
