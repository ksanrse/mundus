//! Data-dir safety gates that run before the Mundus Core database is opened.

use std::path::Path;

use engine_base::lock_file::ensure_owner_only_directory;

use crate::lock::DESKTOP_LOCK_FILE_NAME;

/// Create the data dir with owner-only permissions (0700 on Unix; the
/// engine-base Windows ACL path applies there). Fails closed when the OS
/// cannot apply the permissions.
pub(crate) fn prepare_data_dir(data_dir: &Path) -> Result<(), String> {
    ensure_owner_only_directory(data_dir)
        .map_err(|error| format!("failed to secure data dir {}: {error}", data_dir.display()))
}

/// Refuse to open a data dir that holds a Desktop Engine discovery lock.
///
/// Exactly one SQLite writer may own a data dir, and a Desktop profile is
/// never a server data dir — even when the Desktop is currently stopped,
/// opening it would mix server state into the user's Desktop profile. The
/// installer applies the same rule (`desktop/install-linux.sh`); the server
/// enforces it itself so a hand-rolled `--data-dir` cannot bypass it.
pub(crate) fn refuse_desktop_data_dir(data_dir: &Path) -> Result<(), String> {
    let desktop_lock = data_dir.join(DESKTOP_LOCK_FILE_NAME);
    if desktop_lock.exists() {
        return Err(format!(
            "refusing to open {}: it holds a Desktop Engine lock ({DESKTOP_LOCK_FILE_NAME}). \
             A data dir has exactly one SQLite writer; use the server default dir \
             (~/.local/share/mundus-server) or another dir without a Desktop profile",
            data_dir.display()
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{prepare_data_dir, refuse_desktop_data_dir};
    use crate::lock::DESKTOP_LOCK_FILE_NAME;

    #[test]
    fn plain_dir_is_accepted() {
        let dir = tempfile::tempdir().expect("temp dir");
        refuse_desktop_data_dir(dir.path()).expect("plain dir accepted");
    }

    #[test]
    fn desktop_lock_refuses_the_dir() {
        let dir = tempfile::tempdir().expect("temp dir");
        std::fs::write(dir.path().join(DESKTOP_LOCK_FILE_NAME), b"{}").expect("seed lock");
        let error = refuse_desktop_data_dir(dir.path()).expect_err("desktop dir refused");
        assert!(error.contains("engine.lock.json"), "unexpected: {error}");
        assert!(error.contains("one SQLite writer"), "unexpected: {error}");
    }

    #[test]
    fn prepare_creates_the_dir() {
        let dir = tempfile::tempdir().expect("temp dir");
        let nested = dir.path().join("a").join("b");
        prepare_data_dir(&nested).expect("dir prepared");
        assert!(nested.is_dir());
    }

    #[cfg(unix)]
    #[test]
    fn prepare_applies_owner_only_permissions() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().expect("temp dir");
        let nested = dir.path().join("private");
        prepare_data_dir(&nested).expect("dir prepared");
        let mode = std::fs::metadata(&nested)
            .expect("metadata")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o700, "data dir must be mode 0700, got {mode:o}");
    }
}
