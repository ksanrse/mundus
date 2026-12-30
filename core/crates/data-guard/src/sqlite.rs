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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fenced_database_is_never_opened_or_created() {
        let temp = tempfile::tempdir().unwrap();
        let _live = crate::also_refuse(temp.path().join("Mundus"));
        std::fs::create_dir(temp.path().join("Mundus")).unwrap();
        for flags in [OpenFlags::default(), OpenFlags::SQLITE_OPEN_READ_ONLY] {
            let database = temp.path().join("Mundus/ark.db");
            let error = open_with_flags(&database, flags).unwrap_err().to_string();
            assert!(error.contains("Неофициальная сборка"), "{error}");
            assert!(!database.exists());
        }
        assert!(open(temp.path().join("ark.db")).is_ok());
    }
}
