//! A profile can carry a foreign definition under a version the engine ships:
//! `types.register` writes the version an application speaks, and a later
//! release can adopt that same label for its own schema. The Engine must open
//! such a database, park the foreign definition and install its own (#325).

use rusqlite::{params, Connection};

const FOREIGN_SCHEMA: &str =
    r#"{"type":"object","properties":{"extensions":{"type":"object"}},"required":[]}"#;
const OTHER_FOREIGN_SCHEMA: &str =
    r#"{"type":"object","properties":{"body":{"type":"string"}},"required":["body"]}"#;
const FOREIGN_HASH: &str = "a7d41d45c6aa8c01934b0d3c1f0a8f5e2b1c3d4e5f60718293a4b5c6d7e8f901";
const OTHER_FOREIGN_HASH: &str = "b8e52e56d7bb9d12a45c1e4d2a1b9f6f3c2d1e5f60718293a4b5c6d7e8f90123";

fn initialized() -> Connection {
    let connection = Connection::open_in_memory().expect("in-memory database opens");
    crate::open::init_schema_prerequisites(&connection).expect("schema prerequisites initialize");
    crate::canonical_migrations::registry::prepare_registry_for_objects(&connection)
        .expect("canonical definitions install");
    connection
}

/// What an application's `types.register` leaves behind: a row under the
/// version label, carrying someone else's definition.
fn poison_note(connection: &Connection, schema: &str, schema_hash: &str) {
    connection
        .execute(
            concat!(
                "UPDATE object_type_versions SET schema_json=?1,ui_schema_json='{}',",
                "content_contract_json='{}',relations_json='[]',sync_policy_json='{}',",
                "schema_hash=?2 WHERE type_id='core.note' AND version='0.2.0'"
            ),
            params![schema, schema_hash],
        )
        .expect("the foreign definition overwrites the row");
}

fn note_definition(connection: &Connection) -> (String, String) {
    connection
        .query_row(
            concat!(
                "SELECT schema_json,schema_hash FROM object_type_versions",
                " WHERE type_id='core.note' AND version='0.2.0'"
            ),
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .expect("the note definition is installed")
}

fn archived_foreign_definitions(connection: &Connection) -> i64 {
    connection
        .query_row(
            concat!(
                "SELECT count(*) FROM legacy_type_definition_archive",
                " WHERE legacy_type_id='core.note@0.2.0' AND canonical_type_id='core.note'"
            ),
            [],
            |row| row.get(0),
        )
        .expect("the archive is readable")
}

fn insert_note(connection: &Connection, id: &str, version: &str, props: &str) {
    connection
        .execute(
            concat!(
                "INSERT INTO objects(id,type_id,type_version,title,content_json,props_json,",
                "created_at,updated_at,deleted_at) VALUES(?1,'core.note',?2,'Note','{}',?3,",
                "'2026-01-01T00:00:00.000Z','2026-01-01T00:00:00.000Z',NULL)"
            ),
            params![id, version, props],
        )
        .expect("the note inserts");
}

#[test]
fn a_foreign_definition_under_the_live_version_is_archived_not_fatal() {
    let connection = initialized();
    let (canonical_schema, canonical_hash) = note_definition(&connection);
    poison_note(&connection, FOREIGN_SCHEMA, FOREIGN_HASH);

    crate::canonical_migrations::registry::prepare_registry_for_objects(&connection)
        .expect("the Engine opens a profile with a foreign definition");

    let (schema, hash) = note_definition(&connection);
    assert_eq!(
        schema, canonical_schema,
        "the shipped schema takes the label"
    );
    assert_eq!(hash, canonical_hash, "the shipped hash follows the schema");
    assert_eq!(
        archived_foreign_definitions(&connection),
        1,
        "the foreign definition is parked, not dropped"
    );
    let versions: String = connection
        .query_row(
            concat!(
                "SELECT versions_json FROM legacy_type_definition_archive",
                " WHERE legacy_type_id='core.note@0.2.0'"
            ),
            [],
            |row| row.get(0),
        )
        .expect("the archived payload is readable");
    assert!(
        versions.contains(FOREIGN_HASH),
        "the archived payload keeps the foreign definition: {versions}"
    );
}

#[test]
fn repeated_drift_under_the_same_label_still_opens() {
    let connection = initialized();
    let (_, canonical_hash) = note_definition(&connection);
    poison_note(&connection, FOREIGN_SCHEMA, FOREIGN_HASH);
    crate::canonical_migrations::registry::prepare_registry_for_objects(&connection)
        .expect("the first foreign definition does not stop startup");

    poison_note(&connection, OTHER_FOREIGN_SCHEMA, OTHER_FOREIGN_HASH);
    crate::canonical_migrations::registry::ensure_canonical_type_versions(&connection)
        .expect("a second foreign definition does not stop startup");

    let (_, hash) = note_definition(&connection);
    assert_eq!(hash, canonical_hash, "the shipped definition is back");
    assert_eq!(
        archived_foreign_definitions(&connection),
        1,
        "the archive keeps the first foreign definition and never grows a conflict"
    );
}

#[test]
fn notes_written_under_the_foreign_label_start_on_the_live_shape() {
    let connection = initialized();
    poison_note(&connection, FOREIGN_SCHEMA, FOREIGN_HASH);
    insert_note(
        &connection,
        "old-version",
        "0.1.0",
        r#"{"description":"old","extensions":{"entry_kind":"journal"}}"#,
    );
    insert_note(
        &connection,
        "foreign-label",
        "0.2.0",
        r#"{"description":"foreign","extensions":{"entry_kind":"note","voice":null}}"#,
    );

    crate::canonical_migrations::registry::prepare_registry_for_objects(&connection)
        .expect("the Engine opens");
    crate::canonical_migrations::core_objects::migrate_core_objects(&connection)
        .expect("objects are rewritten onto the live version");

    for (id, kind) in [("old-version", "journal"), ("foreign-label", "note")] {
        let (version, props): (String, String) = connection
            .query_row(
                "SELECT type_version,props_json FROM objects WHERE id=?1",
                [id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .expect("the note is readable");
        assert_eq!(version, "0.2.0", "{id}: the note lands on the live version");
        let props: serde_json::Value = serde_json::from_str(&props).expect("props stay valid JSON");
        assert_eq!(
            props["kind"], kind,
            "{id}: the old shape becomes the live `kind`"
        );
        assert!(
            props.get("extensions").is_none(),
            "{id}: the `extensions` bag is gone"
        );
    }
}
