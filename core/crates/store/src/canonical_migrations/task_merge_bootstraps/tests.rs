//! Startup rewrite of legacy task-merge bootstrap snapshots: what a database
//! written by an older engine looks like before and after the pass.

use super::{migrate_task_merge_bootstraps, BootstrapMigrationReport};
use domain::task_merge::{OperationId, TaskMergeBootstrap, TaskMergeUnit};
use domain::types::{MundusCoreObject, ObjectLink};
use rusqlite::Connection;
use serde_json::json;

/// The snapshot exactly as an engine before the 0.2.0-only release wrote it:
/// the object carries the type version that was live when it was written.
fn legacy_bootstrap(object_id: &str, id_hex: &str) -> TaskMergeBootstrap {
    TaskMergeBootstrap {
        id: OperationId::parse(id_hex).expect("valid id"),
        object: MundusCoreObject {
            id: object_id.into(),
            type_id: "core.task".into(),
            type_version: "0.1.0".into(),
            title: "Task".into(),
            content_json: json!({"type": "doc", "content": []}),
            props_json: json!({
                "state": {"kind": "open", "at": null},
                "planning": {"kind": "inbox", "period": "any", "date": null},
                "deadline": null, "reminders": [], "recurrence": null,
                "priority": "none", "checklist": []
            }),
            created_at: "2026-10-17T00:00:00Z".into(),
            updated_at: "2026-10-17T00:00:00Z".into(),
            deleted_at: None,
        },
        links: vec![ObjectLink {
            id: format!("link-{object_id}"),
            source_object_id: object_id.into(),
            target_object_id: "project-1".into(),
            link_type: "task.project".into(),
            created_at: "2026-10-17T00:00:00Z".into(),
        }],
        source_hlc: "2026-10-28T21:44:25.483Z:000000:ark-core-rpc-local".into(),
        baseline_ids: TaskMergeUnit::ALL
            .iter()
            .enumerate()
            .map(|(index, unit)| {
                (
                    *unit,
                    OperationId::parse(format!("{:032x}", index + 1)).expect("valid id"),
                )
            })
            .collect(),
    }
}

fn initialized(path: &str) -> Connection {
    let connection = crate::open::open_db(path).expect("database opens");
    crate::open::init_schema(&connection).expect("schema initializes");
    connection
}

/// Insert a bootstrap row exactly as the old engine left it: raw SQL that
/// bypasses every current check. `corrupt` stores a digest that does not
/// match the payload. Returns the stored json and the computed digest.
fn seed_bootstrap_row(
    connection: &Connection,
    bootstrap: &TaskMergeBootstrap,
    corrupt: bool,
) -> (String, String) {
    let (_, json, digest) =
        crate::task_merge::canonical_bootstrap(bootstrap.clone()).expect("bootstrap canonicalizes");
    let stored_digest = if corrupt {
        "0".repeat(64)
    } else {
        digest.clone()
    };
    connection
        .execute(
            "INSERT INTO task_merge_bootstraps(
                bootstrap_id, object_id, bootstrap_json, payload_sha256
             ) VALUES (?1, ?2, ?3, ?4)",
            rusqlite::params![
                bootstrap.id.as_str(),
                bootstrap.object.id,
                json,
                stored_digest
            ],
        )
        .expect("bootstrap row inserts");
    (json, digest)
}

fn stored_row(connection: &Connection, id: &str) -> (String, String) {
    connection
        .query_row(
            "SELECT bootstrap_json, payload_sha256 FROM task_merge_bootstraps
             WHERE bootstrap_id = ?1",
            [id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .expect("bootstrap row reads")
}

fn backup_names(path: &str) -> Vec<String> {
    let directory = crate::snapshot::backups_dir(path);
    if !directory.is_dir() {
        return Vec::new();
    }
    let mut names: Vec<String> = std::fs::read_dir(&directory)
        .expect("backups directory reads")
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with("ark.db.backup-v1-"))
        .filter(|name| !name.ends_with(".manifest.json"))
        .collect();
    names.sort();
    names
}

#[test]
fn a_database_with_legacy_bootstrap_rows_migrates_and_a_restart_is_a_no_op() {
    let directory = crate::test_support::test_temp_dir().expect("temporary directory");
    let path = directory.path().join("ark.db");
    let path = path.to_str().expect("temporary path is UTF-8");

    // First start: current schema, then rows seeded the way the old engine
    // left them (raw SQL, original 0.1.0 form).
    let connection = initialized(path);
    let legacy = legacy_bootstrap("task-1", "10000000000000000000000000000000");
    let (legacy_json, legacy_digest) = seed_bootstrap_row(&connection, &legacy, false);
    let corrupt = legacy_bootstrap("task-2", "20000000000000000000000000000000");
    let (corrupt_json, _) = seed_bootstrap_row(&connection, &corrupt, true);
    let mut live = legacy_bootstrap("task-3", "30000000000000000000000000000000");
    live.object.type_version = "0.2.0".into();
    let (live_json, _) = seed_bootstrap_row(&connection, &live, false);
    drop(connection);

    // Second start: the startup pass rewrites the legacy row only, after a
    // verified backup copy.
    let connection = initialized(path);
    assert_eq!(
        backup_names(path).len(),
        1,
        "the copy lands before the rewrite"
    );

    let (json, digest) = stored_row(&connection, "10000000000000000000000000000000");
    assert_ne!(json, legacy_json, "the legacy row is rewritten");
    assert_ne!(digest, legacy_digest, "the digest is recomputed");
    let migrated: TaskMergeBootstrap = serde_json::from_str(&json).expect("stored json parses");
    assert_eq!(migrated.object.type_version, "0.2.0");
    assert_eq!(migrated.id, legacy.id, "bootstrap identity is preserved");
    assert_eq!(migrated.baseline_ids, legacy.baseline_ids);
    assert_eq!(migrated.links, legacy.links);
    assert_eq!(migrated.source_hlc, legacy.source_hlc);
    assert_eq!(migrated.object.props_json, legacy.object.props_json);
    crate::task_merge::verify_bootstrap_payload(migrated, &json, &digest)
        .expect("rewritten row verifies against its new digest");

    // The corrupt row and the already-live row are byte-identical to the seed.
    assert_eq!(
        stored_row(&connection, "20000000000000000000000000000000"),
        (corrupt_json, "0".repeat(64)),
        "a corrupt row is never rewritten"
    );
    assert_eq!(
        stored_row(&connection, "30000000000000000000000000000000").0,
        live_json,
        "a live row is left untouched"
    );

    // The pass is idempotent and reports what it did.
    let report = migrate_task_merge_bootstraps(&connection).expect("migration reruns");
    assert_eq!(
        report,
        BootstrapMigrationReport {
            migrated: 0,
            skipped: 1,
            backup_id: None,
        }
    );

    // A third start (restart) changes nothing and takes no new backup.
    drop(connection);
    let connection = initialized(path);
    assert_eq!(backup_names(path).len(), 1, "no second backup on restart");
    assert_eq!(
        stored_row(&connection, "10000000000000000000000000000000").0,
        json
    );
}

#[test]
fn an_in_memory_database_migrates_without_a_backup_copy() {
    let connection = Connection::open_in_memory().expect("database opens");
    connection
        .execute_batch(
            "CREATE TABLE task_merge_bootstraps (
                bootstrap_id TEXT PRIMARY KEY,
                object_id TEXT NOT NULL,
                bootstrap_json TEXT NOT NULL,
                payload_sha256 TEXT NOT NULL
             )",
        )
        .expect("fixture table creates");
    let legacy = legacy_bootstrap("task-1", "10000000000000000000000000000000");
    seed_bootstrap_row(&connection, &legacy, false);

    let report = migrate_task_merge_bootstraps(&connection).expect("migration runs");
    assert_eq!(report.migrated, 1);
    assert_eq!(report.skipped, 0);
    assert_eq!(
        report.backup_id, None,
        "an in-memory database has no file to copy"
    );

    let (json, digest) = stored_row(&connection, "10000000000000000000000000000000");
    let migrated: TaskMergeBootstrap = serde_json::from_str(&json).expect("stored json parses");
    assert_eq!(migrated.object.type_version, "0.2.0");
    crate::task_merge::verify_bootstrap_payload(migrated, &json, &digest)
        .expect("rewritten row verifies");
}
