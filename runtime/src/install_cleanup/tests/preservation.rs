//! Preservation-guarantee tests: profile, databases, backups, running
//! processes, and the fail-closed path without an enumeration backend.

#[cfg(windows)]
use super::super::processes;
use super::super::Disposition;
use super::{fixture, opted_in, DAY};
use std::fs;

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

    let report = f.run_scan("0.3.0", opted_in(), Some(&[]), 30 * DAY);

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
    let report = f.run_scan("0.3.0", opted_in(), Some(&images), 30 * DAY);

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

    let report = f.run_scan("0.3.0", opted_in(), None, 30 * DAY);

    assert_eq!(f.disposition(&report, "0.1.0"), Disposition::Unverified);
    assert_eq!(f.names(), vec!["0.1.0", "0.2.0", "0.3.0"]);
}
