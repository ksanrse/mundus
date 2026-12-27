use super::*;
use ::crdt::CrdtMutation;

#[tokio::test]
async fn crdt_engine_ops_enroll_put_conflicts_resolve_and_emit_events() {
    let fixture = service_fixture();
    let state = fixture.state.clone();
    initialize_test_database(&state, fixture.db_path().to_string_lossy().into_owned())
        .await
        .unwrap();

    handle_request(
        &state,
        Request::UpsertObject {
            object: MundusCoreObjectWrite {
                id: "op-tag-1".into(),
                type_id: "core.tag".into(),
                type_version: Some("0.1.0".into()),
                title: "Op Tag".into(),
                content_json: json!({"type":"doc","content":[]}),
                props_json: json!({"color":"#224466","extensions":{}}),
                created_at: "2026-12-26T00:00:00Z".into(),
                updated_at: "2026-12-26T00:00:00Z".into(),
                deleted_at: None,
            },
            expected_snapshot: None,
            operation_id: None,
            device_id: Some("engine-a".into()),
        },
    )
    .await
    .unwrap();

    let mut events = crate::events::subscribe();

    let enrolled = handle_request(
        &state,
        Request::CrdtEnroll {
            object_id: "op-tag-1".into(),
            type_id: Some("core.tag".into()),
            device_id: Some("engine-a".into()),
        },
    )
    .await
    .unwrap();
    assert_eq!(enrolled["enrolled"], json!(true));

    let put = handle_request(
        &state,
        Request::CrdtPut {
            object_id: "op-tag-1".into(),
            type_id: Some("core.tag".into()),
            mutation: CrdtMutation::SetTitle("Updated Op Tag".into()),
            device_id: Some("engine-a".into()),
        },
    )
    .await
    .unwrap();
    assert_eq!(put["applied"], json!(true));

    let conflicts = handle_request(
        &state,
        Request::CrdtConflicts {
            object_id: "op-tag-1".into(),
            type_id: Some("core.tag".into()),
        },
    )
    .await
    .unwrap();
    assert_eq!(conflicts["canonicalDump"]["title"], json!("Updated Op Tag"));

    let mut saw_put_event = false;
    while let Ok(ev) = events.try_recv() {
        if ev.get("event").and_then(Value::as_str) == Some("objects.changed")
            && ev.get("op").and_then(Value::as_str) == Some("crdt.put")
        {
            saw_put_event = true;
        }
    }
    assert!(saw_put_event, "objects.crdt.put must emit objects.changed");
}
