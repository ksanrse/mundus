//! Liveness check for the discovery lock, used by the client subcommands.
//!
//! A lock file left behind by a SIGKILLed server is stale: the client must
//! report "not running" (exit 3) instead of a connection error, and may
//! clear the file — but only after the recorded pid is confirmed dead and
//! only if the file still holds exactly what was validated, so a freshly
//! started server's new lock is never deleted by a racing client.

use std::path::Path;

use engine_base::auth::{self, AuthError};

use mundus_node::lock::{self, ServerLockFile, LOCK_FILE_NAME};

pub(crate) enum Presence {
    /// No lock file at all.
    NotRunning,
    /// Lock present and the recorded pid is alive (same user or foreign —
    /// either way we do not touch it).
    Running(ServerLockFile),
    /// Lock present but the recorded pid is confirmed dead.
    Stale(ServerLockFile),
}

pub(crate) fn check(data_dir: &Path) -> Result<Presence, String> {
    let path = data_dir.join(LOCK_FILE_NAME);
    if !path.exists() {
        return Ok(Presence::NotRunning);
    }
    let lock = match lock::read_lock(data_dir) {
        Ok(lock) => lock,
        Err(error) => {
            // The file disappeared between the exists check and the read
            // (a stopping server removed it): that is simply not running.
            if !path.exists() {
                return Ok(Presence::NotRunning);
            }
            return Err(error);
        }
    };
    match auth::validate_pid_belongs_to_current_user(lock.pid) {
        Ok(()) | Err(AuthError::ForeignUserPid { .. }) => Ok(Presence::Running(lock)),
        Err(AuthError::PidNotFound { .. }) => Ok(Presence::Stale(lock)),
        Err(AuthError::Other(message)) => Err(format!(
            "cannot confirm whether pid {} is alive: {message}",
            lock.pid
        )),
    }
}

/// Remove a confirmed-stale lock, but only if the file still holds exactly
/// the record that was validated — a new server may have written its own
/// lock in the meantime, and that one must survive.
pub(crate) fn remove_if_unchanged(
    data_dir: &Path,
    expected: &ServerLockFile,
) -> Result<bool, String> {
    let path = data_dir.join(LOCK_FILE_NAME);
    let current = match lock::read_lock(data_dir) {
        Ok(current) => current,
        Err(_) => return Ok(false), // already gone or replaced by something unreadable
    };
    if current.pid != expected.pid
        || current.started_at != expected.started_at
        || current.http_port != expected.http_port
    {
        return Ok(false);
    }
    std::fs::remove_file(&path).map_err(|error| format!("failed to remove stale lock: {error}"))?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::{check, remove_if_unchanged, Presence};
    use mundus_node::lock::{LockGuard, ServerLockFile};

    fn lock_with_pid(pid: u32) -> ServerLockFile {
        ServerLockFile {
            pid,
            http_port: 1234,
            auth_token: "token".to_string(),
            device_id: "device-a".to_string(),
            transport: "iroh".to_string(),
            transport_public_key: None,
            pairing_ticket: None,
            started_at: "2026-12-25T00:00:00Z".to_string(),
            official_build: Some(false),
        }
    }

    #[test]
    fn no_lock_means_not_running() {
        let dir = tempfile::tempdir().expect("temp dir");
        assert!(matches!(
            check(dir.path()).expect("presence"),
            Presence::NotRunning
        ));
    }

    #[test]
    fn live_pid_is_running() {
        let dir = tempfile::tempdir().expect("temp dir");
        let mut guard = LockGuard::new(dir.path());
        guard
            .write(&lock_with_pid(std::process::id()))
            .expect("write lock");
        assert!(matches!(
            check(dir.path()).expect("presence"),
            Presence::Running(_)
        ));
    }

    #[test]
    fn dead_pid_is_stale_and_removable_only_while_unchanged() {
        let dir = tempfile::tempdir().expect("temp dir");
        // PIDs above 2^22 do not exist on any supported OS (same trick as
        // engine-base's auth tests).
        let stale = lock_with_pid(0x7FFF_FFFF);
        let mut guard = LockGuard::new(dir.path());
        guard.write(&stale).expect("write lock");

        let Presence::Stale(found) = check(dir.path()).expect("presence") else {
            panic!("expected a stale lock");
        };
        assert_eq!(found.pid, stale.pid);

        // A different record in the file means a new server took over:
        // refuse to remove it.
        let mut guard2 = LockGuard::new(dir.path());
        let mut replacement = lock_with_pid(0x7FFF_FFFF);
        replacement.started_at = "2026-12-25T00:00:01Z".to_string();
        guard2.write(&replacement).expect("write replacement");
        assert!(!remove_if_unchanged(dir.path(), &stale).expect("check unchanged"));
        assert!(dir.path().join(mundus_node::lock::LOCK_FILE_NAME).exists());

        // The unchanged stale record is removed.
        guard2.write(&stale).expect("restore stale");
        assert!(remove_if_unchanged(dir.path(), &stale).expect("remove stale"));
        assert!(!dir.path().join(mundus_node::lock::LOCK_FILE_NAME).exists());
    }
}
