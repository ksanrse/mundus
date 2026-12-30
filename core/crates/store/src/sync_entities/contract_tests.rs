#![allow(clippy::unwrap_used)]

use domain::sync_storage::InboundApplyOutcome;
use domain::types::{MundusCoreObject, SyncEntity, VersionVector};
use rusqlite::Connection;
use serde_json::json;

fn setup_db() -> Connection {
    let connection = Connection::open_in_memory().unwrap();
    crate::open::init_schema(&connection).unwrap();
    connection
}

fn seed_object(connection: &Connection, id: &str, type_id: &str, title: &str, hlc: &str) {
    let object = MundusCoreObject {
        id: id.to_owned(),
        type_id: type_id.to_owned(),
        type_version: domain::r#type::definitions::current_canonical_version(type_id)
            .unwrap()
            .unwrap(),
        title: title.to_owned(),
        content_json: json!({}),
        props_json: json!({}),
        created_at: "2026-10-15T00:00:00.000Z".to_owned(),
        updated_at: "2026-10-15T00:00:00.000Z".to_owned(),
        deleted_at: None,
    };
    crate::objects::upsert_object_compat(connection, &object).unwrap();
    crate::sync_versions::record_remote_object_revision(connection, id, hlc, false).unwrap();
}

#[test]
fn initial_sync_snapshot_omits_tasks_owned_by_the_merge_journal() {
    let connection = setup_db();
    seed_object(
        &connection,
        "snapshot-merge-task",
        "core.task",
        "Must use the task merge journal",
        "2026-10-15T00:00:00.000Z:000011:source-device",
    );
    seed_object(
        &connection,
        "snapshot-note",
        "core.note",
        "Still uses the ordinary feed",
        "2026-10-15T00:00:00.000Z:000012:source-device",
    );
    let vector = VersionVector::default();

    let before =
        crate::sync_entities::collect_entities_page(&connection, &vector, "device", 0, 16).unwrap();
    assert!(before
        .iter()
        .any(|entity| entity.id == "snapshot-merge-task"));
    assert!(before.iter().any(|entity| entity.id == "snapshot-note"));

    connection
        .execute(
            "INSERT INTO task_merge_bootstraps(
                 bootstrap_id, object_id, bootstrap_json, payload_sha256
             ) VALUES ('00000000000000000000000000000001', ?1, '{}', 'digest')",
            ["snapshot-merge-task"],
        )
        .unwrap();
    connection
        .execute(
            "INSERT INTO sync_tombstones(id, entity_type, hlc, deleted_at, type_id)
             VALUES (?1, 'object', 'r2', '2026-10-15T00:00:01Z', 'core.task')",
            ["snapshot-merge-task"],
        )
        .unwrap();

    let after =
        crate::sync_entities::collect_entities_page(&connection, &vector, "device", 0, 16).unwrap();
    assert!(after
        .iter()
        .all(|entity| entity.id != "snapshot-merge-task"));
    assert!(after.iter().any(|entity| entity.id == "snapshot-note"));
}

#[test]
fn initial_sync_snapshot_fails_when_merge_mode_cannot_be_checked() {
    let connection = setup_db();
    connection
        .execute_batch("DROP TABLE task_merge_bootstraps")
        .unwrap();

    let error = crate::sync_entities::collect_entities_page(
        &connection,
        &VersionVector::default(),
        "device",
        0,
        16,
    )
    .unwrap_err();
    assert!(error.contains("task_merge_bootstraps"));
}

/// A snapshot labels an object with its own revision. Labelling it with the
/// peer's known revision makes the peer discard an edit it never saw.
#[test]
fn snapshot_labels_an_edited_object_with_its_own_revision_not_the_peers() {
    let connection = setup_db();
    let peer_known = "2026-10-15T00:00:00.000Z:000001:source-device";
    let edited = "2026-10-15T00:00:00.000Z:000007:source-device";
    seed_object(
        &connection,
        "snapshot-note",
        "core.note",
        "Edited while the peer was away",
        edited,
    );
    let vector = VersionVector::from([("snapshot-note".to_owned(), peer_known.to_owned())]);

    let page =
        crate::sync_entities::collect_entities_page(&connection, &vector, "device", 0, 16).unwrap();

    let note = page
        .iter()
        .find(|entity| entity.id == "snapshot-note")
        .unwrap();
    assert_eq!(note.hlc, edited);
}

#[test]
fn snapshot_labels_a_link_that_arrived_after_the_sender_read_its_vector() {
    let connection = setup_db();
    seed_object(
        &connection,
        "note",
        "core.note",
        "Note",
        "1-000000-device-a",
    );
    let link = SyncEntity {
        entity_type: "object_link".into(),
        id: "link".into(),
        data: serde_json::from_value(json!({
            "sourceObjectId": "note", "targetObjectId": "note",
            "linkType": "related", "createdAt": "2026-09-08T00:00:00Z"
        }))
        .unwrap(),
        hlc: "2026-09-08T00:00:00.000Z:000000:device-a".into(),
        deleted: None,
        origin_device_id: None,
        origin_seq: None,
    };
    crate::sync_entities::apply_inbound_entity(&connection, &link).unwrap();

    let sent = crate::sync_entities::collect_entities(&connection, &VersionVector::new(), "b")
        .unwrap()
        .into_iter()
        .find(|entity| entity.id == "link")
        .unwrap();
    assert_eq!(sent.hlc, link.hlc);
}

fn inbound_object_entity(id: &str, data: serde_json::Value, hlc: &str) -> SyncEntity {
    SyncEntity {
        entity_type: "object".into(),
        id: id.into(),
        data: serde_json::from_value(data).unwrap(),
        hlc: hlc.into(),
        deleted: None,
        origin_device_id: Some("source-device".into()),
        origin_seq: Some(1),
    }
}

#[test]
fn a_stale_copy_of_a_deleted_object_keeps_the_delete_record() {
    let connection = setup_db();
    let version = domain::r#type::definitions::current_canonical_version("core.note")
        .unwrap()
        .unwrap();
    let data = json!({
        "typeId": "core.note", "typeVersion": version, "title": "Note",
        "contentJson": {"type": "doc", "content": []},
        "propsJson": {"description": null, "kind": "note", "voice": null},
        "createdAt": "2026-09-08T00:00:00.000Z",
        "updatedAt": "2026-09-08T00:00:00.000Z",
        "deletedAt": null
    });
    let created = inbound_object_entity("gone", data.clone(), "2026-09-08T00:00:00.000Z:000001:a");
    let mut deleted = inbound_object_entity("gone", data, "2026-09-08T00:00:00.000Z:000002:a");
    deleted.deleted = Some(true);
    for entity in [&created, &deleted] {
        crate::sync_entities::apply_inbound_entity(&connection, entity).unwrap();
    }

    let (outcome, _) = crate::sync_entities::apply_inbound_entity(&connection, &created).unwrap();

    assert_eq!(outcome, InboundApplyOutcome::Stale);
    let tombstones = crate::sync_tombstones::load_all(&connection).unwrap();
    assert_eq!(
        tombstones.len(),
        1,
        "the delete must still reach other devices"
    );
}

#[test]
fn a_peer_still_on_the_previous_release_lands_on_the_live_note_shape() {
    let connection = setup_db();
    let entity = inbound_object_entity(
        "old-note",
        json!({
            "typeId": "core.note",
            "typeVersion": "0.1.0",
            "title": "Spoken note",
            "contentJson": {"type": "doc", "content": []},
            "propsJson": {
                "description": null,
                "extensions": {
                    "entry_kind": "journal",
                    "voice": {"durationMs": 900, "peaks": [0.5], "data": "AAAA"}
                }
            },
            "createdAt": "2026-10-15T00:00:00.000Z",
            "updatedAt": "2026-10-15T00:00:00.000Z",
            "deletedAt": null
        }),
        "2026-10-15T00:00:00.000Z:000021:source-device",
    );

    let (outcome, _) = crate::sync_entities::apply_inbound_entity(&connection, &entity).unwrap();
    assert_eq!(outcome, InboundApplyOutcome::Applied);
    let (version, props): (String, String) = connection
        .query_row(
            "SELECT type_version,props_json FROM objects WHERE id='old-note'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(version, "0.2.0", "the live version, not the wire version");
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&props).unwrap(),
        json!({
            "description": null,
            "kind": "journal",
            "voice": {"durationMs": 900, "peaks": [0.5], "data": "AAAA"}
        })
    );
    let pending: i64 = connection
        .query_row("SELECT COUNT(*) FROM sync_pending_objects", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(
        pending, 0,
        "an old version is migrated, not parked as pending"
    );
}

#[test]
fn a_peer_still_on_the_previous_release_lands_on_the_live_task_version() {
    let connection = setup_db();
    let entity = inbound_object_entity(
        "old-task",
        json!({
            "typeId": "core.task",
            "typeVersion": "0.1.0",
            "title": "Old task",
            "contentJson": {"type": "doc", "content": []},
            "propsJson": {
                "state": {"kind": "open", "at": null},
                "planning": {"kind": "inbox", "period": "any", "date": null},
                "deadline": null,
                "reminders": [],
                "recurrence": null,
                "priority": "none",
                "checklist": [],
                "extensions": {}
            },
            "createdAt": "2026-10-15T00:00:00.000Z",
            "updatedAt": "2026-10-15T00:00:00.000Z",
            "deletedAt": null
        }),
        "2026-10-15T00:00:00.000Z:000022:source-device",
    );

    let (outcome, _) = crate::sync_entities::apply_inbound_entity(&connection, &entity).unwrap();
    assert_eq!(outcome, InboundApplyOutcome::Applied);
    let version: String = connection
        .query_row(
            "SELECT type_version FROM objects WHERE id='old-task'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(version, "0.2.0");
}
