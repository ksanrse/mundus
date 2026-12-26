use super::*;
use std::fs;
use std::path::PathBuf;
use std::time::{Duration, SystemTime};

mod preservation;

const DAY: Duration = Duration::from_secs(24 * 60 * 60);

fn opted_in() -> CleanupOptions {
    CleanupOptions {
        grace: DEFAULT_GRACE,
        delete: true,
    }
}

struct Fixture {
    _temp: tempfile::TempDir,
    root: PathBuf,
    data: PathBuf,
    versions: PathBuf,
}

fn fixture() -> Fixture {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("engine");
    let versions = root.join("versions");
    let data = temp.path().join("data");
    fs::create_dir_all(&versions).unwrap();
    fs::create_dir_all(&data).unwrap();
    Fixture {
        _temp: temp,
        root,
        data,
        versions,
    }
}
impl Fixture {
    fn make_version(&self, name: &str) -> PathBuf {
        let dir = self.versions.join(name);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("mundus-engine.exe"), b"exe").unwrap();
        dir
    }

    fn write_current(&self, version: &str) {
        let json = format!(r#"{{"schema_version":1,"version":"{version}"}}"#);
        fs::write(self.root.join("current.json"), json).unwrap();
    }

    fn write_lock(&self, file: &str, engine_version: &str) {
        let json = format!(r#"{{"pid":1,"engine_version":"{engine_version}"}}"#);
        fs::write(self.data.join(file), json).unwrap();
    }

    fn names(&self) -> Vec<String> {
        let mut v: Vec<String> = fs::read_dir(&self.versions)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        v.sort();
        v
    }

    fn disposition(&self, report: &CleanupReport, name: &str) -> Disposition {
        report
            .entries
            .iter()
            .find(|e| e.version == name)
            .unwrap()
            .disposition
    }

    // Dirs were just created, so their mtime is ~now: age them by moving
    // the injected clock instead.
    fn run_scan(
        &self,
        current: &str,
        options: CleanupOptions,
        images: Option<&[PathBuf]>,
        age: Duration,
    ) -> CleanupReport {
        let current = Version::parse(current).unwrap();
        let pointer = locks::read_pointer(&self.root);
        let input = Scan {
            engine_root: &self.root,
            data_dir: Some(&self.data),
            current: &current,
            pointer: pointer.as_ref(),
            options,
            running_images: images,
            now: SystemTime::now() + age,
        };
        scan(&input).unwrap()
    }
}
#[test]
fn dry_run_deletes_nothing_and_reports_removable() {
    let f = fixture();
    for v in ["0.1.0", "0.2.0", "0.3.0"] {
        f.make_version(v);
    }
    f.write_current("0.3.0");

    let report = f.run_scan("0.3.0", CleanupOptions::dry_run(), Some(&[]), 30 * DAY);

    assert!(report.dry_run);
    assert_eq!(f.disposition(&report, "0.3.0"), Disposition::Current);
    assert_eq!(f.disposition(&report, "0.2.0"), Disposition::Rollback);
    assert_eq!(f.disposition(&report, "0.1.0"), Disposition::Removable);
    assert_eq!(report.removable(), vec!["0.1.0"]);
    assert_eq!(f.names(), vec!["0.1.0", "0.2.0", "0.3.0"]);
}

#[test]
fn opted_in_deletes_only_the_eligible_old_version() {
    let f = fixture();
    for v in ["0.1.0", "0.2.0", "0.3.0"] {
        f.make_version(v);
    }
    f.write_current("0.3.0");

    let report = f.run_scan("0.3.0", opted_in(), Some(&[]), 30 * DAY);

    assert!(!report.dry_run);
    assert_eq!(f.disposition(&report, "0.1.0"), Disposition::Removed);
    assert!(report.removed_bytes > 0);
    assert_eq!(f.names(), vec!["0.2.0", "0.3.0"]);
}

#[test]
fn newer_unknown_and_non_directories_survive() {
    let f = fixture();
    for v in ["0.1.0", "0.2.0", "0.3.0", "0.4.0"] {
        f.make_version(v);
    }
    f.make_version("not-a-version");
    f.make_version("1.2");
    fs::write(f.versions.join("loose-file.txt"), b"x").unwrap();
    f.write_current("0.3.0");

    let report = f.run_scan("0.3.0", opted_in(), Some(&[]), 30 * DAY);

    assert_eq!(f.disposition(&report, "0.4.0"), Disposition::Newer);
    assert_eq!(
        f.disposition(&report, "not-a-version"),
        Disposition::Unknown
    );
    assert_eq!(f.disposition(&report, "1.2"), Disposition::Unknown);
    assert_eq!(f.disposition(&report, "0.1.0"), Disposition::Removed);
    assert_eq!(
        f.names(),
        vec![
            "0.2.0",
            "0.3.0",
            "0.4.0",
            "1.2",
            "loose-file.txt",
            "not-a-version"
        ]
    );
}

#[test]
fn young_versions_are_preserved_and_grace_is_configurable() {
    let f = fixture();
    for v in ["0.1.0", "0.2.0", "0.3.0"] {
        f.make_version(v);
    }
    f.write_current("0.3.0");

    // Inside the default 7-day grace: preserved even when opted in.
    let report = f.run_scan("0.3.0", opted_in(), Some(&[]), DAY);
    assert_eq!(f.disposition(&report, "0.1.0"), Disposition::Young);
    assert!(f.versions.join("0.1.0").is_dir());

    // A one-hour grace makes the same dir eligible two hours on.
    let options = CleanupOptions {
        grace: Duration::from_secs(60 * 60),
        delete: true,
    };
    let report = f.run_scan(
        "0.3.0",
        options,
        Some(&[]),
        2 * Duration::from_secs(60 * 60),
    );
    assert_eq!(f.disposition(&report, "0.1.0"), Disposition::Removed);
    assert!(!f.versions.join("0.1.0").exists());
}

#[test]
fn lock_file_reference_preserves_the_version() {
    let f = fixture();
    for v in ["0.1.0", "0.2.0", "0.3.0"] {
        f.make_version(v);
    }
    f.write_current("0.3.0");
    // Prefix form (<v>+meta) must match too, not only exact equality.
    f.write_lock("engine.lock.json", "0.1.0+build.7");

    let report = f.run_scan("0.3.0", opted_in(), Some(&[]), 30 * DAY);

    assert_eq!(f.disposition(&report, "0.1.0"), Disposition::Locked);
    assert!(f.versions.join("0.1.0").is_dir());
}

#[test]
fn running_process_image_preserves_the_version() {
    let f = fixture();
    for v in ["0.1.0", "0.2.0", "0.3.0"] {
        f.make_version(v);
    }
    f.write_current("0.3.0");
    let image = f.versions.join("0.1.0").join("mundus-engine.exe");

    let report = f.run_scan("0.3.0", opted_in(), Some(&[image]), 30 * DAY);

    assert_eq!(f.disposition(&report, "0.1.0"), Disposition::Running);
    assert!(f.versions.join("0.1.0").is_dir());
}
#[test]
fn disagreeing_pointer_deletes_nothing_even_when_opted_in() {
    let f = fixture();
    for v in ["0.1.0", "0.2.0", "0.3.0"] {
        f.make_version(v);
    }
    // The pointer names another version than the running exe (mid-update).
    f.write_current("0.9.9");

    let report = f.run_scan("0.3.0", opted_in(), Some(&[]), 30 * DAY);

    assert!(report.ambiguous_pointer);
    assert!(report.dry_run);
    assert_eq!(f.disposition(&report, "0.1.0"), Disposition::Removable);
    assert_eq!(f.names(), vec!["0.1.0", "0.2.0", "0.3.0"]);
}

#[test]
fn invalid_pointer_falls_back_to_the_exe_version() {
    let f = fixture();
    for v in ["0.1.0", "0.2.0", "0.3.0"] {
        f.make_version(v);
    }
    fs::write(f.root.join("current.json"), b"not json").unwrap();

    let report = f.run_scan("0.3.0", opted_in(), Some(&[]), 30 * DAY);

    assert!(!report.ambiguous_pointer);
    assert_eq!(f.disposition(&report, "0.1.0"), Disposition::Removed);
}

#[test]
fn stale_tombstones_are_removed_only_when_opted_in() {
    let f = fixture();
    for v in ["0.1.0", "0.2.0", "0.3.0"] {
        f.make_version(v);
    }
    f.write_current("0.3.0");
    let tombstone = f
        .versions
        .join(format!("{}0.1.0-0", remove::TOMBSTONE_PREFIX));
    fs::create_dir_all(&tombstone).unwrap();

    let report = f.run_scan("0.3.0", CleanupOptions::dry_run(), Some(&[]), 30 * DAY);
    assert_eq!(report.removed_tombstones, 0);
    assert!(tombstone.is_dir());

    let report = f.run_scan("0.3.0", opted_in(), Some(&[]), 30 * DAY);
    assert_eq!(report.removed_tombstones, 1);
    assert!(!tombstone.exists());
    assert_eq!(f.disposition(&report, "0.1.0"), Disposition::Removed);
}

#[test]
fn missing_versions_dir_is_an_error() {
    let f = fixture();
    fs::remove_dir_all(&f.versions).unwrap();
    let current = Version::parse("0.3.0").unwrap();
    let input = Scan {
        engine_root: &f.root,
        data_dir: Some(&f.data),
        current: &current,
        pointer: None,
        options: opted_in(),
        running_images: Some(&[]),
        now: SystemTime::now(),
    };
    assert!(scan(&input).is_err());
}

#[test]
fn dev_build_startup_pass_scans_nothing() {
    let f = fixture();
    // The test binary lives in target/, not in <root>/versions/<v>/.
    assert!(startup_pass(&f.data).is_none());
}
