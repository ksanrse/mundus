//! The only way this repository opens a database file.

use std::path::Path;

use rusqlite::{ffi, Connection, OpenFlags};

pub fn open(path: impl AsRef<Path>) -> rusqlite::Result<Connection> {
    open_with_flags(path, OpenFlags::default())
}

pub fn open_with_flags(path: impl AsRef<Path>, flags: OpenFlags) -> rusqlite::Result<Connection> {
    let path = path.as_ref();
    crate::check(path).map_err(|refused| {
        rusqlite::Error::SqliteFailure(
            ffi::Error::new(ffi::SQLITE_CANTOPEN),
            Some(refused.to_string()),
        )
    })?;
    Connection::open_with_flags(path, flags)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    /// The live path is only compared, never created: the refusal comes before
    /// SQLite sees it.
    #[test]
    fn a_live_database_is_never_opened() {
        let home: std::path::PathBuf = std::env::var_os("HOME").unwrap().into();
        let base = if cfg!(target_os = "macos") {
            "Library/Application Support"
        } else {
            ".config"
        };
        // A symlink in a temp dir stands in for any alias of the live folder.
        let temp = tempfile::tempdir().unwrap();
        let alias = temp.path().join("alias");
        std::os::unix::fs::symlink(home.join(base).join("Mundus"), &alias).unwrap();
        let Some(roots) = crate::system::live_roots() else {
            return;
        };
        if !roots.touches(&alias) {
            return; // HOME was replaced: nothing live behind the alias.
        }
        let error = open_with_flags(
            alias.join("data-guard-probe.db"),
            OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .unwrap_err()
        .to_string();
        assert!(error.contains("Неофициальная сборка"), "{error}");
    }

    #[test]
    fn a_temp_database_opens() {
        let temp = tempfile::tempdir().unwrap();
        assert!(open(temp.path().join("ark.db")).is_ok());
    }
}
