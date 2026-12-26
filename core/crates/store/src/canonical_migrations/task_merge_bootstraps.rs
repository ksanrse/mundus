//! Startup rewrite of legacy task-merge bootstrap snapshots onto the live
//! type version.
//!
//! A bootstrap written by an older engine carries the type version that was
//! live when it was written (core.task 0.1.0 before the 0.2.0-only release).
//! The objects table is rewritten at startup by `core_objects`, but the
//! bootstrap snapshots in `task_merge_bootstraps` are immutable journal
//! records and were never covered — every journal read that reached such a
//! row failed verification and silently stopped the whole task-merge channel.
//!
//! This pass covers them with the same author-declared transitions:
//! - each row is verified first — the stored payload must still match its
//!   stored digest, so a corrupt row is never rewritten;
//! - the snapshot object is migrated in memory through
//!   `domain::r#type::migrate` and the row is rewritten with the recomputed
//!   canonical payload and digest;
//! - `bootstrap_id`, `baseline_ids`, links and `source_hlc` are preserved, so
//!   journal positions and baseline operation identities stay valid;
//! - rows that do not parse, fail verification or carry an undeclared version
//!   are skipped and logged, never rewritten — one bad row cannot block the
//!   others;
//! - the rewrite runs in a savepoint after a verified backup copy, exactly
//!   like the core-object pass, and is idempotent: a second start is a no-op.

use domain::task_merge::TaskMergeBootstrap;
use rusqlite::{params, Connection};

use super::core_objects::backup_before_migration;

#[derive(Debug, Default, PartialEq, Eq)]
pub struct BootstrapMigrationReport {
    /// Rows rewritten onto the live type version.
    pub migrated: usize,
    /// Rows skipped and logged (unparseable, corrupt or undeclared version).
    pub skipped: usize,
    /// Backup copy published before the rewrite, when one was needed.
    pub backup_id: Option<String>,
}

pub fn migrate_task_merge_bootstraps(
    connection: &Connection,
) -> Result<BootstrapMigrationReport, String> {
    let rows = {
        let mut statement = connection
            .prepare(
                "SELECT bootstrap_id, bootstrap_json, payload_sha256
                 FROM task_merge_bootstraps ORDER BY bootstrap_id",
            )
            .map_err(|error| error.to_string())?;
        let rows = statement
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                ))
            })
            .map_err(|error| error.to_string())?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|error| error.to_string())?
    };

    let mut pending: Vec<(String, String, String)> = Vec::new();
    let mut skipped = 0usize;
    for (bootstrap_id, json, stored_digest) in rows {
        match plan_row(&json, &stored_digest) {
            Ok(Some((new_json, new_digest))) => {
                pending.push((bootstrap_id, new_json, new_digest));
            }
            Ok(None) => {}
            Err(error) => {
                skipped += 1;
                eprintln!("[task_merge] bootstrap migration skipping {bootstrap_id}: {error}");
            }
        }
    }

    if pending.is_empty() {
        return Ok(BootstrapMigrationReport {
            migrated: 0,
            skipped,
            backup_id: None,
        });
    }
    let backup_id = backup_before_migration(connection)?;
    apply(connection, &pending)?;
    Ok(BootstrapMigrationReport {
        migrated: pending.len(),
        skipped,
        backup_id,
    })
}

/// Verify one stored row against its own digest, then plan the rewrite.
///
/// Returns `Ok(None)` when the row is already on the live version, `Err` when
/// the row must be left untouched (unparseable, digest mismatch, undeclared
/// version), and `Ok(Some((json, digest)))` with the rewritten payload.
fn plan_row(json: &str, stored_digest: &str) -> Result<Option<(String, String)>, String> {
    let bootstrap: TaskMergeBootstrap = serde_json::from_str(json)
        .map_err(|error| format!("bootstrap_json does not parse: {error}"))?;
    let (canonical, canonical_json, digest) =
        crate::task_merge::canonical_bootstrap(bootstrap).map_err(|error| error.to_string())?;
    if canonical_json != json || digest != stored_digest {
        return Err("stored payload does not match its stored digest (corrupt row)".into());
    }
    let mut migrated = canonical;
    if !domain::r#type::migrate(&mut migrated.object)? {
        return Ok(None);
    }
    let (_, new_json, new_digest) =
        crate::task_merge::canonical_bootstrap(migrated).map_err(|error| error.to_string())?;
    Ok(Some((new_json, new_digest)))
}

fn apply(connection: &Connection, pending: &[(String, String, String)]) -> Result<(), String> {
    connection
        .execute_batch("SAVEPOINT task_merge_bootstrap_migration")
        .map_err(|error| error.to_string())?;
    let result = (|| {
        for (bootstrap_id, json, digest) in pending {
            connection
                .execute(
                    "UPDATE task_merge_bootstraps
                     SET bootstrap_json = ?2, payload_sha256 = ?3
                     WHERE bootstrap_id = ?1",
                    params![bootstrap_id, json, digest],
                )
                .map_err(|error| error.to_string())?;
        }
        Ok::<(), String>(())
    })();
    match result {
        Ok(()) => connection
            .execute_batch("RELEASE task_merge_bootstrap_migration")
            .map_err(|error| error.to_string()),
        Err(error) => {
            let _ = connection.execute_batch(
                "ROLLBACK TO task_merge_bootstrap_migration; \
                 RELEASE task_merge_bootstrap_migration",
            );
            Err(error)
        }
    }
}

#[cfg(test)]
#[path = "task_merge_bootstraps/tests.rs"]
mod tests;
