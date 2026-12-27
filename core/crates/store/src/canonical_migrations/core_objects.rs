//! Rewrite stored `core.*` objects onto their live type version at startup.
//!
//! A database written by an older Mundus keeps the prop shape it was written
//! with. [`migrate_core_objects`] reads those rows, applies
//! `domain::r#type::migrate`, and writes the result back — after taking a
//! verified copy of the database, so a failure is recoverable from `backups/`.
//!
//! Object revisions are deliberately *not* bumped. Peers migrate every
//! inbound object on their own side, so a new revision here would re-upload
//! the whole journal for no gain, and an old local revision is still the
//! truth for conflict resolution.

use std::fmt;
use std::path::Path;
use std::time::Duration;

use chrono::{DateTime, Utc};
use domain::types::MundusCoreObject;
use rusqlite::{Connection, Row};
use serde_json::Value;

/// Types whose 0.2.0 rewrites exist. Any other type is left untouched.
const MIGRATION_TYPES: [&str; 3] = ["core.note", "core.person", "core.task"];
/// Same prefix the scheduled backup uses, so `db_backup_list`, `validate`,
/// `restore` and the retention pass treat the pre-migration copy as a backup.
const BACKUP_FILE_PREFIX: &str = "ark.db.backup-v1-";
const BACKUP_PAGES_PER_STEP: i32 = 512;
const BACKUP_NAME_ATTEMPTS: i64 = 60;

#[derive(Debug, Default, PartialEq, Eq)]
pub struct MigrationReport {
    /// Objects rewritten onto their live type version.
    pub migrated: usize,
    /// Snapshot in `backups/` taken before the rewrite, when one was needed.
    pub backup_id: Option<String>,
}

#[derive(Debug)]
pub enum MigrationError {
    /// The rewrite never ran: no verified copy could be published first.
    Backup(String),
    Storage(String),
}

impl fmt::Display for MigrationError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Backup(detail) => write!(formatter, "pre-migration backup failed: {detail}"),
            Self::Storage(detail) => write!(formatter, "core object migration failed: {detail}"),
        }
    }
}

impl std::error::Error for MigrationError {}

fn storage(error: impl fmt::Display) -> MigrationError {
    MigrationError::Storage(error.to_string())
}

/// Rewrite every stored object that is not yet on its live type version.
/// Idempotent: a second call finds nothing to do and takes no new copy.
pub fn migrate_core_objects(connection: &Connection) -> Result<MigrationReport, MigrationError> {
    let pending = pending_objects(connection).map_err(storage)?;
    if pending.is_empty() {
        return Ok(MigrationReport::default());
    }
    let backup_id = backup_before_migration(connection).map_err(MigrationError::Backup)?;
    apply(connection, &pending).map_err(storage)?;
    Ok(MigrationReport {
        migrated: pending.len(),
        backup_id,
    })
}

fn pending_objects(connection: &Connection) -> Result<Vec<MundusCoreObject>, String> {
    let mut statement = connection
        .prepare(concat!(
            "SELECT id,type_id,type_version,title,content_json,props_json,created_at,",
            "updated_at,deleted_at FROM objects WHERE type_id IN ('core.note','core.person',",
            "'core.task') ORDER BY id"
        ))
        .map_err(|error| error.to_string())?;
    let stored = statement
        .query_map([], map_object_row)
        .map_err(|error| error.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| error.to_string())?;
    let mut pending = Vec::new();
    // A row whose JSON does not parse is left exactly as it is: rewriting it
    // from a placeholder would destroy what the user has.
    for mut object in stored.into_iter().flatten() {
        if domain::r#type::migrate(&mut object)? {
            pending.push(object);
        }
    }
    Ok(pending)
}

fn map_object_row(row: &Row<'_>) -> rusqlite::Result<Option<MundusCoreObject>> {
    let content_json: String = row.get(4)?;
    let props_json: String = row.get(5)?;
    let (Some(content_json), Some(props_json)) =
        (parse_json(&content_json), parse_json(&props_json))
    else {
        return Ok(None);
    };
    Ok(Some(MundusCoreObject {
        id: row.get(0)?,
        type_id: row.get(1)?,
        type_version: row.get(2)?,
        title: row.get(3)?,
        content_json,
        props_json,
        created_at: row.get(6)?,
        updated_at: row.get(7)?,
        deleted_at: row.get(8)?,
    }))
}

fn parse_json(raw: &str) -> Option<Value> {
    serde_json::from_str(raw).ok()
}

fn apply(connection: &Connection, pending: &[MundusCoreObject]) -> Result<(), String> {
    connection
        .execute_batch("SAVEPOINT core_object_migration")
        .map_err(|error| error.to_string())?;
    let result = (|| {
        for object in pending {
            crate::objects::upsert_object(connection, object)?;
        }
        Ok::<(), String>(())
    })();
    match result {
        Ok(()) => connection
            .execute_batch("RELEASE core_object_migration")
            .map_err(|error| error.to_string()),
        Err(error) => {
            let _ = connection
                .execute_batch("ROLLBACK TO core_object_migration; RELEASE core_object_migration");
            Err(error)
        }
    }
}

/// Copy the live database into `backups/` before the first row is rewritten.
/// `Ok(None)` means there is nothing to copy: an in-memory database.
pub(crate) fn backup_before_migration(connection: &Connection) -> Result<Option<String>, String> {
    let Some(db_path) = database_path(connection)? else {
        return Ok(None);
    };
    let directory = crate::snapshot::backups_dir(&db_path);
    std::fs::create_dir_all(&directory).map_err(|error| error.to_string())?;
    publish_backup(&db_path, &directory, Utc::now()).map(Some)
}

fn publish_backup(db_path: &str, directory: &Path, now: DateTime<Utc>) -> Result<String, String> {
    let src = Path::new(db_path)
        .canonicalize()
        .map_err(|error| format!("live database path is not resolvable: {error}"))?;
    let src = src.to_str().ok_or("live database path is not UTF-8")?;
    for offset in 0..BACKUP_NAME_ATTEMPTS {
        let id = format!(
            "{BACKUP_FILE_PREFIX}{}",
            (now + chrono::Duration::seconds(offset)).format("%Y-%m-%d-%H%M%S")
        );
        let destination = directory.join(&id);
        if destination.exists() {
            continue;
        }
        return match crate::snapshot::backup_to_file_chunked_verified(
            src,
            destination
                .to_str()
                .ok_or("backup destination path is not UTF-8")?,
            BACKUP_PAGES_PER_STEP,
            Duration::ZERO,
        ) {
            Ok(()) => Ok(id),
            Err(error) => Err(error),
        };
    }
    Err(format!(
        "no free backup name next to {db_path}: {BACKUP_NAME_ATTEMPTS} timestamps are taken"
    ))
}

/// File backing the main database, or `None` for an in-memory database.
fn database_path(connection: &Connection) -> Result<Option<String>, String> {
    let mut statement = connection
        .prepare("PRAGMA database_list")
        .map_err(|error| error.to_string())?;
    let mut rows = statement.query([]).map_err(|error| error.to_string())?;
    while let Some(row) = rows.next().map_err(|error| error.to_string())? {
        let name: String = row.get(1).map_err(|error| error.to_string())?;
        let file: String = row.get(2).map_err(|error| error.to_string())?;
        if name == "main" {
            return Ok((!file.is_empty()).then_some(file));
        }
    }
    Ok(None)
}

/// Whether an object of this type is eligible for the startup rewrite.
pub fn is_migration_type(type_id: &str) -> bool {
    MIGRATION_TYPES.contains(&type_id)
}

#[cfg(test)]
mod tests;
