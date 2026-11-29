//! Startup rewrite of stored `core.*` objects: what a database written
//! by an older Mundus looks like before and after the pass.

use super::is_migration_type;
use rusqlite::Connection;
use serde_json::{json, Value};

fn initialized(path: &str) -> Connection {
    let connection = crate::open::open_db(path).expect("database opens");
    crate::open::init_schema(&connection).expect("schema initializes");
    connection
}

fn insert_note(connection: &Connection, id: &str, props: Value) {
    connection
        .execute(
            concat!(
                "INSERT INTO objects(id,type_id,type_version,title,content_json,props_json,",
                "created_at,updated_at,deleted_at) VALUES(?1,'core.note','0.1.0','Note',",
                "'{}',?2,'2026-01-01T00:00:00.000Z','2026-01-01T00:00:00.000Z',NULL)"
            ),
            rusqlite::params![id, serde_json::to_string(&props).expect("props serialize")],
        )
        .expect("note inserts");
}

fn stored(connection: &Connection, id: &str) -> (String, Value) {
    connection
        .query_row(
            "SELECT type_version,props_json FROM objects WHERE id=?1",
            [id],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    serde_json::from_str::<Value>(&row.get::<_, String>(1)?)
                        .expect("stored props are JSON"),
                ))
            },
        )
        .expect("object reads")
}

#[test]
fn only_the_rewritten_types_are_eligible() {
    assert!(is_migration_type("core.note"));
    assert!(is_migration_type("core.person"));
    assert!(is_migration_type("core.task"));
    assert!(!is_migration_type("core.project"));
    assert!(!is_migration_type("com.mundus.atlas.note"));
}

const OLD_NOTE_VERSION_ROW: &str = concat!(
    "INSERT INTO object_type_versions(type_id,version,schema_json,ui_schema_json,",
    "content_contract_json,relations_json,sync_policy_json,schema_hash,created_at) VALUES(",
    "'core.note','0.1.0',?1,'{}','{}','[]','{}',?2,'2026-01-01T00:00:00.000Z')"
);
const OLD_PERSON_VERSION_ROW: &str = concat!(
    "INSERT INTO object_type_versions(type_id,version,schema_json,ui_schema_json,",
    "content_contract_json,relations_json,sync_policy_json,schema_hash,created_at) VALUES(",
    "'core.person','0.1.0',?1,'{}','{}','[]','{}',?2,'2026-01-01T00:00:00.000Z')"
);
const OLD_TASK_VERSION_ROW: &str = concat!(
    "INSERT INTO object_type_versions(type_id,version,schema_json,ui_schema_json,",
    "content_contract_json,relations_json,sync_policy_json,schema_hash,created_at) VALUES(",
    "'core.task','0.1.0',?1,'{}','{}','[]','{}',?2,'2026-01-01T00:00:00.000Z')"
);

fn downgrade_registry_to_010(connection: &Connection, type_id: &str, statement: &str) {
    connection
        .execute(
            "DELETE FROM object_type_versions WHERE type_id=?1",
            [type_id],
        )
        .expect("live version rows drop");
    connection
        .execute(statement, ["{}", "0".repeat(64).as_str()])
        .expect("historical version row inserts");
    connection
        .execute(
            "UPDATE object_types SET current_version='0.1.0' WHERE id=?1",
            [type_id],
        )
        .expect("current version downgrades");
}

fn insert_object(connection: &Connection, id: &str, type_id: &str, props: &Value) {
    connection
        .execute(
            concat!(
                "INSERT INTO objects(id,type_id,type_version,title,content_json,props_json,",
                "created_at,updated_at,deleted_at) VALUES(?1,?2,'0.1.0','Object','{}',?3,",
                "'2026-01-01T00:00:00.000Z','2026-01-01T00:00:00.000Z',NULL)"
            ),
            rusqlite::params![
                id,
                type_id,
                serde_json::to_string(props).expect("props serialize")
            ],
        )
        .expect("object inserts");
}

/// A database in the state a user upgrading from the previous release has:
/// every rewritten type frozen at 0.1.0, and its rows in the old shape.
fn seed_database_as_the_user_has_it(path: &str) {
    let connection = initialized(path);
    downgrade_registry_to_010(&connection, "core.note", OLD_NOTE_VERSION_ROW);
    downgrade_registry_to_010(&connection, "core.person", OLD_PERSON_VERSION_ROW);
    downgrade_registry_to_010(&connection, "core.task", OLD_TASK_VERSION_ROW);
    insert_object(
        &connection,
        "plain-note",
        "core.note",
        &json!({"description": null, "extensions": {}}),
    );
    insert_object(
        &connection,
        "journal-note",
        "core.note",
        &json!({"description": "today", "extensions": {"entry_kind": "journal"}}),
    );
    insert_object(
        &connection,
        "voice-journal",
        "core.note",
        &json!({
            "description": "spoken",
            "extensions": {"entry_kind": "journal", "voice": {
                "durationMs": 4200, "peaks": [0.2, 0.9], "data": "AAAA"
            }}
        }),
    );
    insert_object(
        &connection,
        "person",
        "core.person",
        &json!({
            "firstName": "Джон", "lastName": "Доу", "patronymic": null,
            "birthDate": null, "extensions": {"phone": "+1"}
        }),
    );
    insert_object(
        &connection,
        "task",
        "core.task",
        &json!({
            "state": {"kind": "open", "at": null},
            "planning": {"kind": "inbox", "period": "any", "date": null},
            "deadline": null, "reminders": [], "recurrence": null,
            "priority": "none", "checklist": [], "extensions": {}
        }),
    );
    drop(connection);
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
fn a_database_written_by_the_previous_release_migrates_and_a_second_start_is_a_no_op() {
    let directory = crate::test_support::test_temp_dir().expect("temporary directory");
    let path = directory.path().join("ark.db");
    let path = path.to_str().expect("temporary path is UTF-8");
    seed_database_as_the_user_has_it(path);

    let connection = initialized(path);
    assert_eq!(
        backup_names(path).len(),
        1,
        "the copy lands before the rewrite"
    );
    let (version, fields) = stored(&connection, "plain-note");
    assert_eq!(version, "0.2.0");
    assert_eq!(
        fields,
        json!({"description": null, "kind": "note", "voice": null})
    );
    let (version, fields) = stored(&connection, "journal-note");
    assert_eq!(version, "0.2.0");
    assert_eq!(
        fields,
        json!({"description": "today", "kind": "journal", "voice": null})
    );
    let (version, fields) = stored(&connection, "voice-journal");
    assert_eq!(version, "0.2.0");
    assert_eq!(fields["kind"], json!("journal"));
    assert_eq!(
        fields["voice"],
        json!({"durationMs": 4200, "peaks": [0.2, 0.9], "data": "AAAA"}),
        "the voice fragment is not lost"
    );
    assert!(fields.get("extensions").is_none());
    let (version, fields) = stored(&connection, "person");
    assert_eq!(version, "0.2.0");
    assert!(fields.get("extensions").is_none());
    assert_eq!(fields["firstName"], json!("Джон"));
    let (version, _) = stored(&connection, "task");
    assert_eq!(version, "0.2.0");
    for type_id in ["core.note", "core.person", "core.task"] {
        let current: String = connection
            .query_row(
                "SELECT current_version FROM object_types WHERE id=?1",
                [type_id],
                |row| row.get(0),
            )
            .expect("type row reads");
        assert_eq!(current, "0.2.0", "{type_id} moves to the live version");
    }
    drop(connection);

    let connection = initialized(path);
    assert_eq!(
        backup_names(path).len(),
        1,
        "a second start finds nothing to migrate and copies nothing"
    );
    let (version, fields) = stored(&connection, "voice-journal");
    assert_eq!(version, "0.2.0");
    assert_eq!(fields["voice"]["durationMs"], json!(4200));
    drop(connection);
}

#[test]
fn startup_rewrites_old_rows_and_backs_the_database_up_first() {
    let directory = crate::test_support::test_temp_dir().expect("temporary directory");
    let path = directory.path().join("ark.db");
    let path = path.to_str().expect("temporary path is UTF-8");
    let connection = initialized(path);
    insert_note(
        &connection,
        "journal",
        json!({"description": null, "extensions": {"entry_kind": "journal"}}),
    );
    drop(connection);

    let connection = initialized(path);
    let (version, fields) = stored(&connection, "journal");
    assert_eq!(version, "0.2.0");
    assert_eq!(
        fields,
        json!({"description": null, "kind": "journal", "voice": null})
    );

    let backups: Vec<String> = std::fs::read_dir(crate::snapshot::backups_dir(path))
        .expect("backups directory exists")
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with("ark.db.backup-v1-"))
        .filter(|name| !name.ends_with(".manifest.json"))
        .collect();
    assert_eq!(backups.len(), 1, "one pre-migration copy is published");
    drop(connection);
}

/// A row whose props do not parse stays byte for byte as it was: the
/// rewrite must never replace unreadable data with a placeholder.
#[test]
fn a_row_with_broken_json_is_left_exactly_as_it_is() {
    let directory = crate::test_support::test_temp_dir().expect("temporary directory");
    let path = directory.path().join("ark.db");
    let path = path.to_str().expect("temporary path is UTF-8");
    let connection = initialized(path);
    connection
        .execute(
            concat!(
                "INSERT INTO objects(id,type_id,type_version,title,content_json,props_json,",
                "created_at,updated_at,deleted_at) VALUES(?1,'core.note','0.1.0','broken',",
                "'{\"type\":\"doc\"}','{not json',",
                "'2026-01-01T00:00:00.000Z','2026-01-01T00:00:00.000Z',NULL)"
            ),
            ["broken-note"],
        )
        .expect("broken row inserts");
    drop(connection);

    let connection = initialized(path);
    let (version, raw): (String, String) = connection
        .query_row(
            "SELECT type_version,props_json FROM objects WHERE id='broken-note'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .expect("broken row survives");
    assert_eq!(version, "0.1.0");
    assert_eq!(raw, "{not json");
    drop(connection);
}

#[test]
fn a_database_without_old_rows_takes_no_copy() {
    let directory = crate::test_support::test_temp_dir().expect("temporary directory");
    let path = directory.path().join("ark.db");
    let path = path.to_str().expect("temporary path is UTF-8");
    drop(initialized(path));

    let connection = initialized(path);
    assert!(!crate::snapshot::backups_dir(path).exists());
    drop(connection);
}
