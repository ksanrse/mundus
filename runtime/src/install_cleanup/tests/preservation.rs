//! Preservation-guarantee tests: profile, databases, backups, running
//! processes, the opt-out path, and the fail-closed path without an
//! enumeration backend.

#[cfg(windows)]
use super::super::processes;
use super::super::{scan, startup_pass, CleanupOptions, Disposition, Scan};
use super::{deletion_on, fixture, DAY};
use semver::Version;
use std::fs;
use std::time::SystemTime;

#[test]
fn profile_databases_backups_and_outside_versions_are_never_touched() {
    let f = fixture();
    for v in ["0.1.0", "0.2.0", "0.3.0"] {
        f.make_version(v);
    }
    f.write_current("0.3.0");
    // Profile data: the database, backups, arbitrary profile files.
    fs::write(f.data.join("ark.db"), b"db").unwrap();
    fs::create_dir_all(f.data.join("backups")).unwrap();
    fs::write(f.data.join("backups").join("ark.db.gz"), b"bak").unwrap();
    fs::write(f.data.join("profile.json"), b"{}").unwrap();
    // Engine root outside versions/: the pointer and a sibling dir.
    fs::create_dir_all(f.root.join("other-stuff")).unwrap();
    fs::write(f.root.join("other-stuff").join("keep.bin"), b"k").unwrap();

    let report = f.run_scan("0.3.0", deletion_on(), Some(&[]), 30 * DAY);

    assert_eq!(f.disposition(&report, "0.1.0"), Disposition::Removed);
    assert!(f.data.join("ark.db").is_file());
    assert!(f.data.join("backups").join("ark.db.gz").is_file());
    assert!(f.data.join("profile.json").is_file());
    assert!(f.root.join("current.json").is_file());
    assert!(f.root.join("other-stuff").join("keep.bin").is_file());
}

#[cfg(windows)]
#[test]
fn a_real_running_process_preserves_its_version_dir() {
    use std::path::Path;
    use std::process::Stdio;

    let f = fixture();
    for v in ["0.1.0", "0.2.0", "0.3.0"] {
        f.make_version(v);
    }
    f.write_current("0.3.0");

    // A lingering process whose image sits inside the old version dir: a
    // copy of the system ping.exe, kept alive by `-n 60`. Killed on drop
    // even when an assertion panics — no child process may leak.
    struct KillOnDrop(std::process::Child);
    impl Drop for KillOnDrop {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    let system_root = std::env::var("SystemRoot").unwrap();
    let probe = f.versions.join("0.1.0").join("ping.exe");
    fs::copy(
        Path::new(&system_root).join("System32").join("ping.exe"),
        &probe,
    )
    .unwrap();
    let child = std::process::Command::new(&probe)
        .args(["-n", "60", "127.0.0.1"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let _guard = KillOnDrop(child);

    let images = processes::running_image_paths().unwrap();
    let report = f.run_scan("0.3.0", deletion_on(), Some(&images), 30 * DAY);

    assert_eq!(f.disposition(&report, "0.1.0"), Disposition::Running);
    assert!(f.versions.join("0.1.0").is_dir());
}

#[cfg(not(windows))]
#[test]
fn no_enumeration_backend_fails_closed() {
    let f = fixture();
    for v in ["0.1.0", "0.2.0", "0.3.0"] {
        f.make_version(v);
    }
    f.write_current("0.3.0");

    let report = f.run_scan("0.3.0", deletion_on(), None, 30 * DAY);

    assert_eq!(f.disposition(&report, "0.1.0"), Disposition::Unverified);
    assert_eq!(f.names(), vec!["0.1.0", "0.2.0", "0.3.0"]);
}

#[test]
fn opt_out_preserves_everything_and_reports_removable() {
    let f = fixture();
    for v in ["0.1.0", "0.2.0", "0.3.0"] {
        f.make_version(v);
    }
    f.write_current("0.3.0");

    // The opt-out equivalent (MUNDUS_CLEANUP_OLD_VERSIONS=0): classify and
    // report, delete nothing.
    let report = f.run_scan("0.3.0", CleanupOptions::dry_run(), Some(&[]), 30 * DAY);

    assert!(report.dry_run);
    assert_eq!(f.disposition(&report, "0.1.0"), Disposition::Removable);
    assert_eq!(report.removable(), vec!["0.1.0"]);
    assert_eq!(f.names(), vec!["0.1.0", "0.2.0", "0.3.0"]);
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
        options: deletion_on(),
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
