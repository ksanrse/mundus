//! End-to-end ingress compatibility tests.
//!
//! The legacy soft-delete exception is ingress-only and note-only: it lives
//! in `sync_entities::canonical_apply`, gated on a well-formed `deletedAt`
//! marker and the known legacy prop fields. Local writes
//! (`object_write::prepare_object`) and every other type keep the strict
//! validation. The time-entry allowlist (`extensions = {}`) is orthogonal and
//! covered by the first two tests.

use domain::sync_storage::InboundApplyOutcome;
use domain::types::{MundusCoreObjectWrite, SyncEntity};
use rusqlite::Connection;
use serde_json::{json, Map, Value};

fn connection() -> Connection {
    let connection = Connection::open_in_memory().expect("database opens");
    crate::open::init_schema(&connection).expect("schema initializes");
    connection
}

fn object_entity(id: &str, data: Value, deleted: Option<bool>) -> SyncEntity {
    let data = data.as_object().cloned().expect("entity data is an object");
    SyncEntity {
        entity_type: "object".into(),
        id: id.into(),
        data: Map::from_iter(data),
        hlc: "2026-01-02T00:00:00.000Z-0000000000@device-b".into(),
        deleted,
        origin_device_id: None,
        origin_seq: None,
    }
}

fn time_entry_data(props: Value, deleted_at: Value) -> Value {
    json!({
        "typeId": "core.time-entry",
        "typeVersion": "0.1.0",
        "title": "Time entry",
        "contentJson": {"type": "doc", "content": [{"type": "paragraph"}]},
        "propsJson": props,
        "createdAt": "2026-01-01T10:00:00.000Z",
        "updatedAt": "2026-01-01T10:00:00.000Z",
        "deletedAt": deleted_at,
    })
}

fn legacy_time_entry_props() -> Value {
    json!({
        "startedAt": "2026-01-01T10:00:00.000Z",
        "endedAt": null,
        "billable": false,
        "source": "manual",
        "taskTitle": null
    })
}

fn note_data(props: Value, content: Value, deleted_at: Value) -> Value {
    json!({
        "typeId": "core.note",
        "typeVersion": "0.2.0",
        "title": "Note",
        "contentJson": content,
        "propsJson": props,
        "createdAt": "2026-01-01T10:00:00.000Z",
        "updatedAt": "2026-01-02T00:00:00.000Z",
        "deletedAt": deleted_at,
    })
}

fn doc_content() -> Value {
    json!({"type": "doc", "content": [{"type": "paragraph"}]})
}

fn apply(connection: &Connection, entity: &SyncEntity) -> Result<InboundApplyOutcome, String> {
    crate::sync_entities::apply_inbound_entity(connection, entity).map(|(outcome, _)| outcome)
}

#[test]
fn legacy_time_entry_entity_without_extensions_applies_with_the_default() {
    let connection = connection();
    let entity = object_entity(
        "te-1",
        time_entry_data(legacy_time_entry_props(), Value::Null),
        None,
    );
    let outcome = apply(&connection, &entity).expect("entity applies");
    assert_eq!(outcome, InboundApplyOutcome::Applied);

    let stored = crate::objects::get_object(&connection, "te-1")
        .expect("row reads")
        .expect("time-entry row persists");
    assert_eq!(stored.props_json["extensions"], json!({}));
    assert_eq!(
        stored.props_json["startedAt"],
        json!("2026-01-01T10:00:00.000Z")
    );
    assert_eq!(stored.deleted_at, None);
}

#[test]
fn time_entry_entity_with_extensions_keeps_present_values() {
    let connection = connection();
    let mut props = legacy_time_entry_props();
    props["extensions"] = json!({"kept": true});
    props["source"] = json!("pomodoro");
    let entity = object_entity("te-2", time_entry_data(props.clone(), Value::Null), None);
    let outcome = apply(&connection, &entity).expect("entity applies");
    assert_eq!(outcome, InboundApplyOutcome::Applied);

    let stored = crate::objects::get_object(&connection, "te-2")
        .expect("row reads")
        .expect("time-entry row persists");
    assert_eq!(
        stored.props_json, props,
        "present values, including nulls, are never overwritten"
    );
}

#[test]
fn a_new_time_entry_entity_with_a_wrong_field_type_is_still_rejected() {
    let connection = connection();
    let mut props = legacy_time_entry_props();
    props["extensions"] = json!({});
    props["billable"] = json!("yes");
    let entity = object_entity("te-3", time_entry_data(props, Value::Null), None);
    let error = apply(&connection, &entity).expect_err("a wrong field type is rejected");
    assert!(
        error.contains("canonical_field:/billable"),
        "unexpected error: {error}"
    );
}

#[test]
fn a_new_note_entity_missing_a_required_field_is_still_rejected() {
    let connection = connection();
    let entity = object_entity(
        "note-2",
        note_data(
            json!({"kind": "note", "voice": null}),
            doc_content(),
            Value::Null,
        ),
        None,
    );
    let error =
        apply(&connection, &entity).expect_err("a live note without description is rejected");
    assert!(
        error.contains("canonical_field:/description"),
        "unexpected error: {error}"
    );
    assert!(crate::objects::get_object(&connection, "note-2")
        .expect("row reads")
        .is_none());
}

#[test]
fn legacy_deleted_note_applies_with_soft_delete_semantics_preserved() {
    let connection = connection();
    let entity = object_entity(
        "note-1",
        note_data(
            json!({"kind": "note", "voice": null, "mobilePlainText": "old body"}),
            doc_content(),
            json!("2026-01-02T00:00:00.000Z"),
        ),
        None,
    );
    let outcome = apply(&connection, &entity).expect("legacy delete applies");
    assert_eq!(outcome, InboundApplyOutcome::Applied);

    let stored = crate::objects::get_object(&connection, "note-1")
        .expect("row reads")
        .expect("deleted note row persists with its data");
    assert_eq!(
        stored.deleted_at.as_deref(),
        Some("2026-01-02T00:00:00.000Z"),
        "the deletion marker is preserved"
    );
    assert_eq!(
        stored.props_json["mobilePlainText"],
        json!("old body"),
        "the legacy payload data is preserved"
    );
    let sync_deleted: i64 = connection
        .query_row(
            "SELECT deleted FROM object_sync_versions WHERE object_id = 'note-1'",
            [],
            |row| row.get(0),
        )
        .expect("sync version reads");
    assert_eq!(
        sync_deleted, 0,
        "soft-delete semantics: sync version stays deleted=0"
    );
    let tombstones: i64 = connection
        .query_row(
            "SELECT COUNT(*) FROM sync_tombstones WHERE id = 'note-1'",
            [],
            |row| row.get(0),
        )
        .expect("tombstone count reads");
    assert_eq!(
        tombstones, 0,
        "soft-delete semantics: no tombstone is written"
    );
}

#[test]
fn legacy_note_with_untitled_title_applies() {
    let connection = connection();
    let entity = object_entity(
        "note-3",
        note_data(
            json!({"kind": "note", "voice": null, "description": null, "__untitledTitle": "T"}),
            doc_content(),
            json!("2026-01-02T00:00:00.000Z"),
        ),
        None,
    );
    let outcome = apply(&connection, &entity).expect("legacy form applies");
    assert_eq!(outcome, InboundApplyOutcome::Applied);
}

#[test]
fn legacy_note_without_description_with_mobile_plain_text_applies() {
    let connection = connection();
    let entity = object_entity(
        "note-4",
        note_data(
            json!({"kind": "note", "voice": null, "mobilePlainText": "body"}),
            doc_content(),
            json!("2026-01-02T00:00:00.000Z"),
        ),
        None,
    );
    let outcome = apply(&connection, &entity).expect("legacy form applies");
    assert_eq!(outcome, InboundApplyOutcome::Applied);
}

#[test]
fn legacy_note_with_source_and_mobile_type_applies() {
    let connection = connection();
    let entity = object_entity(
        "note-5",
        note_data(
            json!({
                "kind": "note",
                "voice": null,
                "description": "text",
                "source": "mobile",
                "mobileType": "note"
            }),
            doc_content(),
            json!("2026-01-02T00:00:00.000Z"),
        ),
        None,
    );
    let outcome = apply(&connection, &entity).expect("legacy form applies");
    assert_eq!(outcome, InboundApplyOutcome::Applied);
}

#[test]
fn legacy_note_with_a_legacy_content_root_type_applies() {
    let connection = connection();
    let entity = object_entity(
        "note-6",
        note_data(
            json!({"kind": "note", "voice": null, "description": null}),
            json!({"type": "text", "content": []}),
            json!("2026-01-02T00:00:00.000Z"),
        ),
        None,
    );
    let outcome = apply(&connection, &entity).expect("legacy content form applies");
    assert_eq!(outcome, InboundApplyOutcome::Applied);
    let stored = crate::objects::get_object(&connection, "note-6")
        .expect("row reads")
        .expect("row persists");
    assert_eq!(
        stored.content_json["type"],
        json!("text"),
        "content is preserved"
    );
}

#[test]
fn a_malformed_deleted_at_marker_grants_no_exception() {
    let connection = connection();
    let entity = object_entity(
        "note-7",
        note_data(
            json!({"kind": "note", "voice": null, "mobilePlainText": "body"}),
            doc_content(),
            json!("not-a-date"),
        ),
        None,
    );
    let error = apply(&connection, &entity).expect_err("a broken marker keeps strict validation");
    assert!(
        error.contains("canonical_field"),
        "unexpected error: {error}"
    );
    assert!(crate::objects::get_object(&connection, "note-7")
        .expect("row reads")
        .is_none());
}

#[test]
fn a_note_with_an_unknown_prop_field_gets_no_exception() {
    let connection = connection();
    let entity = object_entity(
        "note-8",
        note_data(
            json!({
                "kind": "note",
                "voice": null,
                "description": null,
                "unknownField": true
            }),
            doc_content(),
            json!("2026-01-02T00:00:00.000Z"),
        ),
        None,
    );
    let error = apply(&connection, &entity).expect_err("unknown fields keep strict validation");
    assert!(
        error.contains("canonical_field:/unknownField"),
        "unexpected error: {error}"
    );
}

#[test]
fn another_type_with_deleted_at_gets_no_exception() {
    let connection = connection();
    let mut props = legacy_time_entry_props();
    props
        .as_object_mut()
        .expect("props object")
        .remove("startedAt");
    let entity = object_entity(
        "te-4",
        time_entry_data(props, json!("2026-01-02T00:00:00.000Z")),
        None,
    );
    let error = apply(&connection, &entity).expect_err("other types keep strict validation");
    assert!(
        error.contains("canonical_field:/startedAt"),
        "unexpected error: {error}"
    );
    assert!(crate::objects::get_object(&connection, "te-4")
        .expect("row reads")
        .is_none());
}

#[test]
fn a_local_write_with_deleted_at_and_invalid_props_is_still_rejected() {
    let connection = connection();
    let write = MundusCoreObjectWrite {
        id: "note-local".into(),
        type_id: "core.note".into(),
        type_version: Some("0.2.0".into()),
        title: "Local note".into(),
        content_json: doc_content(),
        props_json: json!({"kind": "note", "voice": null, "mobilePlainText": "body"}),
        created_at: "2026-01-01T10:00:00.000Z".into(),
        updated_at: "2026-01-02T00:00:00.000Z".into(),
        deleted_at: Some("2026-01-02T00:00:00.000Z".into()),
    };
    let error = crate::object_write::prepare_object(&connection, write)
        .expect_err("the local write path keeps strict validation");
    assert!(
        error.to_string().contains("canonical_field"),
        "unexpected error: {error}"
    );
}
