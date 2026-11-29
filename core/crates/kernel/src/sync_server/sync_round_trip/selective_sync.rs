use super::fixtures::*;
use ::domain::sync_storage::{SyncEntityMutationPort, SyncEntityReadPort};
use kernel::direct_client::new_direct_client;
use kernel::sync_server::{SyncRuntimeStorage, SyncServer};
use kernel::types::{PeerRecord, SyncEntity};
use serde_json::json;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

pub(super) fn selective_object_entity(
    id: &str,
    type_id: &str,
    title: &str,
    counter: u64,
) -> SyncEntity {
    let type_version = ::domain::r#type::definitions::current_canonical_version(type_id)
        .expect("canonical registry loads")
        .expect("the type has a live version");
    SyncEntity {
        entity_type: "object".into(),
        id: id.into(),
        data: serde_json::from_value(json!({
            "typeId": type_id,
            "typeVersion": type_version,
            "title": title,
            "contentJson": {"type":"doc","content":[{"type":"paragraph"}]},
            "propsJson": if type_id == "core.game" {
                json!(
                    {"playStatus":null,
                    "userRating":null,
                    "genres":[],
                    "platforms":[],
                    "released":null,
                    "description":null,
                    "extensions":{"localState":{"path":"C:/device-only"}}})
            } else if type_id == "core.task" {
                json!(
                    {"state":{"kind":"open","at":null},
                    "planning":{"kind":"anytime","period":"any","date":null},
                    "deadline":null,
                    "reminders":[],
                    "priority":"medium",
                    "recurrence":null,
                    "checklist":[],
                    "extensions":{"vendor":{"opaque":true},
                    "localState":{"path":"C:/device-only"}}})
            } else {
                json!({"description":null,"kind":"note","voice":null})
            },
            "createdAt": "2026-09-08T00:00:00Z",
            "updatedAt": "2026-09-08T00:00:00Z",
            "deletedAt": null
        }))
        .unwrap(),
        hlc: format!("2026-09-08T00:00:00.000Z:{counter:06}:device-a"),
        deleted: None,
        origin_device_id: None,
        origin_seq: None,
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn selective_profile_two_db_round_trip_reconnect_and_narrowing_are_non_destructive() {
    let (storage_a, endpoint_a) = make_storage_with_identity("device-a").await;
    let (storage_b, endpoint_b) = make_storage_with_identity("device-b").await;
    pair_storages(
        &storage_a,
        "device-a",
        &endpoint_a,
        &storage_b,
        "device-b",
        &endpoint_b,
    )
    .await;
    let note = selective_object_entity("sync-note", "core.note", "Sync note", 1);
    let task = selective_object_entity("sync-task", "core.task", "Sync task", 2);
    let game = selective_object_entity("sync-game", "core.game", "Sync game", 3);
    for (type_id, name, counter) in [
        ("core.note", "Note", 10),
        ("core.task", "Task", 11),
        ("core.game", "Game", 12),
    ] {
        storage_a
            .apply_entity(&SyncEntity {
                entity_type: "object_type".into(),
                id: type_id.into(),
                data: serde_json::from_value(json!({
                    "name": name,
                    "schemaJson": "{}",
                    "uiSchemaJson": "{}",
                    "createdAt": "2026-09-08T00:00:00Z",
                    "updatedAt": "2026-09-08T00:00:00Z",
                    "systemLocked": false
                }))
                .unwrap(),
                hlc: format!("2026-09-08T00:00:00.000Z:{counter:06}:device-a"),
                deleted: None,
                origin_device_id: None,
                origin_seq: None,
            })
            .await
            .unwrap();
    }
    storage_a.apply_entity(&note).await.unwrap();
    storage_a.apply_entity(&task).await.unwrap();
    storage_a.apply_entity(&game).await.unwrap();
    storage_a
        .apply_entity(&SyncEntity {
            entity_type: "object_link".into(),
            id: "sync-link".into(),
            data: serde_json::from_value(json!({
                "sourceObjectId": "sync-note",
                "targetObjectId": "sync-game",
                "linkType": "related",
                "createdAt": "2026-09-08T00:00:00Z"
            }))
            .unwrap(),
            hlc: "2026-09-08T00:00:00.000Z:000003:device-a".into(),
            deleted: None,
            origin_device_id: None,
            origin_seq: None,
        })
        .await
        .unwrap();
    storage_a
        .apply_entity(&tracked_app_entity("tracked-app-a", "device-a", 3))
        .await
        .unwrap();
    storage_a
        .apply_entity(&usage_session_entity(
            "usage-session-a",
            "tracked-app-a",
            "device-a",
            4,
        ))
        .await
        .unwrap();
    storage_a
        .apply_entity(&usage_event_entity(
            "sync-usage",
            "tracked-app-a",
            "usage-session-a",
            "device-a",
            5,
        ))
        .await
        .unwrap();

    let mut profile = ::domain::selective_sync::SelectiveSyncProfile::default();
    profile.set_rule(
        "type",
        "core.note",
        ::domain::selective_sync::SyncMode::Full,
    );
    profile.set_rule(
        "type",
        "core.task",
        ::domain::selective_sync::SyncMode::Full,
    );
    profile.set_rule(
        "type",
        "core.game",
        ::domain::selective_sync::SyncMode::Metadata,
    );
    profile.set_rule("dataset", "usage", ::domain::selective_sync::SyncMode::None);
    storage_a.set_selective_sync_profile(Some(profile.clone()));
    storage_b.set_selective_sync_profile(Some(profile));

    let server_a = Arc::new(SyncServer::new(
        storage_a.arc() as Arc<dyn SyncRuntimeStorage>
    ));
    let server_b = Arc::new(SyncServer::new(
        storage_b.arc() as Arc<dyn SyncRuntimeStorage>
    ));
    let port_a = pick_port().await;
    let port_b = pick_port().await;
    server_a
        .start_with_addr(
            "space-selective",
            "device-a",
            Some("Alpha"),
            Some(vec![format!("127.0.0.1:{port_a}")]),
            &format!("127.0.0.1:{port_a}"),
        )
        .await
        .unwrap();
    server_b
        .start_with_addr(
            "space-selective",
            "device-b",
            Some("Beta"),
            Some(vec![format!("127.0.0.1:{port_b}")]),
            &format!("127.0.0.1:{port_b}"),
        )
        .await
        .unwrap();

    let peer = PeerRecord {
        device_id: "device-a".into(),
        device_name: "Alpha".into(),
        addresses: vec![format!("127.0.0.1:{port_a}")],
        last_seen: chrono::Utc::now().to_rfc3339(),
        last_address: None,
        platform: None,
        app_version: None,
    };
    let client = Arc::new(new_direct_client(
        storage_b.arc() as Arc<dyn SyncRuntimeStorage>,
        peer.clone(),
        "device-b".into(),
        "Beta".into(),
        "space-selective".into(),
        vec![format!("127.0.0.1:{port_b}")],
        None,
    ));
    client.start();
    let loaded = wait_for_entities(storage_b.as_ref(), |entities| {
        [
            note.id.as_str(),
            task.id.as_str(),
            game.id.as_str(),
            "sync-link",
            "core.note",
            "core.task",
            "core.game",
        ]
        .iter()
        .all(|id| entities.iter().any(|entity| entity.id == *id))
    })
    .await;
    assert!(loaded.iter().any(|entity| entity.id == note.id));
    let task_copy = loaded.iter().find(|entity| entity.id == task.id).unwrap();
    assert!(task_copy.data.contains_key("contentJson"));
    let game_copy = loaded.iter().find(|entity| entity.id == game.id).unwrap();
    assert!(!game_copy.data.contains_key("contentJson"));
    assert!(!loaded.iter().any(|entity| entity.id == "sync-usage"));
    assert!(loaded
        .iter()
        .any(|entity| entity.entity_type == "object_link" && entity.id == "sync-link"));
    let type_pos = loaded
        .iter()
        .position(|entity| entity.entity_type == "object_type" && entity.id == "core.game")
        .expect("selected type definition should be received");
    let object_pos = loaded
        .iter()
        .position(|entity| entity.entity_type == "object" && entity.id == "sync-game")
        .expect("selected object should be received");
    assert!(
        type_pos < object_pos,
        "type definitions must precede objects in transport"
    );

    client.stop_and_join().await;
    storage_a
        .apply_entity(&selective_object_entity(
            "sync-note",
            "core.note",
            "Updated while disconnected",
            7,
        ))
        .await
        .unwrap();
    let reconnect = Arc::new(new_direct_client(
        storage_b.arc() as Arc<dyn SyncRuntimeStorage>,
        peer,
        "device-b".into(),
        "Beta".into(),
        "space-selective".into(),
        vec![format!("127.0.0.1:{port_b}")],
        None,
    ));
    reconnect.start();
    let replayed = wait_for_entities(storage_b.as_ref(), |entities| {
        entities.iter().any(|entity| {
            entity.id == note.id
                && entity.data.get("title").and_then(|value| value.as_str())
                    == Some("Updated while disconnected")
        })
    })
    .await;
    assert_eq!(
        replayed
            .iter()
            .filter(|entity| entity.id == note.id)
            .count(),
        1
    );

    storage_a.set_selective_sync_profile(Some(
        ::domain::selective_sync::SelectiveSyncProfile::default(),
    ));
    server_a.broadcast_live_change(None).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(storage_b
        .load_entities(&HashMap::new())
        .await
        .unwrap()
        .iter()
        .any(|entity| entity.id == "sync-game"));
    storage_a.set_selective_sync_profile(Some(::domain::selective_sync::SelectiveSyncProfile {
        rules: [
            (
                ("type".into(), "core.note".into()),
                ::domain::selective_sync::SelectiveSyncRule {
                    mode: ::domain::selective_sync::SyncMode::Full,
                    filter: ::domain::selective_sync::FilterV1::match_all(),
                },
            ),
            (
                ("type".into(), "core.game".into()),
                ::domain::selective_sync::SelectiveSyncRule {
                    mode: ::domain::selective_sync::SyncMode::Metadata,
                    filter: ::domain::selective_sync::FilterV1::match_all(),
                },
            ),
        ]
        .into_iter()
        .collect(),
    }));
    assert!(storage_a
        .load_entities(&HashMap::new())
        .await
        .unwrap()
        .iter()
        .any(|entity| entity.id == "sync-game"));

    // Deletes use the same live transport and retain type metadata for
    // profile filtering at the receiver.
    let mut deleted_game = selective_object_entity("sync-game", "core.game", "Sync game", 6);
    deleted_game.deleted = Some(true);
    storage_a.apply_entity(&deleted_game).await.unwrap();
    server_a.broadcast_live_change(None).await;
    let tombstones_b = wait_for_entities(storage_b.as_ref(), |entities| {
        entities
            .iter()
            .any(|entity| entity.deleted == Some(true) && entity.id == "sync-game")
    })
    .await;
    let game_tombstone = tombstones_b
        .iter()
        .find(|entity| entity.deleted == Some(true) && entity.id == "sync-game")
        .expect("selected object tombstone should cross the live transport");
    assert_eq!(
        game_tombstone
            .data
            .get("typeId")
            .and_then(|value| value.as_str()),
        Some("core.game")
    );

    reconnect.stop_and_join().await;
    server_a.stop().await;
    server_b.stop().await;
    storage_a.shutdown().await;
    storage_b.shutdown().await;
}
