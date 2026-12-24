use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::lock_file::{read_owner_only_json, write_owner_only_json};

pub(crate) const LOCK_FILE_NAME: &str = "syncd.lock.json";
const PEER_TICKET_FILE_NAME: &str = "syncd-peer-ticket.json";

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct SyncdLockFile {
    pub(crate) pid: u32,
    pub(crate) control_port: u16,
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

    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    pub(crate) fn clear_stale(&self) -> Result<(), String> {
        remove_if_present(&self.path).map_err(|error| error.to_string())
    }

    pub(crate) fn write(&mut self, value: &SyncdLockFile) -> Result<(), String> {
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

pub(crate) fn read_peer_ticket(data_dir: &Path) -> Result<Option<String>, String> {
    match read_owner_only_json::<String>(&peer_ticket_path(data_dir)) {
        Ok(ticket) => Ok(Some(ticket)),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(format!("failed to read syncd peer ticket: {error}")),
    }
}

pub(crate) fn write_peer_ticket(data_dir: &Path, ticket: &str) -> Result<(), String> {
    write_owner_only_json(&peer_ticket_path(data_dir), &ticket.to_string())
        .map_err(|error| error.to_string())
}

pub(crate) fn remove_peer_ticket(data_dir: &Path) -> Result<(), String> {
    remove_if_present(&peer_ticket_path(data_dir)).map_err(|error| error.to_string())
}

fn peer_ticket_path(data_dir: &Path) -> PathBuf {
    data_dir.join(PEER_TICKET_FILE_NAME)
}

#[cfg(test)]
mod tests {
    use super::{
        read_peer_ticket, remove_peer_ticket, write_peer_ticket, LockGuard, SyncdLockFile,
    };

    fn lock() -> SyncdLockFile {
        SyncdLockFile {
            pid: 42,
            control_port: 1234,
            auth_token: "token".to_string(),
            device_id: "device-a".to_string(),
            transport: "iroh".to_string(),
            transport_public_key: Some("key".to_string()),
            pairing_ticket: Some("ticket".to_string()),
            started_at: "2026-12-24T00:00:00Z".to_string(),
        }
    }

    #[test]
    fn lock_is_atomic_and_guard_removes_it() {
        let directory = tempfile::tempdir().expect("temp dir");
        let mut guard = LockGuard::new(directory.path());
        guard.write(&lock()).expect("write lock");
        assert!(guard.path().exists());
        let persisted: SyncdLockFile =
            crate::lock_file::read_owner_only_json(guard.path()).expect("read lock");
        assert_eq!(persisted.control_port, 1234);
        guard.remove().expect("remove lock");
        assert!(!guard.path().exists());
    }

    #[test]
    fn peer_ticket_can_be_replayed_and_removed() {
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
        remove_peer_ticket(directory.path()).expect("remove ticket");
        assert_eq!(
            read_peer_ticket(directory.path()).expect("missing ticket"),
            None
        );
    }
}
