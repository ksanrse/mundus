//! On-disk state files of the server, all inside the data dir:
//!
//! - `mundus-server.lock.json` — discovery record for the client subcommands
//!   (pid, http_port, auth_token, ...), written mode-0600 via engine-base's
//!   owner-only atomic writer. Never the Desktop `engine.lock.json`.
//! - `mundus-server-singleton.lock.db` — the SQLite WAL singleton that
//!   refuses a second server on the same data dir.
//! - `mundus-server-peer-ticket.json` — the peer ticket of a completed
//!   outgoing pairing, replayed on the next boot.
//! - `mundus-server-sync-port.txt` — the persisted sync port, reused across
//!   restarts so the iroh endpoint address stays stable and stored peer
//!   tickets remain valid.
//! - `ark.db`, `mundus-device-id.txt` — the kernel's own files, names
//!   unchanged from the Desktop Engine.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use engine_base::lock_file::{read_owner_only_json, write_owner_only_json};

pub(crate) const LOCK_FILE_NAME: &str = "mundus-server.lock.json";
pub(crate) const SINGLETON_FILE_NAME: &str = "mundus-server-singleton.lock.db";
pub(crate) const PEER_TICKET_FILE_NAME: &str = "mundus-server-peer-ticket.json";
/// Persisted sync port. Reused across restarts so the iroh endpoint address
/// — and therefore every peer's stored ticket — stays valid. Without this a
/// restarted loopback node (relays disabled, no discovery) is unreachable
/// at its old ticket forever.
pub(crate) const SYNC_PORT_FILE_NAME: &str = "mundus-server-sync-port.txt";
/// The Desktop Engine's discovery lock. Its presence in a data dir means the
/// dir is a Desktop profile — the server refuses to open it (exactly one
/// SQLite writer per data dir).
pub(crate) const DESKTOP_LOCK_FILE_NAME: &str = "engine.lock.json";

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct ServerLockFile {
    pub(crate) pid: u32,
    pub(crate) http_port: u16,
    pub(crate) auth_token: String,
    pub(crate) device_id: String,
    pub(crate) transport: String,
    #[serde(default)]
    pub(crate) transport_public_key: Option<String>,
    #[serde(default)]
    pub(crate) pairing_ticket: Option<String>,
    pub(crate) started_at: String,
}

pub(crate) struct LockGuard {
    path: PathBuf,
    written: bool,
}

impl LockGuard {
    pub(crate) fn new(data_dir: &Path) -> Self {
        Self {
            path: data_dir.join(LOCK_FILE_NAME),
            written: false,
        }
    }

    /// Remove a lock file left by a crashed previous run. Call only after
    /// the singleton is held: no live server can own the dir then.
    pub(crate) fn clear_stale(&self) -> Result<(), String> {
        remove_if_present(&self.path).map_err(|error| error.to_string())
    }

    pub(crate) fn write(&mut self, value: &ServerLockFile) -> Result<(), String> {
        write_owner_only_json(&self.path, value).map_err(|error| error.to_string())?;
        self.written = true;
        Ok(())
    }

    pub(crate) fn remove(&mut self) -> Result<(), String> {
        remove_if_present(&self.path).map_err(|error| error.to_string())?;
        self.written = false;
        Ok(())
    }
}

impl Drop for LockGuard {
    fn drop(&mut self) {
        if self.written {
            let _ = remove_if_present(&self.path);
        }
    }
}

fn remove_if_present(path: &Path) -> std::io::Result<()> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

/// Read the discovery lock of a running server (client subcommands).
pub(crate) fn read_lock(data_dir: &Path) -> Result<ServerLockFile, String> {
    read_owner_only_json(&data_dir.join(LOCK_FILE_NAME)).map_err(|error| {
        if error.kind() == ErrorKind::NotFound {
            format!(
                "no {LOCK_FILE_NAME} in {} — the server is not running",
                data_dir.display()
            )
        } else {
            format!("failed to read {LOCK_FILE_NAME}: {error}")
        }
    })
}

pub(crate) fn read_peer_ticket(data_dir: &Path) -> Result<Option<String>, String> {
    match read_owner_only_json::<String>(&peer_ticket_path(data_dir)) {
        Ok(ticket) => Ok(Some(ticket)),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(format!("failed to read server peer ticket: {error}")),
    }
}

pub(crate) fn write_peer_ticket(data_dir: &Path, ticket: &str) -> Result<(), String> {
    write_owner_only_json(&peer_ticket_path(data_dir), &ticket.to_string())
        .map_err(|error| error.to_string())
}

fn peer_ticket_path(data_dir: &Path) -> PathBuf {
    data_dir.join(PEER_TICKET_FILE_NAME)
}

/// Read the persisted sync port, if any. A missing or unparseable file is
/// treated as "no persisted port" — the caller allocates a fresh one.
pub(crate) fn read_sync_port(data_dir: &Path) -> Option<u16> {
    let path = data_dir.join(SYNC_PORT_FILE_NAME);
    let raw = std::fs::read_to_string(&path).ok()?;
    raw.trim().parse::<u16>().ok().filter(|port| *port != 0)
}

/// Persist the sync port so the next boot reuses it. Best-effort: a failure
/// to persist must not prevent the server from starting.
pub(crate) fn write_sync_port(data_dir: &Path, port: u16) {
    let path = data_dir.join(SYNC_PORT_FILE_NAME);
    if let Err(error) = std::fs::write(&path, port.to_string()) {
        tracing::warn!(%error, "failed to persist sync port; reconnect after restart may break");
    }
}

#[cfg(test)]
mod tests {
    use super::{
        read_lock, read_peer_ticket, read_sync_port, write_peer_ticket, write_sync_port, LockGuard,
        ServerLockFile, DESKTOP_LOCK_FILE_NAME, LOCK_FILE_NAME, PEER_TICKET_FILE_NAME,
        SINGLETON_FILE_NAME, SYNC_PORT_FILE_NAME,
    };

    fn lock() -> ServerLockFile {
        ServerLockFile {
            pid: 42,
            http_port: 1234,
            auth_token: "token".to_string(),
            device_id: "device-a".to_string(),
            transport: "iroh".to_string(),
            transport_public_key: Some("key".to_string()),
            pairing_ticket: Some("ticket".to_string()),
            started_at: "2026-12-24T00:00:00Z".to_string(),
        }
    }

    #[test]
    fn file_names_match_the_shipped_contract() {
        assert_eq!(LOCK_FILE_NAME, "mundus-server.lock.json");
        assert_eq!(SINGLETON_FILE_NAME, "mundus-server-singleton.lock.db");
        assert_eq!(PEER_TICKET_FILE_NAME, "mundus-server-peer-ticket.json");
        assert_eq!(SYNC_PORT_FILE_NAME, "mundus-server-sync-port.txt");
        assert_eq!(DESKTOP_LOCK_FILE_NAME, "engine.lock.json");
        assert_ne!(LOCK_FILE_NAME, DESKTOP_LOCK_FILE_NAME);
    }

    #[test]
    fn lock_is_atomic_and_guard_removes_it() {
        let directory = tempfile::tempdir().expect("temp dir");
        let lock_path = directory.path().join(LOCK_FILE_NAME);
        let mut guard = LockGuard::new(directory.path());
        guard.write(&lock()).expect("write lock");
        assert!(lock_path.exists());
        let persisted: ServerLockFile =
            engine_base::lock_file::read_owner_only_json(&lock_path).expect("read lock");
        assert_eq!(persisted.http_port, 1234);
        guard.remove().expect("remove lock");
        assert!(!lock_path.exists());
    }

    #[cfg(unix)]
    #[test]
    fn lock_file_is_owner_only() {
        use std::os::unix::fs::PermissionsExt;
        let directory = tempfile::tempdir().expect("temp dir");
        let lock_path = directory.path().join(LOCK_FILE_NAME);
        let mut guard = LockGuard::new(directory.path());
        guard.write(&lock()).expect("write lock");
        let mode = std::fs::metadata(&lock_path)
            .expect("metadata")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600, "lock file must be mode 0600, got {mode:o}");
    }

    #[test]
    fn read_lock_reports_a_stopped_server() {
        let directory = tempfile::tempdir().expect("temp dir");
        let error = read_lock(directory.path()).expect_err("no lock present");
        assert!(error.contains("not running"), "unexpected error: {error}");
    }

    #[test]
    fn peer_ticket_can_be_replayed() {
        let directory = tempfile::tempdir().expect("temp dir");
        assert_eq!(
            read_peer_ticket(directory.path()).expect("missing ticket"),
            None
        );
        write_peer_ticket(directory.path(), "ticket").expect("write ticket");
        assert_eq!(
            read_peer_ticket(directory.path()).expect("read ticket"),
            Some("ticket".to_string())
        );
        // A replacement ticket overwrites atomically.
        write_peer_ticket(directory.path(), "ticket-2").expect("rewrite ticket");
        assert_eq!(
            read_peer_ticket(directory.path()).expect("read ticket"),
            Some("ticket-2".to_string())
        );
    }

    #[test]
    fn sync_port_persists_across_reads() {
        let directory = tempfile::tempdir().expect("temp dir");
        assert_eq!(read_sync_port(directory.path()), None);
        write_sync_port(directory.path(), 43117);
        assert_eq!(read_sync_port(directory.path()), Some(43117));
        // A replacement port overwrites.
        write_sync_port(directory.path(), 43118);
        assert_eq!(read_sync_port(directory.path()), Some(43118));
    }

    #[test]
    fn sync_port_rejects_zero_and_garbage() {
        let directory = tempfile::tempdir().expect("temp dir");
        let path = directory.path().join(SYNC_PORT_FILE_NAME);
        std::fs::write(&path, "0").expect("write zero");
        assert_eq!(read_sync_port(directory.path()), None);
        std::fs::write(&path, "not-a-port").expect("write garbage");
        assert_eq!(read_sync_port(directory.path()), None);
        std::fs::write(&path, "99999").expect("write out of range");
        assert_eq!(read_sync_port(directory.path()), None);
    }
}
