use crate::type_registry::{
    insert_type_version, list_type_versions, register_alias, resolve_alias, set_base_type,
    set_current_version, set_status,
};
use domain::r#type::{canonical_schema_hash, AliasRecord, TypeVersion};
use rusqlite::{params, Connection};
use serde_json::json;

fn legacy_db() -> Connection {
    let conn = Connection::open_in_memory().unwrap();
    conn.execute_batch(concat!(
        r#"PRAGMA foreign_keys = ON;
         CREATE TABLE object_types (
           id TEXT PRIMARY KEY, name TEXT NOT NULL, schema_json TEXT NOT NULL,
           ui_schema_json TEXT NOT NULL, created_at TEXT NOT NULL, updated_at TEXT NOT NULL,
           system_locked INTEGER NOT NULL DEFAULT 0
         );
         CREATE TABLE objects (
           id TEXT PRIMARY KEY, type_id TEXT NOT NULL, title TEXT NOT NULL,
           content_json TEXT NOT NULL, props_json TEXT NOT NULL, created_at TEXT NOT NULL,
           updated_at TEXT NOT NULL, deleted_at TEXT,
           FOREIGN KEY(type_id) REFERENCES object_types(id)
         );
         CREATE TABLE object_links (
           id TEXT PRIMARY KEY, source_object_id TEXT NOT NULL, target_object_id TEXT NOT NULL,
           link_type TEXT NOT NULL, created_at TEXT NOT NULL,
           FOREIGN KEY(source_object_id) REFERENCES objects(id),
           FOREIGN KEY(target_object_id) REFERENCES objects(id)
         );
         CREATE TABLE sync_pending_objects (
           id TEXT PRIMARY KEY, payload TEXT NOT NULL, awaited_type_id TEXT NOT NULL,
           received_at TEXT NOT NULL
         );
         INSERT INTO object_types VALUES ('legacy', "#,
        r#"'Legacy', '{"b":2,"a":1}', '{"ui":true}', 'created', 'updated', 0);
         INSERT INTO objects VALUES ('live', "#,
        r#"'legacy', 'Live', '{"x":1}', '{"p":2}', 'oc', 'ou', NULL);
         INSERT INTO objects VALUES ('deleted', 'legacy', "#,
        r#"'Deleted', '{"x":2}', '{"p":3}', 'dc', 'du', 'deleted-at');
         INSERT INTO object_links VALUES ('link', 'live', 'deleted', 'related', 'link-time');
         INSERT INTO sync_pending_objects VALUES (
             'pending',
             '{"type":"object",
             "id":"pending",
             "data":{"id":"pending",
             "typeId":"legacy",
             "typeVersion":"0.0.0-legacy",
             "title":"Pending",
             "contentJson":{},
             "propsJson":{},
             "createdAt":"created",
             "updatedAt":"updated"},
             "hlc":"pending-hlc"}',
             'legacy',
             'pending-time'
         );"#,
    ))
    .unwrap();
    conn
}

fn has_table(conn: &Connection, name: &str) -> bool {
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name=?1)",
        params![name],
        |row| row.get::<_, i64>(0),
    )
    .unwrap()
        != 0
}

pub(super) fn version(type_id: &str, version: &str, schema: &str) -> TypeVersion {
    TypeVersion {
        type_id: type_id.into(),
        version: version.into(),
        schema_json: schema.into(),
        ui_schema_json: "{}".into(),
        content_contract_json: "{}".into(),
        relations_json: "[]".into(),
        sync_policy_json: "{}".into(),
        schema_hash: String::new(),
        created_at: "now".into(),
    }
}

#[test]
fn migration_is_lossless_and_repeated_init_is_idempotent() {
    let conn = legacy_db();
    crate::open::init_schema(&conn).unwrap();
    let snapshot: (i64, i64, i64, String, String) = conn
        .query_row(
            "SELECT (SELECT count(*) FROM objects), (SELECT count(*) FROM object_links),
                    (SELECT count(*) FROM sync_pending_objects),
                    (SELECT updated_at FROM object_types WHERE id='legacy'),
                    (SELECT deleted_at FROM objects WHERE id='deleted')",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        )
        .unwrap();
    let hash: String = conn
        .query_row(
            "SELECT schema_hash FROM object_type_versions WHERE type_id='legacy'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    crate::open::init_schema(&conn).unwrap();
    assert_eq!(
        snapshot,
        conn.query_row(
            "SELECT (SELECT count(*) FROM objects), (SELECT count(*) FROM object_links),
                (SELECT count(*) FROM sync_pending_objects),
                (SELECT updated_at FROM object_types WHERE id='legacy'),
                (SELECT deleted_at FROM objects WHERE id='deleted')",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
        )
        .unwrap()
    );
    assert_eq!(
        hash,
        conn.query_row(
            "SELECT schema_hash FROM object_type_versions WHERE type_id='legacy'",
            [],
            |r| r.get::<_, String>(0)
        )
        .unwrap()
    );
    assert_eq!(
        conn.query_row(
            "SELECT type_version FROM objects WHERE id='live'",
            [],
            |r| r.get::<_, String>(0)
        )
        .unwrap(),
        "0.0.0-legacy"
    );
}

#[test]
fn builtin_startup_does_not_rewrite_existing_definition_or_timestamp() {
    let conn = Connection::open_in_memory().unwrap();
    crate::open::init_schema(&conn).unwrap();
    conn.execute(
        concat!(
            "UPDATE object_types SET name='user-owned', schema_json='{\"custom\":true}', ",
            "updated_at='kept' WHERE id='core.note'"
        ),
        [],
    )
    .unwrap();
    conn.execute(
        concat!(
            "UPDATE object_type_versions SET schema_json='{\"custom\":true}', ",
            "schema_hash='kept-hash', created_at='kept-created' WHERE ",
            "type_id='core.note' AND version='0.2.0'"
        ),
        [],
    )
    .unwrap();
    crate::open::init_schema_prerequisites(&conn).unwrap();
    assert_eq!(
        conn.query_row(
            "SELECT name FROM object_types WHERE id='core.note'",
            [],
            |r| r.get::<_, String>(0)
        )
        .unwrap(),
        "user-owned"
    );
    assert_eq!(
        conn.query_row(
            "SELECT updated_at FROM object_types WHERE id='core.note'",
            [],
            |r| r.get::<_, String>(0)
        )
        .unwrap(),
        "kept"
    );
    assert_eq!(
        conn.query_row(
            "SELECT schema_hash FROM object_type_versions WHERE type_id='core.note' AND
             version='0.2.0'",
            [],
            |r| r.get::<_, String>(0)
        )
        .unwrap(),
        "kept-hash"
    );
}

#[test]
fn malformed_schema_or_ui_rolls_back_all_phase2_state() {
    for (schema, ui) in [("", "{}"), ("{", "{}"), ("{}", "[")] {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(concat!(
            r#"PRAGMA foreign_keys=ON; CREATE TABLE object_types (id TEXT PRIMARY KEY, "#,
            r#"name TEXT NOT NULL, schema_json TEXT NOT NULL, ui_schema_json TEXT NOT NULL,"#,
            r#" created_at TEXT NOT NULL, updated_at TEXT NOT NULL, system_locked INTEGER "#,
            r#"NOT NULL DEFAULT 0); CREATE TABLE objects (id TEXT PRIMARY KEY, type_id "#,
            r#"TEXT NOT NULL, title TEXT NOT NULL, content_json TEXT NOT NULL, props_json "#,
            r#"TEXT NOT NULL, created_at TEXT NOT NULL, updated_at TEXT NOT NULL, "#,
            r#"deleted_at TEXT, FOREIGN KEY(type_id) REFERENCES object_types(id)); INSERT "#,
            r#"INTO object_types VALUES ('bad','Bad', 'SCHEMA', 'UI', 'c','u',0);"#
        ))
        .unwrap();
        conn.execute(
            "UPDATE object_types SET schema_json=?1, ui_schema_json=?2",
            params![schema, ui],
        )
        .unwrap();
        assert!(crate::open::init_schema(&conn).is_err());
        assert!(!has_table(&conn, "object_type_versions"));
        let cols: Vec<String> = conn
            .prepare("PRAGMA table_info(object_types)")
            .unwrap()
            .query_map([], |r| r.get(1))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert!(!cols.iter().any(|c| c == "current_version"));
    }
}

#[test]
fn canonical_hash_sorts_keys_but_preserves_array_order() {
    let a = json!({"b": {"y": 2, "x": 1}, "a": [1, 2]});
    let b = json!({"a": [1, 2], "b": {"x": 1, "y": 2}});
    let c = json!({"a": [2, 1], "b": {"x": 1, "y": 2}});
    assert_eq!(
        canonical_schema_hash(&a, &json!({}), &json!({}), &json!([]), &json!({})).unwrap(),
        canonical_schema_hash(&b, &json!({}), &json!({}), &json!([]), &json!({})).unwrap()
    );
    assert_ne!(
        canonical_schema_hash(&a, &json!({}), &json!({}), &json!([]), &json!({})).unwrap(),
        canonical_schema_hash(&c, &json!({}), &json!({}), &json!([]), &json!({})).unwrap()
    );
}

#[test]
fn immutable_versions_validate_semver_order_and_conflicts() {
    let conn = Connection::open_in_memory().unwrap();
    conn.execute_batch(concat!(
        r#"PRAGMA foreign_keys=ON; CREATE TABLE object_types (id TEXT PRIMARY KEY, "#,
        r#"name TEXT NOT NULL, schema_json TEXT NOT NULL, ui_schema_json TEXT NOT NULL,"#,
        r#" created_at TEXT NOT NULL, updated_at TEXT NOT NULL, system_locked INTEGER "#,
        r#"NOT NULL DEFAULT 0); CREATE TABLE object_type_versions (type_id TEXT NOT "#,
        r#"NULL, version TEXT NOT NULL, schema_json TEXT NOT NULL, ui_schema_json TEXT "#,
        r#"NOT NULL DEFAULT '{}', content_contract_json TEXT NOT NULL DEFAULT '{}', "#,
        r#"relations_json TEXT NOT NULL DEFAULT '[]', sync_policy_json TEXT NOT NULL "#,
        r#"DEFAULT '{}', schema_hash TEXT NOT NULL, created_at TEXT NOT NULL, PRIMARY "#,
        r#"KEY(type_id,version), FOREIGN KEY(type_id) REFERENCES object_types(id)); "#,
        r#"INSERT INTO object_types VALUES ('t','T','{}','{}','c','u',0);"#
    ))
    .unwrap();
    for v in ["1.0.0", "1.0.0+build.1", "0.2.0"] {
        insert_type_version(&conn, &version("t", v, "{}"), "now").unwrap();
    }
    assert!(insert_type_version(&conn, &version("t", "1.0", "{}"), "now").is_err());
    assert!(insert_type_version(&conn, &version("t", "0.0.0-legacy", "{}"), "now").is_err());
    assert!(insert_type_version(&conn, &version("t", "1.0.0", "{\"x\":1}"), "now").is_err());
    let versions = list_type_versions(&conn, "t").unwrap();
    assert_eq!(
        versions
            .iter()
            .map(|v| v.version.as_str())
            .collect::<Vec<_>>(),
        vec!["0.2.0", "1.0.0", "1.0.0+build.1"]
    );
}

#[test]
fn aliases_and_pointer_status_base_invariants_are_atomic() {
    let conn = Connection::open_in_memory().unwrap();
    conn.execute_batch(concat!(
        r#"PRAGMA foreign_keys=ON; CREATE TABLE object_types (id TEXT PRIMARY KEY, "#,
        r#"name TEXT NOT NULL, schema_json TEXT NOT NULL, ui_schema_json TEXT NOT NULL,"#,
        r#" created_at TEXT NOT NULL, updated_at TEXT NOT NULL, system_locked INTEGER "#,
        r#"NOT NULL DEFAULT 0, owner_kind TEXT NOT NULL DEFAULT 'system', owner_id "#,
        r#"TEXT, current_version TEXT NOT NULL DEFAULT '0.0.0-legacy', status TEXT NOT "#,
        r#"NULL DEFAULT 'active', base_type_id TEXT); CREATE TABLE "#,
        r#"object_type_versions (type_id TEXT NOT NULL, version TEXT NOT NULL, "#,
        r#"schema_json TEXT NOT NULL, ui_schema_json TEXT NOT NULL DEFAULT '{}', "#,
        r#"content_contract_json TEXT NOT NULL DEFAULT '{}', relations_json TEXT NOT "#,
        r#"NULL DEFAULT '[]', sync_policy_json TEXT NOT NULL DEFAULT '{}', schema_hash "#,
        r#"TEXT NOT NULL, created_at TEXT NOT NULL, PRIMARY KEY(type_id,version), "#,
        r#"FOREIGN KEY(type_id) REFERENCES object_types(id)); CREATE TABLE "#,
        r#"object_type_aliases (alias TEXT PRIMARY KEY, canonical_type_id TEXT NOT "#,
        r#"NULL, created_at TEXT NOT NULL, FOREIGN KEY(canonical_type_id) REFERENCES "#,
        r#"object_types(id)); INSERT INTO object_types VALUES ('a','A','{}','{}','c',"#,
        r#"'u',0,'system',NULL,'1.0.0','active',NULL); INSERT INTO object_types VALUES "#,
        r#"('b','B','{}','{}','c','u',0,'system',NULL,'1.0.0','active',NULL);"#
    ))
    .unwrap();
    insert_type_version(&conn, &version("a", "1.0.0", "{}"), "now").unwrap();
    insert_type_version(&conn, &version("b", "1.0.0", "{}"), "now").unwrap();
    register_alias(
        &conn,
        &AliasRecord {
            alias: "old-a".into(),
            canonical_type_id: "a".into(),
            created_at: "now".into(),
        },
    )
    .unwrap();
    register_alias(
        &conn,
        &AliasRecord {
            alias: "old-a".into(),
            canonical_type_id: "a".into(),
            created_at: "later".into(),
        },
    )
    .unwrap();
    assert_eq!(resolve_alias(&conn, "old-a").unwrap().as_deref(), Some("a"));
    assert!(register_alias(
        &conn,
        &AliasRecord {
            alias: "old-a".into(),
            canonical_type_id: "b".into(),
            created_at: "now".into()
        }
    )
    .is_err());
    assert!(register_alias(
        &conn,
        &AliasRecord {
            alias: "a".into(),
            canonical_type_id: "a".into(),
            created_at: "now".into()
        }
    )
    .is_err());
    assert!(set_current_version(&conn, "a", "missing").is_err());
    assert!(set_status(&conn, "a", "invalid").is_err());
    assert!(set_base_type(&conn, "a", Some("a")).is_err());
    set_base_type(&conn, "a", Some("b")).unwrap();
    assert!(set_base_type(&conn, "b", Some("a")).is_err());
    set_current_version(&conn, "a", "1.0.0").unwrap();
}
