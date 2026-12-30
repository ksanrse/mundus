use std::path::{Path, PathBuf};

use super::*;

/// A throwaway "home" with live roots that only partly exist, as on a machine
/// that never ran the legacy product.
struct Fixture {
    home: tempfile::TempDir,
    roots: LiveRoots,
}

fn fixture() -> Fixture {
    let home = tempfile::tempdir().unwrap();
    let support = home.path().join("Library/Application Support");
    std::fs::create_dir_all(support.join("Mundus/logs")).unwrap();
    std::fs::create_dir_all(support.join("Mundus Dev")).unwrap();
    std::fs::create_dir_all(home.path().join("work")).unwrap();
    let roots = LiveRoots::new(
        ["Mundus", "Kosmos"] // MIGRATION(KOS-267)
            .map(|name| support.join(name))
            .to_vec(),
    );
    Fixture { home, roots }
}

impl Fixture {
    fn touches(&self, relative: &str) -> bool {
        self.roots.touches(&self.home.path().join(relative))
    }
}

#[test]
fn live_paths_are_recognised() {
    let fixture = fixture();
    for path in [
        "Library/Application Support/Mundus",
        "Library/Application Support/Mundus/ark.db",
        "Library/Application Support/Mundus/logs/../engine.lock.json",
        "Library/Application Support/Mundus/not/yet/here",
        "Library/Application Support/Kosmos", // MIGRATION(KOS-267)
        "Library/Application Support/Kosmos/ark.db",
        "Library/Application Support/Mundus Dev/../Mundus/ark.db",
        "work/../Library/Application Support/Mundus",
        // Containing a live root is as bad as being one.
        "Library/Application Support",
        "Library",
    ] {
        assert!(fixture.touches(path), "{path} must be refused");
    }
}

#[test]
fn other_paths_are_allowed() {
    let fixture = fixture();
    for path in [
        "Library/Application Support/Mundus Dev",
        "Library/Application Support/Mundus Dev/ark.db",
        "Library/Application Support/MundusX",
        "work/Mundus",
        "work/not/yet/here/ark.db",
        "Library/Application Support/Mundus/../Mundus Dev",
    ] {
        assert!(!fixture.touches(path), "{path} must be allowed");
    }
}

#[cfg(any(windows, target_os = "macos"))]
#[test]
fn letter_case_does_not_open_the_door() {
    let fixture = fixture();
    for path in [
        "Library/Application Support/mundus/ark.db",
        "library/application support/MUNDUS",
        "Library/Application Support/kosmos/engine.lock.json",
    ] {
        assert!(fixture.touches(path), "{path} must be refused");
    }
}

#[cfg(unix)]
#[test]
fn symlinks_are_followed() {
    use std::os::unix::fs::symlink;

    let fixture = fixture();
    let home = fixture.home.path();
    let support = home.join("Library/Application Support");
    symlink(support.join("Mundus"), home.join("work/direct")).unwrap();
    symlink(
        "../Library/Application Support/Mundus",
        home.join("work/relative"),
    )
    .unwrap();
    // Dangling: the legacy root does not exist yet.
    let legacy_db = support.join("Kosmos/ark.db"); // MIGRATION(KOS-267)
    symlink(legacy_db, home.join("work/dangling")).unwrap();
    symlink(support.join("Mundus/logs"), home.join("work/inner")).unwrap();
    symlink(home.join("work/loop"), home.join("work/loop")).unwrap();
    for path in [
        "work/direct",
        "work/direct/ark.db",
        "work/relative/new/file",
        "work/dangling",
        "work/inner/../ark.db",
        "work/loop",
    ] {
        assert!(fixture.touches(path), "{path} must be refused");
    }
}

#[test]
fn sqlite_pseudo_paths() {
    let fixture = fixture();
    assert!(!fixture.roots.touches(Path::new(":memory:")));
    assert!(fixture.roots.touches(Path::new("file:ark.db?mode=rw")));
}

/// Tests are unofficial builds: the real roots come from the system, so moving
/// `HOME` does not move them. Nothing here opens or reads the real folders.
#[test]
fn this_build_refuses_the_real_roots() {
    const { assert!(!OFFICIAL_BUILD, "tests must never be built as official") };
    assert_eq!(BUILD_INFO, "mundus-build: unofficial");
    assert_eq!(PRODUCT_DIR_NAME, "Mundus Dev");
    let real = system::live_roots().expect("the system names a home");
    let temp = tempfile::tempdir().unwrap();
    assert!(!real.touches(temp.path()));
    assert!(DataPath::new(temp.path()).is_ok());

    #[cfg(unix)]
    {
        let home: PathBuf = std::env::var_os("HOME").unwrap().into();
        let base = if cfg!(target_os = "macos") {
            "Library/Application Support"
        } else {
            ".config"
        };
        let live = home.join(base).join("Mundus/ark.db");
        // Only meaningful while HOME is the real one; the isolated test runner
        // may replace it, and then the path is not live at all.
        if real.touches(&live) {
            let error = DataPath::new(live).unwrap_err().to_string();
            assert!(error.contains("Неофициальная сборка"), "{error}");
        }
    }
}

#[test]
fn an_unknown_home_refuses_every_path() {
    assert!(crate::outside_live(None, std::path::Path::new("/tmp/anything")).is_err());
}
