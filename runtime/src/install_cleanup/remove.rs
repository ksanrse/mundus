//! Tombstone-rename removal of an eligible version dir.
//!
//! A victim is never deleted outright: it is first renamed to a
//! `.tombstone-<v>-<n>` sibling. On Windows the rename fails while any
//! file inside is mapped or open (a still-shutting-down Engine, a
//! lingering helper) — that failure is the in-use guard of last resort,
//! after the explicit process enumeration. Only a successfully renamed
//! dir is then `remove_dir_all`'d; a crash between the two leaves a stale
//! tombstone the next opted-in pass removes.

use std::path::{Path, PathBuf};

use super::report::CleanupReport;
use super::Disposition;

/// Sibling name a victim dir is renamed to before removal — the same
/// crash-leftover convention as `engine_versions::prune`.
pub(crate) const TOMBSTONE_PREFIX: &str = ".tombstone-";

/// Rename-guard + removal of one victim. Returns the outcome disposition.
pub(crate) fn remove_version_dir(
    versions_dir: &Path,
    name: &str,
    path: &Path,
    report: &mut CleanupReport,
) -> Disposition {
    let bytes = dir_size(path);
    let tombstone = free_tombstone(versions_dir, name);
    if std::fs::rename(path, &tombstone).is_err() {
        return Disposition::Refused;
    }
    match std::fs::remove_dir_all(&tombstone) {
        Ok(()) => {
            report.removed_bytes += bytes;
            Disposition::Removed
        }
        // The tombstone stays; the next opted-in pass removes it.
        Err(_) => Disposition::Refused,
    }
}

/// First free `.tombstone-<name>-<n>` sibling name.
fn free_tombstone(versions_dir: &Path, name: &str) -> PathBuf {
    let mut n = 0u32;
    loop {
        let candidate = versions_dir.join(format!("{TOMBSTONE_PREFIX}{name}-{n}"));
        if !candidate.exists() {
            return candidate;
        }
        n += 1;
    }
}

/// Best-effort size of a dir for the freed-bytes report. Read errors and
/// symlinks are skipped — this is only statistics.
fn dir_size(path: &Path) -> u64 {
    let mut total = 0;
    let Ok(entries) = std::fs::read_dir(path) else {
        return 0;
    };
    for entry in entries.flatten() {
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_dir() {
            total += dir_size(&entry.path());
        } else if file_type.is_file() {
            total += entry.metadata().map(|m| m.len()).unwrap_or(0);
        }
    }
    total
}
