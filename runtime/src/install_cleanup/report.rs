//! Classification outcomes and the per-pass report of `install_cleanup`.

/// Why a version dir was kept, eligible, deleted or refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Disposition {
    /// The running Engine's own version dir.
    Current,
    /// `current.json` names this version while the exe runs another one.
    Pointer,
    /// The one previous version kept for a manual rollback.
    Rollback,
    /// Newer than current — a rolled-back install must not lose it.
    Newer,
    /// Not a strict install-version name — never touched.
    Unknown,
    /// Inside the grace period (or its mtime cannot be read).
    Young,
    /// A live process image sits inside this dir.
    Running,
    /// The process check could not run (no enumeration backend) — fail
    /// closed.
    Unverified,
    /// Referenced by a lock file's `engine_version`.
    Locked,
    /// Eligible; deleted only when opted in.
    Removable,
    /// Was eligible and is now deleted.
    Removed,
    /// Deletion failed (in-use rename guard or I/O) — retried next pass.
    Refused,
}

#[derive(Debug)]
pub struct EntryReport {
    pub version: String,
    pub disposition: Disposition,
}

#[derive(Debug, Default)]
pub struct CleanupReport {
    pub dry_run: bool,
    /// `current.json` and the running exe disagree: nothing is deleted even
    /// when opted in (ambiguous mid-update state).
    pub ambiguous_pointer: bool,
    pub current: String,
    pub rollback: Option<String>,
    pub entries: Vec<EntryReport>,
    pub removed_bytes: u64,
    pub removed_tombstones: usize,
}

impl CleanupReport {
    fn names(&self, disposition: Disposition) -> Vec<&str> {
        self.entries
            .iter()
            .filter(|e| e.disposition == disposition)
            .map(|e| e.version.as_str())
            .collect()
    }

    pub fn removable(&self) -> Vec<&str> {
        self.names(Disposition::Removable)
    }

    pub fn removed(&self) -> Vec<&str> {
        self.names(Disposition::Removed)
    }

    pub fn refused(&self) -> Vec<&str> {
        self.names(Disposition::Refused)
    }

    /// Nothing eligible, nothing deleted, nothing refused — the startup
    /// log line can be omitted.
    pub fn is_idle(&self) -> bool {
        self.removed_tombstones == 0
            && self.entries.iter().all(|e| {
                !matches!(
                    e.disposition,
                    Disposition::Removable | Disposition::Removed | Disposition::Refused
                )
            })
    }

    /// One summary line for the Engine log — what would be / was cleaned.
    pub fn log_summary(&self) {
        if self.is_idle() {
            return;
        }
        tracing::info!(
            dry_run = self.dry_run,
            ambiguous_pointer = self.ambiguous_pointer,
            current = %self.current,
            rollback = ?self.rollback,
            removable = ?self.removable(),
            removed = ?self.removed(),
            refused = ?self.refused(),
            removed_bytes = self.removed_bytes,
            removed_tombstones = self.removed_tombstones,
            "install cleanup pass over engine versions"
        );
    }
}
