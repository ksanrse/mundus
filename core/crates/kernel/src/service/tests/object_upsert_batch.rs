//! `objects.upsert.batch` — the atomic multi-object write. Each envelope is
//! validated like a single `objects.upsert`; the whole batch shares one
//! Store transaction, so a failure anywhere rolls everything back.

use super::*;

fn note_envelope(id: &str, title: &str) -> ObjectUpsertEnvelope {
    ObjectUpsertEnvelope {
        object: MundusCoreObjectWrite {
            id: id.to_string(),
            type_id: "core.note".to_string(),
            type_version: Some("0.2.0".to_string()),
            title: title.to_string(),
            content_json: json!({"type": "doc", "content": []}),
            props_json: json!({"description": null, "kind": "note", "voice": null}),
            created_at: "2026-10-16T00:00:00.000Z".to_string(),
            updated_at: "2026-10-16T00:00:00.000Z".to_string(),
            deleted_at: None,
        },
        expected_snapshot: None,
        operation_id: None,
        device_id: Some("batch-device".to_string()),
    }
}

fn batch_request(objects: Vec<ObjectUpsertEnvelope>) -> Request {
    Request::UpsertObjectsBatch { objects }
}

#[test]
fn wire_request_decodes_the_single_upsert_envelope_shape() {
    let request_json = concat!(
        r#"{"operation":"objects.upsert.batch","objects":["#,
        r#"{"object":{"id":"wire-note","typeId":"core.note","typeVersion":"0.2.0","#,
        r#""title":"Wire","contentJson":{"type":"doc","content":[]},"#,
        r#""propsJson":{"description":null,"kind":"note","voice":null},"#,
        r#""createdAt":"2026-10-16T00:00:00.000Z","updatedAt":"2026-10-16T00:00:00.000Z","#,
        r#""deletedAt":null},"expectedSnapshot":null,"operationId":"op-1","#,
        r#""device_id":"wire-device"}]}"#,
    );
    let request: Request = serde_json::from_str(request_json).expect("the batch request decodes");
    match request {
        Request::UpsertObjectsBatch { objects } => {
            assert_eq!(objects.len(), 1);
            let envelope = &objects[0];
            assert_eq!(envelope.object.id, "wire-note");
            assert_eq!(envelope.operation_id.as_deref(), Some("op-1"));
            assert_eq!(envelope.device_id.as_deref(), Some("wire-device"));
        }
        other => panic!("expected UpsertObjectsBatch, got {other:?}"),
    }
}

async fn list_all_ids(state: &Arc<ServiceState>) -> Vec<String> {
    let listed = handle_request(state, Request::objects_list_all())
        .await
        .expect("objects.list answers");
    listed
        .as_array()
        .expect("objects.list returns an array")
        .iter()
        .map(|object| object["id"].as_str().expect("id is a string").to_string())
        .collect()
}

#[tokio::test]
async fn batch_applies_every_object_in_one_transaction() {
    let fixture = service_fixture();
    let state = fixture.state.clone();
    let db_path = fixture.db_path();
    initialize_test_database(&state, db_path.to_string_lossy().to_string())
        .await
        .unwrap();

    let response = handle_request(
        &state,
        batch_request(vec![
            note_envelope("batch-note-1", "One"),
            note_envelope("batch-note-2", "Two"),
            note_envelope("batch-note-3", "Three"),
        ]),
    )
    .await
    .expect("the batch applies");
    assert_eq!(response, json!({"ok": true, "applied": 3}));

    let mut ids = list_all_ids(&state).await;
    ids.sort();
    assert_eq!(ids, ["batch-note-1", "batch-note-2", "batch-note-3"]);

    // Every object bumped the sync version inside the same transaction.
    let sync_state = ::store::test_support::SyncPersistenceFixture::inspect(&db_path).unwrap();
    for id in ["batch-note-1", "batch-note-2", "batch-note-3"] {
        assert!(
            sync_state
                .version_vector
                .get(id)
                .is_some_and(|hlc| hlc.ends_with(":batch-device")),
            "{id} should have a local HLC in the version vector",
        );
    }
}

#[tokio::test]
async fn batch_with_one_invalid_envelope_rolls_back_everything() {
    let fixture = service_fixture();
    let state = fixture.state.clone();
    let db_path = fixture.db_path();
    initialize_test_database(&state, db_path.to_string_lossy().to_string())
        .await
        .unwrap();

    let mut invalid = note_envelope("batch-bad", "Bad");
    invalid.object.type_id = "ghost_type".to_string();
    let result = handle_request(
        &state,
        batch_request(vec![
            note_envelope("batch-ok-1", "Ok 1"),
            invalid,
            note_envelope("batch-ok-2", "Ok 2"),
        ]),
    )
    .await;

    let error = result.expect_err("an invalid envelope fails the whole batch");
    assert!(
        error.contains("envelope 1") && error.contains("batch-bad"),
        "the error names the index and id, got: {error}"
    );

    // Nothing from the batch persisted: no object row, no version vector entry.
    for id in ["batch-ok-1", "batch-bad", "batch-ok-2"] {
        let persisted =
            ::store::test_support::ObjectValidationFixture::inspect(&db_path, id).unwrap();
        assert_eq!(
            persisted,
            ::store::test_support::ObjectValidationState {
                object_exists: false,
                version_vector_contains_object: false,
            },
            "{id} must not exist after the rollback",
        );
    }
    assert!(list_all_ids(&state).await.is_empty());
}

#[tokio::test]
async fn empty_batch_is_a_no_op_success() {
    let fixture = service_fixture();
    let state = fixture.state.clone();
    initialize_test_database(&state, fixture.db_path().to_string_lossy().to_string())
        .await
        .unwrap();

    let response = handle_request(&state, batch_request(Vec::new()))
        .await
        .expect("an empty batch is ok");
    assert_eq!(response, json!({"ok": true, "applied": 0}));
    assert!(list_all_ids(&state).await.is_empty());
}

#[tokio::test]
async fn duplicate_id_inside_the_batch_applies_sequentially_last_wins() {
    let fixture = service_fixture();
    let state = fixture.state.clone();
    initialize_test_database(&state, fixture.db_path().to_string_lossy().to_string())
        .await
        .unwrap();

    let response = handle_request(
        &state,
        batch_request(vec![
            note_envelope("batch-dup", "First"),
            note_envelope("batch-dup", "Second"),
        ]),
    )
    .await
    .expect("the batch applies");
    assert_eq!(response, json!({"ok": true, "applied": 2}));

    let object = handle_request(
        &state,
        Request::GetObject {
            id: "batch-dup".to_string(),
        },
    )
    .await
    .expect("the object exists");
    assert_eq!(object["title"], "Second");
    assert_eq!(list_all_ids(&state).await, ["batch-dup"]);
}

#[tokio::test]
async fn batch_result_matches_n_single_upserts() {
    let batch_fixture = service_fixture();
    let batch_state = batch_fixture.state.clone();
    initialize_test_database(
        &batch_state,
        batch_fixture.db_path().to_string_lossy().to_string(),
    )
    .await
    .unwrap();
    let single_fixture = service_fixture();
    let single_state = single_fixture.state.clone();
    initialize_test_database(
        &single_state,
        single_fixture.db_path().to_string_lossy().to_string(),
    )
    .await
    .unwrap();

    let writes = [
        ("cmp-note-1", "One"),
        ("cmp-note-2", "Two"),
        ("cmp-note-3", "Three"),
    ];
    let envelopes = writes
        .iter()
        .map(|(id, title)| note_envelope(id, title))
        .collect::<Vec<_>>();
    handle_request(&batch_state, batch_request(envelopes))
        .await
        .expect("the batch applies");
    for (id, title) in writes {
        handle_request(
            &single_state,
            Request::UpsertObject {
                object: note_envelope(id, title).object,
                expected_snapshot: None,
                operation_id: None,
                device_id: Some("batch-device".to_string()),
            },
        )
        .await
        .expect("the single upsert applies");
    }

    // Same final store state: identical objects, identical version vector keys.
    let batch_listed = handle_request(&batch_state, Request::objects_list_all())
        .await
        .expect("batch store lists");
    let single_listed = handle_request(&single_state, Request::objects_list_all())
        .await
        .expect("single store lists");
    assert_eq!(batch_listed, single_listed);

    let batch_sync =
        ::store::test_support::SyncPersistenceFixture::inspect(&batch_fixture.db_path()).unwrap();
    let single_sync =
        ::store::test_support::SyncPersistenceFixture::inspect(&single_fixture.db_path()).unwrap();
    let batch_keys = batch_sync
        .version_vector
        .keys()
        .collect::<std::collections::BTreeSet<_>>();
    let single_keys = single_sync
        .version_vector
        .keys()
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(batch_keys, single_keys);
}
