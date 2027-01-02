// Test assertions: a failed setup step should fail the test.
#![allow(clippy::unwrap_used)]

use domain::types::{MundusCoreObject, ObjectType};
use rusqlite::Connection;
use serde_json::json;

use crate::objects::{delete_object, search_objects, upsert_object_compat};

fn open(dir: &tempfile::TempDir) -> Connection {
    let path = dir.path().join("ark.db");
    let conn = crate::open::open_db(path.to_str().unwrap()).unwrap();
    crate::open::init_schema(&conn).unwrap();
    conn
}

fn note(id: &str, title: &str) -> MundusCoreObject {
    MundusCoreObject {
        id: id.into(),
        type_id: "plain".into(),
        type_version: "0.0.0-legacy".into(),
        title: title.into(),
        content_json: json!({}),
        props_json: json!({}),
        created_at: "2026-01-01T00:00:00Z".into(),
        updated_at: "2026-01-01T00:00:00Z".into(),
        deleted_at: None,
    }
}

fn database(dir: &tempfile::TempDir) -> Connection {
    let conn = open(dir);
    let plain = ObjectType {
        id: "plain".into(),
        name: "Plain".into(),
        schema_json: "{}".into(),
        ui_schema_json: "{}".into(),
        created_at: "2026-01-01T00:00:00Z".into(),
        updated_at: "2026-01-01T00:00:00Z".into(),
        system_locked: false,
    };
    crate::type_registry::upsert_object_type(&conn, &plain).unwrap();
    conn
}

fn found(conn: &Connection, word: &str) -> Vec<String> {
    let mut ids: Vec<_> = search_objects(conn, word)
        .unwrap()
        .into_iter()
        .map(|result| result.entry_id)
        .collect();
    ids.sort();
    ids
}

#[test]
fn changed_trashed_and_deleted_objects_leave_search_and_stay_out_after_reopening() {
    let dir = tempfile::tempdir().unwrap();
    let conn = database(&dir);
    for (id, title) in [
        ("changed", "quasar"),
        ("trashed", "pulsar"),
        ("gone", "nova"),
    ] {
        upsert_object_compat(&conn, &note(id, title)).unwrap();
    }
    upsert_object_compat(&conn, &note("changed", "nebula")).unwrap();
    let mut trashed = note("trashed", "pulsar");
    trashed.deleted_at = Some("2026-01-02T00:00:00Z".into());
    upsert_object_compat(&conn, &trashed).unwrap();
    delete_object(&conn, "gone").unwrap();
    drop(conn);

    let conn = open(&dir);
    assert_eq!(found(&conn, "nebula"), ["changed"]);
    for word in ["quasar", "pulsar", "nova"] {
        assert!(found(&conn, word).is_empty(), "{word}");
    }
}

#[test]
fn a_current_index_is_not_written_again() {
    let dir = tempfile::tempdir().unwrap();
    let conn = database(&dir);
    upsert_object_compat(&conn, &note("a", "quasar")).unwrap();
    upsert_object_compat(&conn, &note("b", "pulsar")).unwrap();
    let before = conn.total_changes();
    super::refresh_object_search_index(&conn).unwrap();
    assert_eq!(conn.total_changes(), before);
}

/// Each statement leaves what an older Engine, older rules of text extraction
/// or an unfinished rebuild could leave.
#[test]
fn an_index_that_differs_from_the_objects_is_repaired_on_opening() {
    for damage in [
        "DELETE FROM object_search_fts",
        "DELETE FROM object_search_fts WHERE title = 'quasar'",
        "UPDATE object_search_fts SET title = 'stale' WHERE title = 'quasar'",
        "UPDATE object_search_fts SET body = 'stale' WHERE title = 'quasar'",
        "INSERT INTO object_search_fts (object_id, title, body, props) \
         VALUES ('a', 'stale', '', '')",
        "INSERT INTO object_search_fts (object_id, title, body, props) \
         VALUES ('removed', 'stale', '', '')",
        "DELETE FROM object_search_fts WHERE title = 'quasar'; \
         INSERT INTO object_search_fts (object_id, title, body, props) \
         VALUES ('a', 'quasar', '', '')",
    ] {
        let dir = tempfile::tempdir().unwrap();
        let conn = database(&dir);
        upsert_object_compat(&conn, &note("a", "quasar")).unwrap();
        upsert_object_compat(&conn, &note("b", "pulsar")).unwrap();
        conn.execute_batch(damage).unwrap();
        drop(conn);

        let conn = open(&dir);
        assert_eq!(found(&conn, "quasar"), ["a"], "{damage}");
        assert_eq!(found(&conn, "pulsar"), ["b"], "{damage}");
        assert!(found(&conn, "stale").is_empty(), "{damage}");
        // The repaired rows are the ones later writes replace.
        upsert_object_compat(&conn, &note("a", "nebula")).unwrap();
        assert!(found(&conn, "quasar").is_empty(), "{damage}");
    }
}

#[test]
fn a_damaged_index_is_built_again_instead_of_refusing_the_database() {
    let dir = tempfile::tempdir().unwrap();
    let conn = database(&dir);
    upsert_object_compat(&conn, &note("a", "quasar")).unwrap();
    conn.execute_batch("DELETE FROM object_search_fts_data WHERE id > 10")
        .unwrap();
    crate::open::check_integrity(&conn).unwrap_err();
    drop(conn);

    let conn = open(&dir);
    assert_eq!(found(&conn, "quasar"), ["a"]);
    crate::open::check_integrity(&conn).unwrap();
}

#[test]
fn health_telemetry_content_json_is_excluded_from_fts_body() {
    let dir = tempfile::tempdir().unwrap();
    let conn = open(&dir);
    let sleep_type = ObjectType {
        id: "core.sleep".into(),
        name: "Сон".into(),
        schema_json: "{}".into(),
        ui_schema_json: "{}".into(),
        created_at: "2026-01-01T00:00:00Z".into(),
        updated_at: "2026-01-01T00:00:00Z".into(),
        system_locked: false,
    };
    crate::type_registry::upsert_object_type(&conn, &sleep_type).unwrap();
    let sleep = MundusCoreObject {
        id: "sleep-1".into(),
        type_id: "core.sleep".into(),
        type_version: "0.1.0".into(),
        title: "Sleep 2026-12-25".into(),
        content_json: json!({
            "stages": [{
                "stage": "noisyphase",
                "startedAt": "2026-12-24T22:00:00.000Z",
                "endedAt": "2026-12-24T23:00:00.000Z"
            }]
        }),
        props_json: json!({ "source": "huawei-health", "startedAt": "2026-12-24T22:00:00.000Z" }),
        created_at: "2026-12-24T22:00:00.000Z".into(),
        updated_at: "2026-12-24T22:00:00.000Z".into(),
        deleted_at: None,
    };
    upsert_object_compat(&conn, &sleep).unwrap();
    assert_eq!(found(&conn, "Sleep"), ["sleep-1"]);
    assert!(found(&conn, "noisyphase").is_empty());
}
