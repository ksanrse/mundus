use super::*;
use ::domain::sync_storage::TaskMergeDeliveryPort;

const LEGACY_ATLAS_TASK_SCHEMA: &str = concat!(
    r#"{"$schema":"https://json-schema.org/draft/2020-12/schema","#,
    r#""type":"object","properties":{"title":{"type":"string"},"#,
    r#""deadline":{"type":"string"},"priority":{"type":"integer"}}}"#
);

fn legacy_atlas_task(id: &str, title: &str) -> MundusCoreObjectWrite {
    MundusCoreObjectWrite {
        id: id.to_string(),
        type_id: "com.mundus.atlas.task".to_string(),
        type_version: Some("0.1.0".to_string()),
        title: title.to_string(),
        content_json: json!({"type": "doc", "content": []}),
        props_json: json!({"deadline": "2030-05-01", "priority": 2}),
        created_at: "2026-01-01T00:00:00.000Z".to_string(),
        updated_at: "2026-01-01T00:00:00.000Z".to_string(),
        deleted_at: None,
    }
}

async fn register_legacy_atlas_task_type(state: &Arc<ServiceState>) {
    handle_request(
        state,
        Request::TypesRegister {
            type_id: "com.mundus.atlas.task".into(),
            version: "0.1.0".into(),
            schema: serde_json::from_str(LEGACY_ATLAS_TASK_SCHEMA)
                .expect("legacy Atlas schema is JSON"),
            name: Some("Atlas task".into()),
            app_id: Some("com.mundus.atlas".into()),
        },
    )
    .await
    .unwrap();
}

async fn feed_deliveries(
    state: &Arc<ServiceState>,
) -> Vec<::domain::sync_storage::CommittedFeedDelivery> {
    use ::domain::sync_storage::CommittedFeedPort;
    let backend = SqliteStorageBackend::with_db_handle(get_db_handle(state).unwrap());
    let snapshot = backend.committed_feed_snapshot().await.unwrap();
    match backend
        .committed_feed_delivery_page(0, snapshot.high_watermark, 32)
        .await
        .unwrap()
    {
        ::domain::sync_storage::CommittedFeedDeliveryPage::Deliveries(deliveries) => deliveries,
        other => panic!("expected feed deliveries, got {other:?}"),
    }
}

#[tokio::test]
async fn legacy_foreign_task_switches_to_core_task_in_place() {
    let fixture = service_fixture();
    let state = fixture.state.clone();
    initialize_test_database(&state, fixture.db_path().to_string_lossy().into_owned())
        .await
        .unwrap();
    register_legacy_atlas_task_type(&state).await;

    let id = "legacy-atlas-task";
    let project = "legacy-atlas-project";
    for (object_id, title) in [(id, "Old Atlas task"), (project, "Old Atlas project")] {
        handle_request(
            &state,
            Request::UpsertObject {
                object: legacy_atlas_task(object_id, title),
                expected_snapshot: None,
                operation_id: None,
                device_id: Some("legacy-device".into()),
            },
        )
        .await
        .unwrap();
    }
    handle_request(
        &state,
        Request::UpsertObjectLink {
            object_link: ::domain::types::ObjectLink {
                id: "legacy-task-project-link".into(),
                source_object_id: id.into(),
                target_object_id: project.into(),
                link_type: "task.project".into(),
                created_at: "2026-01-01T00:00:00.000Z".into(),
            },
            device_id: Some("legacy-device".into()),
        },
    )
    .await
    .unwrap();

    let legacy_snapshot = object_snapshot(&state, id).await;
    assert_eq!(
        legacy_snapshot.type_id.as_deref(),
        Some("com.mundus.atlas.task")
    );
    assert_eq!(legacy_snapshot.type_version.as_deref(), Some("0.1.0"));
    assert!(
        legacy_snapshot.revision.is_some(),
        "an object of another type is compared by its object revision"
    );

    let mut translated = task(id, "Translated task");
    translated.created_at = "2026-01-01T00:00:00.000Z".to_string();
    translated.props_json["deadline"] = json!("2030-05-01");
    translated.props_json["priority"] = json!("high");
    handle_request(
        &state,
        Request::UpsertObject {
            object: translated,
            expected_snapshot: Some(legacy_snapshot.clone()),
            operation_id: None,
            device_id: Some("switch-device".into()),
        },
    )
    .await
    .unwrap();

    let stored = ::store::test_support::TaskMergeFixture::open(&fixture.db_path())
        .unwrap()
        .inspect(id)
        .unwrap();
    let object = stored
        .object
        .clone()
        .expect("the switched object reads back");
    assert_eq!(object.type_id, "core.task");
    assert_eq!(object.type_version, "0.2.0");
    assert_eq!(object.title, "Translated task");
    assert_eq!(object.props_json["deadline"], json!("2030-05-01"));
    assert_eq!(object.props_json["priority"], json!("high"));
    assert_eq!(object.created_at, "2026-01-01T00:00:00.000Z");
    let bootstrap = stored
        .bootstrap
        .expect("a type switch bootstraps the task history");
    assert_eq!(bootstrap.object.type_id, "core.task");
    assert_eq!(bootstrap.object.type_version, "0.2.0");
    assert_eq!(bootstrap.links.len(), 1);
    assert_eq!(bootstrap.links[0].id, "legacy-task-project-link");
    assert_eq!(stored.link_count, 1);

    let stale = handle_request(
        &state,
        Request::UpsertObject {
            object: task(id, "stale overwrite"),
            expected_snapshot: Some(legacy_snapshot),
            operation_id: None,
            device_id: Some("switch-device".into()),
        },
    )
    .await
    .unwrap_err();
    assert_eq!(stale, "object_conflict:stale_snapshot");

    let deliveries = feed_deliveries(&state).await;
    assert!(
        deliveries
            .iter()
            .all(|delivery| delivery.entry.entity_id != id),
        "a task with merge history travels the merge journal, not the object feed"
    );

    admit_inbound_peer(&state).await;
    let sender = SqliteStorageBackend::with_db_handle(get_db_handle(&state).unwrap());
    let identity = ::domain::sync_policy::default_sync_policy_identity();
    let batch = sender
        .prepare_task_merge_batch("inbound-peer", &identity, 64)
        .await
        .unwrap()
        .expect("the switched task has a merge batch for a peer");

    let receiver = service_fixture();
    initialize_test_database(
        &receiver.state,
        receiver.db_path().to_string_lossy().into_owned(),
    )
    .await
    .unwrap();
    // The receiver already synced the project the legacy task points at; the
    // merge batch only carries the task itself.
    register_legacy_atlas_task_type(&receiver.state).await;
    handle_request(
        &receiver.state,
        Request::UpsertObject {
            object: legacy_atlas_task(project, "Old Atlas project"),
            expected_snapshot: None,
            operation_id: None,
            device_id: Some("receiver-device".into()),
        },
    )
    .await
    .unwrap();
    admit_inbound_peer(&receiver.state).await;
    let target = SqliteStorageBackend::with_db_handle(get_db_handle(&receiver.state).unwrap());
    target
        .apply_task_merge_batch("inbound-peer", "receiver-device", &identity, &batch)
        .await
        .unwrap();
    let remote = handle_request(&receiver.state, Request::GetObject { id: id.into() })
        .await
        .unwrap();
    assert_eq!(remote["typeId"], "core.task");
    assert_eq!(remote["typeVersion"], "0.2.0");
    assert_eq!(remote["title"], "Translated task");
    assert_eq!(remote["propsJson"]["deadline"], json!("2030-05-01"));
    assert_eq!(remote["propsJson"]["priority"], json!("high"));
    assert_eq!(remote["createdAt"], "2026-01-01T00:00:00.000Z");
}
