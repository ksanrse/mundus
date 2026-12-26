//! Safe auto-cleanup of confirmed-outdated Engine version directories.
//!
//! The installer extracts every Engine into `<engine_root>/versions/<v>/`
//! (`%LOCALAPPDATA%\Mundus\Engine` on Windows). This module scans that dir
//! and classifies every entry:
//!
//!   * CURRENT — the running Engine's own version dir, derived from the
//!     exe path, never guessed;
//!   * POINTER — the version `current.json` names when it differs from the
//!     running exe (mid-update handoff): protected, and while pointer and
//!     exe disagree NOTHING is deleted (ambiguous state, fail closed);
//!   * ROLLBACK — exactly one previous version (highest semver strictly
//!     below current) kept for a manual rollback;
//!   * NEWER — versions above current are left alone: a rolled-back
//!     install must not lose the newer payload;
//!   * UNKNOWN — names that are not strict install versions are never
//!     touched, and neither are non-directories;
//!   * everything else is OLD and is deleted only when ALL hold: outside
//!     the grace period (default 7 days, `MUNDUS_CLEANUP_GRACE_DAYS`), no
//!     live process image inside it (read-only enumeration — nothing is
//!     ever killed), not referenced by any `*.lock.json` `engine_version`,
//!     and the tombstone rename succeeds (the in-use guard of last
//!     resort: on Windows a rename fails while any file inside is mapped).
//!
//! DELETION IS DEFAULT-ON behind the safety checks above: the startup pass
//! deletes eligible OLD dirs and logs one summary line of what was cleaned.
//! `MUNDUS_CLEANUP_OLD_VERSIONS=0` opts out (dry-run only: classify and
//! report, delete nothing), so the behavior stays reversible by config.
//! The profile/data dir, `ark.db` and every other
//! database, backups, the current install, the rollback version and
//! anything outside `versions/` are never touched; a dev build launched
//! from `target/` matches no install layout and never scans anything.
//!
//! Without a process-enumeration backend (non-Windows) the running-process
//! check is unavailable and every candidate is preserved (fail closed).

use std::path::PathBuf;
use std::time::{Duration, SystemTime};

use semver::Version;

use engine_indexes::install_layout::{engine_root_of_exe, install_root_version};

mod locks;
mod processes;
mod remove;
mod report;

pub use report::{CleanupReport, Disposition, EntryReport};

/// Default grace: a version dir must sit untouched this long before it is
/// eligible. Overridden by `MUNDUS_CLEANUP_GRACE_DAYS` (whole days).
pub const DEFAULT_GRACE: Duration = Duration::from_secs(7 * 24 * 60 * 60);

/// Opt-out switch: `=0` disables deletion (dry-run only). Deletion is
/// default-ON behind the safety checks; any other value (or unset) keeps
/// it enabled.
pub const OPT_OUT_ENV: &str = "MUNDUS_CLEANUP_OLD_VERSIONS";
/// Grace override, in whole days.
pub const GRACE_ENV: &str = "MUNDUS_CLEANUP_GRACE_DAYS";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CleanupOptions {
    pub grace: Duration,
    /// True = delete eligible OLD dirs (the default); false = dry-run.
    pub delete: bool,
}

impl Default for CleanupOptions {
    /// Deletion is default-ON behind the safety checks.
    fn default() -> Self {
        Self {
            grace: DEFAULT_GRACE,
            delete: true,
        }
    }
}

/// Deletion is enabled unless the env var explicitly opts out with `0`.
fn delete_enabled(env_value: Option<&str>) -> bool {
    env_value != Some("0")
}

impl CleanupOptions {
    /// Explicit dry-run (the opt-out equivalent): classify and report only.
    pub fn dry_run() -> Self {
        Self {
            grace: DEFAULT_GRACE,
            delete: false,
        }
    }

    /// Read the opt-out and the grace override from the environment.
    pub fn from_env() -> Self {
        let delete = delete_enabled(std::env::var(OPT_OUT_ENV).ok().as_deref());
        let grace = std::env::var(GRACE_ENV)
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
            .map(|days| Duration::from_secs(days.saturating_mul(24 * 60 * 60)))
            .unwrap_or(DEFAULT_GRACE);
        Self { grace, delete }
    }
}

/// Everything [`scan`] needs, injected so tests can drive it with temp
/// dirs, a fake clock and a fake process list.
pub struct Scan<'a> {
    pub engine_root: &'a std::path::Path,
    /// Engine data dir; `*.lock.json` files here can reference versions.
    pub data_dir: Option<&'a std::path::Path>,
    /// The running Engine's own version (from its exe path).
    pub current: &'a Version,
    /// The version `current.json` names, when it exists and is valid.
    pub pointer: Option<&'a Version>,
    pub options: CleanupOptions,
    /// Live process image paths; `None` = enumeration unavailable.
    pub running_images: Option<&'a [PathBuf]>,
    pub now: SystemTime,
}

/// Classify every entry of `<engine_root>/versions` and delete the eligible
/// ones when (and only when) the opt-in is set and the pointer agrees with
/// the running exe.
pub fn scan(input: &Scan) -> Result<CleanupReport, String> {
    let versions_dir = input.engine_root.join("versions");
    let ambiguous = input.pointer.is_some_and(|p| p != input.current);
    let may_delete = input.options.delete && !ambiguous;
    let referenced = input
        .data_dir
        .map(locks::referenced_versions)
        .unwrap_or_default();
    let cutoff = input.now.checked_sub(input.options.grace);

    let mut report = CleanupReport {
        dry_run: !may_delete,
        ambiguous_pointer: ambiguous,
        current: input.current.to_string(),
        ..CleanupReport::default()
    };

    let mut versions: Vec<(Version, String, PathBuf, Option<SystemTime>)> = Vec::new();
    let mut tombstones: Vec<PathBuf> = Vec::new();
    let entries =
        std::fs::read_dir(&versions_dir).map_err(|e| format!("read_dir {versions_dir:?}: {e}"))?;
    for entry in entries.flatten() {
        // Never touch non-directories and never descend a level deeper.
        if !entry.file_type().is_ok_and(|ft| ft.is_dir()) {
            continue;
        }
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if name.starts_with(remove::TOMBSTONE_PREFIX) {
            tombstones.push(entry.path());
            continue;
        }
        let Some(version) = install_root_version(&name) else {
            report.entries.push(EntryReport {
                version: name,
                disposition: Disposition::Unknown,
            });
            continue;
        };
        let mtime = entry.metadata().and_then(|m| m.modified()).ok();
        versions.push((version, name, entry.path(), mtime));
    }

    // Stale tombstones of a crashed opted-in pass (this module's own and
    // `engine_versions::prune`'s — same prefix). Dry-run leaves them alone.
    if may_delete {
        for tombstone in tombstones {
            if std::fs::remove_dir_all(&tombstone).is_ok() {
                report.removed_tombstones += 1;
            }
        }
    }

    // The one previous version kept for rollback: highest semver strictly
    // below current that is not otherwise protected.
    let rollback = versions
        .iter()
        .map(|(v, ..)| v)
        .filter(|v| *v < input.current)
        .filter(|v| input.pointer != Some(*v))
        .max()
        .cloned();
    report.rollback = rollback.as_ref().map(ToString::to_string);

    // Classification of one scanned version dir. Protected classes win
    // first; an OLD dir is eligible only when every guard passes.
    let classify = |version: &Version,
                    name: &str,
                    path: &std::path::Path,
                    mtime: Option<SystemTime>|
     -> Disposition {
        if version == input.current {
            Disposition::Current
        } else if input.pointer == Some(version) {
            Disposition::Pointer
        } else if rollback.as_ref() == Some(version) {
            Disposition::Rollback
        } else if version > input.current {
            // A rolled-back install must not lose the newer payload.
            Disposition::Newer
        } else if let Some(images) = input.running_images {
            if images.iter().any(|image| processes::is_under(image, path)) {
                Disposition::Running
            } else if locks::is_referenced(name, &referenced) {
                Disposition::Locked
            } else if cutoff.is_none_or(|c| mtime.is_none_or(|m| m >= c)) {
                Disposition::Young
            } else {
                Disposition::Removable
            }
        } else {
            // No enumeration backend: the running-process check cannot
            // run, so nothing is eligible. Fail closed.
            Disposition::Unverified
        }
    };

    for (version, name, path, mtime) in versions {
        let mut disposition = classify(&version, &name, &path, mtime);
        if disposition == Disposition::Removable && may_delete {
            disposition = remove::remove_version_dir(&versions_dir, &name, &path, &mut report);
        }
        report.entries.push(EntryReport {
            version: name,
            disposition,
        });
    }

    Ok(report)
}

/// The startup pass: scan the install this exe belongs to. `None` for dev
/// builds (no install layout) — they never scan anything. Errors are
/// logged, never fatal; the next start retries.
pub fn startup_pass(data_dir: &std::path::Path) -> Option<CleanupReport> {
    let exe = std::env::current_exe().ok()?;
    let root = engine_root_of_exe(&exe)?;
    let current = install_root_version(exe.parent()?.file_name()?.to_str()?)?;
    let pointer = locks::read_pointer(&root);
    let images = processes::running_image_paths();
    let input = Scan {
        engine_root: &root,
        data_dir: Some(data_dir),
        current: &current,
        pointer: pointer.as_ref(),
        options: CleanupOptions::from_env(),
        running_images: images.as_deref(),
        now: SystemTime::now(),
    };
    match scan(&input) {
        Ok(report) => Some(report),
        Err(error) => {
            tracing::warn!(error = %error, "install cleanup scan failed");
            None
        }
    }
}

#[cfg(test)]
mod tests;
