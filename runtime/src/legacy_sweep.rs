//! Post-migration legacy sweep: retired-feature leftovers the user should
//! never see in «Хранилище». Runs once at Engine startup (after the singleton
//! gate and the temp-file sweep, i.e. after data-dir migration has settled),
//! not on the Manager's button.
//!
//! The sweep only ever touches an exact, known list of legacy names — it
//! never guesses by size or age. A symlink/junction is refused, and a
//! directory is removed only when no reparse point hides inside it (same
//! rule as `manager_api::quarantine`).

use std::path::{Path, PathBuf};

/// Entries in the roaming data-dir root left by the retired dictation
/// feature, ad-hoc benchmark runs and the pre-rotation manual-backups dir.
/// Files and directories alike — the retired features left both.
const LEGACY_ROOT_ENTRIES: &[&str] = &[
    "dictation",
    "dictation-config.json",
    "dictation-config.json.bak",
    "dictation-gpui-panic.log",
    "dictation-gpui-diagnostics.log",
    "dictation-stats.json",
    "benchmarks",
    "manual-backups",
    "plugins-autostart.json",
    "plugins-releases.json",
    "extensions",
    "extensions-data",
    "extensions-backups",
    "extensions-tmp",
];

/// Nested leftovers under the roaming data dir: the retired dictation
/// feature's whisper engine lives in `tools/dictation` (~140 MB) and nothing
/// references it anymore.
const LEGACY_NESTED: &[&str] = &[
    "tools/dictation",
    // Downloaded package archives (.kspkg): nothing reads them at runtime —
    // the releases on GitHub are the source of truth, unpacked/ is live.
    "packages/blobs",
];

/// Directory in the local data dir where the pre-0.11 updater kept binary
/// rollbacks (`manager-*.exe`, `dictation-*.exe`). Nothing writes there now.
const LEGACY_LOCAL_DIRS: &[&str] = &["manual-binary-backups"];

/// Old updater rollbacks inside the local `backups/`: executable files only,
/// the dir itself stays.

#[derive(Debug, Default)]
pub struct LegacySweepReport {
    pub removed: usize,
    pub freed_bytes: u64,
    /// Paths refused because they are (or contain) a reparse point.
    pub refused: Vec<String>,
}

impl LegacySweepReport {
    pub fn is_idle(&self) -> bool {
        self.removed == 0 && self.refused.is_empty()
    }
}

fn is_reparse_point(metadata: &std::fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        metadata.file_type().is_symlink() || metadata.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        metadata.file_type().is_symlink()
    }
}

fn contains_reparse_point(dir: &Path) -> bool {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return false;
    };
    for entry in entries.flatten() {
        let Ok(metadata) = entry.metadata() else {
            continue;
        };
        if is_reparse_point(&metadata) {
            return true;
        }
        if metadata.is_dir() && contains_reparse_point(&entry.path()) {
            return true;
        }
    }
    false
}

fn remove_file(report: &mut LegacySweepReport, path: &Path) {
    let Ok(metadata) = std::fs::symlink_metadata(path) else {
        return;
    };
    if is_reparse_point(&metadata) {
        report.refused.push(path.display().to_string());
        return;
    }
    if metadata.is_file() {
        match std::fs::remove_file(path) {
            Ok(()) => {
                report.removed += 1;
                report.freed_bytes += metadata.len();
            }
            Err(_) => report.refused.push(path.display().to_string()),
        }
    }
}

/// A legacy root entry that may be a file or a whole directory.
fn remove_entry(report: &mut LegacySweepReport, path: &Path) {
    let Ok(metadata) = std::fs::symlink_metadata(path) else {
        return;
    };
    if is_reparse_point(&metadata) {
        report.refused.push(path.display().to_string());
        return;
    }
    if metadata.is_dir() {
        remove_dir(report, path);
    } else if metadata.is_file() {
        remove_file(report, path);
    }
}

fn remove_dir(report: &mut LegacySweepReport, path: &Path) {
    let Ok(metadata) = std::fs::symlink_metadata(path) else {
        return;
    };
    if is_reparse_point(&metadata) || !metadata.is_dir() {
        if is_reparse_point(&metadata) {
            report.refused.push(path.display().to_string());
        }
        return;
    }
    if contains_reparse_point(path) {
        report.refused.push(path.display().to_string());
        return;
    }
    let freed = dir_size(path).unwrap_or(0);
    match std::fs::remove_dir_all(path) {
        Ok(()) => {
            report.removed += 1;
            report.freed_bytes += freed;
        }
        Err(_) => report.refused.push(path.display().to_string()),
    }
}

fn dir_size(dir: &Path) -> Option<u64> {
    let mut total = 0;
    for entry in std::fs::read_dir(dir).ok()?.flatten() {
        let metadata = entry.metadata().ok()?;
        if metadata.is_dir() {
            total += dir_size(&entry.path()).unwrap_or(0);
        } else {
            total += metadata.len();
        }
    }
    Some(total)
}

/// One startup sweep over both data dirs. `data_dir` is the roaming one,
/// `local_dir` the machine-local one (Engine versions, Apps).
pub fn sweep_legacy(data_dir: &Path, local_dir: Option<&Path>) -> LegacySweepReport {
    let mut report = LegacySweepReport::default();
    for name in LEGACY_ROOT_ENTRIES {
        remove_entry(&mut report, &data_dir.join(name));
    }
    for rel in LEGACY_NESTED {
        remove_entry(&mut report, &data_dir.join(rel));
    }
    if let Some(local) = local_dir {
        for name in LEGACY_LOCAL_DIRS {
            remove_dir(&mut report, &local.join(name));
        }
        let local_backups = local.join("backups");
        if let Ok(entries) = std::fs::read_dir(&local_backups) {
            for entry in entries.flatten() {
                let path: PathBuf = entry.path();
                let is_exe = path
                    .extension()
                    .is_some_and(|ext| ext.to_string_lossy().eq_ignore_ascii_case("exe"));
                // Old updater rollbacks inside the local `backups/`: .exe files only.
                if is_exe {
                    remove_file(&mut report, &path);
                }
            }
        }
    }
    report
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plant(dir: &Path, name: &str, bytes: usize) -> PathBuf {
        let path = dir.join(name);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(&path, vec![b'x'; bytes]).unwrap();
        path
    }

    #[test]
    fn legacy_root_files_are_removed_and_counted() {
        let root = std::env::temp_dir().join(format!("legacy-sweep-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let data = root.join("roaming");
        std::fs::create_dir_all(&data).unwrap();
        plant(&data, "dictation-config.json", 100);
        plant(&data, "benchmarks/run-1.json", 50); // legacy dir, not just a file
        plant(&data, "manual-backups/old.bin", 25);
        plant(&data, "ark.db", 999); // live database: not on the list, stays

        let report = sweep_legacy(&data, None);
        assert_eq!(report.removed, 3);
        assert_eq!(report.freed_bytes, 175);
        assert!(!data.join("benchmarks").exists());
        assert!(!data.join("manual-backups").exists());
        assert!(!data.join("dictation").exists());
        assert!(data.join("ark.db").exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn local_rollback_dirs_and_exe_backups_go_but_exe_dir_stays() {
        let root = std::env::temp_dir().join(format!("legacy-sweep-local-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let local = root.join("local");
        plant(&local, "manual-binary-backups/dictation-1.exe", 1000);
        plant(&local, "backups/manager-1.exe", 2000);
        plant(&local, "backups/keep.txt", 10);

        let report = sweep_legacy(&root.join("roaming-missing"), Some(&local));
        assert_eq!(report.removed, 2);
        assert_eq!(report.freed_bytes, 3000);
        assert!(!local.join("manual-binary-backups").exists());
        assert!(!local.join("backups/manager-1.exe").exists());
        assert!(local.join("backups/keep.txt").exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn nested_legacy_dirs_go_but_siblings_stay() {
        let root = std::env::temp_dir().join(format!("legacy-sweep-nested-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let data = root.join("roaming");
        plant(&data, "tools/dictation/whisper.bin", 500);
        plant(&data, "tools/other-tool/tool.bin", 100);

        let report = sweep_legacy(&data, None);
        assert_eq!(report.removed, 1);
        assert_eq!(report.freed_bytes, 500);
        assert!(!data.join("tools/dictation").exists());
        assert!(data.join("tools/other-tool/tool.bin").exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(windows)]
    #[test]
    fn reparse_point_targets_are_refused_not_deleted() {
        use std::os::windows::fs::symlink_file;
        let root = std::env::temp_dir().join(format!("legacy-sweep-link-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let data = root.join("roaming");
        std::fs::create_dir_all(&data).unwrap();
        let outside = root.join("outside.txt");
        std::fs::write(&outside, b"precious").unwrap();
        // Symlink creation needs Developer Mode/admin on Windows; without the
        // privilege there is nothing to test here.
        if symlink_file(&outside, data.join("dictation")).is_err() {
            let _ = std::fs::remove_dir_all(&root);
            return;
        }

        let report = sweep_legacy(&data, None);
        assert_eq!(report.removed, 0);
        assert_eq!(report.refused.len(), 1);
        assert!(outside.exists());
        let _ = std::fs::remove_dir_all(&root);
    }
}
