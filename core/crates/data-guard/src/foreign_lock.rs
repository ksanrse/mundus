//! A folder the fence does not know can still be served by the official
//! program (`MUNDUS_DATA_DIR`, `--data-dir`). Its lock file gives it away, as
//! long as that program is running or left the lock behind.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};

const LOCK_NAMES: [&str; 2] = ["engine.lock.json", "mundus-server.lock.json"];

/// The first lock at or above `path` that does not say `"official_build": false`.
/// A lock that cannot be read or parsed does not say it.
pub(crate) fn find(path: &Path) -> Option<PathBuf> {
    if path.as_os_str().is_empty() || path == Path::new(":memory:") {
        return None;
    }
    // Follow symlinks: a link to a database must not hide the lock beside it.
    let resolved = crate::live::resolve(path)?;
    resolved
        .ancestors()
        .flat_map(|folder| LOCK_NAMES.map(|name| folder.join(name)))
        .find(|lock| match std::fs::read(lock) {
            Ok(bytes) => !says_unofficial(&bytes),
            Err(error) => !matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory),
        })
}

fn says_unofficial(bytes: &[u8]) -> bool {
    serde_json::from_slice::<serde_json::Value>(bytes)
        .is_ok_and(|lock| lock["official_build"] == false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lock_that_does_not_say_unofficial_closes_its_folder() {
        for name in LOCK_NAMES {
            let temp = tempfile::tempdir().unwrap();
            let folder = temp.path().join("custom");
            std::fs::create_dir(&folder).unwrap();
            let targets = [
                folder.clone(),
                folder.join("ark.db"),
                folder.join("files/ab/content"),
            ];
            for target in &targets {
                assert!(crate::check(target).is_ok(), "{target:?} without a lock");
            }
            for text in [r#"{"official_build":true}"#, "{}", "not json"] {
                std::fs::write(folder.join(name), text).unwrap();
                for target in &targets {
                    let refused = crate::check(target).unwrap_err();
                    assert!(refused.to_string().contains("official_build"), "{refused}");
                }
            }
            #[cfg(unix)]
            {
                let link = temp.path().join("linked.db");
                std::os::unix::fs::symlink(folder.join("ark.db"), &link).unwrap();
                assert!(crate::check(&link).is_err());
            }
            std::fs::write(folder.join(name), r#"{"official_build":false}"#).unwrap();
            for target in &targets {
                assert!(crate::check(target).is_ok(), "{target:?} with our own lock");
            }
            let entries = std::fs::read_dir(&folder).unwrap().count();
            assert_eq!(entries, 1, "the check creates nothing");
        }
    }
}
