use super::*;
use crate::db::{
    CommandContext, CrdtConflictSetsQuery, CrdtEnrollCommand, CrdtMutateCommand, DbHandle, DbOwner,
    EnrollPairedDeviceCommand, SqliteStorageBackend,
};
use crate::sync_server::SyncServer;
use ::crdt::CrdtMutation;
use ::domain::sync_storage::AutomergeDeliveryPort;
use ::domain::types::MundusCoreObjectWrite;
use serde_json::json;
use std::time::Duration;
use tokio::net::TcpListener;

pub(super) struct PeerNode {
    pub(super) db: DbHandle,
    owner: DbOwner,
    pub(super) storage: Arc<SqliteStorageBackend>,
    pub(super) secret: ::net::iroh::SecretKey,
    pub(super) device_id: String,
}

impl PeerNode {
    pub(super) async fn shutdown(self) {
        let PeerNode {
            db,
            mut owner,
            storage,
            ..
        } = self;
        drop(storage);
        drop(db);
        owner
            .shutdown(std::time::Instant::now() + Duration::from_secs(5))
            .await
            .expect("peer node db shuts down");
    }
}

pub(super) async fn open_node(path: &std::path::Path, device_id: &str) -> PeerNode {
    let (db, owner) = DbHandle::open(path.to_string_lossy().into_owned())
        .await
        .unwrap();
    let secret = crate::iroh_transport::load_or_generate_secret_key_via_actor(&db)
        .await
        .unwrap();
    let storage = Arc::new(SqliteStorageBackend::with_db_handle(db.clone()));
    storage.set_device_id(device_id).unwrap();
    PeerNode {
        db,
        owner,
        storage,
        secret,
        device_id: device_id.to_owned(),
    }
}

pub(super) async fn pair_nodes(a: &PeerNode, b: &PeerNode) {
    a.db.enroll_paired_device(
        CommandContext::engine(),
        EnrollPairedDeviceCommand::new(
            a.device_id.clone(),
            b.device_id.clone(),
            b.secret.public().to_string(),
        ),
    )
    .await
    .unwrap();
    b.db.enroll_paired_device(
        CommandContext::engine(),
        EnrollPairedDeviceCommand::new(
            b.device_id.clone(),
            a.device_id.clone(),
            a.secret.public().to_string(),
        ),
    )
    .await
    .unwrap();
}

async fn register_custom_widget(node: &PeerNode) {
    use sha2::{Digest, Sha256};
    let schema = json!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "type": "object",
        "additionalProperties": false,
        "required": ["label"],
        "properties": { "label": { "type": "string" } }
    })
    .to_string();
    let mut hasher = Sha256::new();
    hasher.update(schema.as_bytes());
    let schema_hash = format!("sha256:{:x}", hasher.finalize());
    node.db
        .submit_register_application_type(
            CommandContext::engine(),
            ::domain::r#type::TypeRegistration {
                type_id: "com.test.widget".into(),
                name: "Widget".into(),
                version: "0.1.0".into(),
                owner_kind: "app".into(),
                owner_id: Some("com.test".into()),
                base_type_id: None,
                schema_json: schema,
                ui_schema_json: "{}".into(),
                content_contract_json: r#"{"mimeType":"application/json"}"#.into(),
                relations_json: "[]".into(),
                sync_policy_json: json!({
                    "scope": "shared",
                    "include": [
                        "title", "content", "props", "links",
                        "createdAt", "updatedAt", "deletedAt"
                    ],
                    "exclude": ["objectLocalState", "secrets"]
                })
                .to_string(),
                schema_hash,
                aliases: Vec::new(),
                status: "active".into(),
                created_at: "2026-12-26T00:00:00Z".into(),
            },
        )
        .await
        .unwrap();
}

pub(super) async fn create_and_enroll(
    node: &PeerNode,
    id: &str,
    type_id: &str,
    title: &str,
    props: serde_json::Value,
) {
    node.db
        .submit_local_object_upsert(
            CommandContext::engine(),
            ::store::object_mutation::LocalObjectUpsert {
                object: MundusCoreObjectWrite {
                    id: id.into(),
                    type_id: type_id.into(),
                    type_version: Some("0.1.0".into()),
                    title: title.into(),
                    content_json: json!({"type":"doc","content":[]}),
                    props_json: props,
                    created_at: "2026-12-26T00:00:00Z".into(),
                    updated_at: "2026-12-26T00:00:00Z".into(),
                    deleted_at: None,
                },
                expected_snapshot: None,
                device_id: node.device_id.clone(),
            },
            None,
        )
        .await
        .unwrap();
    node.db
        .crdt_enroll_object(
            CommandContext::engine(),
            CrdtEnrollCommand {
                object_id: id.into(),
                type_id: Some(type_id.into()),
                local_device_id: node.device_id.clone(),
            },
        )
        .await
        .unwrap();
}

pub(super) async fn start_pair_sync(
    server_node: &PeerNode,
    client_node: &PeerNode,
    enable_am: bool,
) -> (SyncServer, DirectClient) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    drop(listener);
    let secret = "am-sync-test-secret";
    let server = SyncServer::new(server_node.storage.clone() as Arc<dyn SyncRuntimeStorage>)
        .with_automerge_sync(enable_am);
    server.set_auth_secret(Some(secret.into())).await;
    server
        .start_with_addr(
            "am-space",
            &server_node.device_id,
            Some("Server"),
            None,
            &address.to_string(),
        )
        .await
        .unwrap();
    let mut cfg = DirectClientConfig::new(
        crate::types::PeerRecord {
            device_id: server_node.device_id.clone(),
            device_name: "Server".into(),
            addresses: vec![address.to_string()],
            last_seen: String::new(),
            last_address: None,
            platform: None,
            app_version: None,
        },
        client_node.device_id.clone(),
        "Client".into(),
        "am-space".into(),
        Vec::new(),
        Some(secret.into()),
    );
    if enable_am {
        cfg = cfg.with_automerge_sync_v1();
    }
    let client = create_direct_client(
        client_node.storage.clone() as Arc<dyn SyncRuntimeStorage>,
        cfg,
    );
    client.start();
    (server, client)
}

#[tokio::test]
async fn two_real_instances_sync_pilot_and_custom_type_conflicts_resolve_soft_delete_and_retry() {
    let dir = crate::test_support::temp_dir();
    let node_a = open_node(&dir.path().join("a.sqlite"), "am-peer-a").await;
    let node_b = open_node(&dir.path().join("b.sqlite"), "am-peer-b").await;
    pair_nodes(&node_a, &node_b).await;
    register_custom_widget(&node_a).await;
    register_custom_widget(&node_b).await;

    create_and_enroll(
        &node_a,
        "tag-1",
        "core.tag",
        "Tag Seed",
        json!({"color": "#336699", "extensions": {}}),
    )
    .await;
    create_and_enroll(
        &node_a,
        "widget-1",
        "com.test.widget",
        "Widget Seed",
        json!({"label": "w1"}),
    )
    .await;

    // 1. Initial sync A -> B
    let (server, client) = start_pair_sync(&node_a, &node_b, true).await;
    tokio::time::timeout(Duration::from_secs(8), async {
        loop {
            server.broadcast_am_changes().await;
            let tag = node_b
                .db
                .query_with_store(
                    CommandContext::engine(),
                    CrdtConflictSetsQuery {
                        object_id: "tag-1".into(),
                        type_id: Some("core.tag".into()),
                    },
                )
                .await;
            let widget = node_b
                .db
                .query_with_store(
                    CommandContext::engine(),
                    CrdtConflictSetsQuery {
                        object_id: "widget-1".into(),
                        type_id: Some("com.test.widget".into()),
                    },
                )
                .await;
            if tag.is_ok() && widget.is_ok() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("initial am sync should deliver both core.tag and com.test.widget");
    client.stop_and_join().await;
    server.stop().await;

    // 2. Offline concurrent edits:
    // - tag-1: A sets title "Tag A", B sets title "Tag B"
    // - widget-1: A soft-deletes, B concurrently puts title "Widget B"
    node_a
        .db
        .crdt_mutate_object(
            CommandContext::engine(),
            CrdtMutateCommand {
                object_id: "tag-1".into(),
                type_id: Some("core.tag".into()),
                local_device_id: node_a.device_id.clone(),
                mutation: CrdtMutation::SetTitle("Tag A".into()),
                expected_conflict_digest: None,
            },
        )
        .await
        .unwrap();
    node_b
        .db
        .crdt_mutate_object(
            CommandContext::engine(),
            CrdtMutateCommand {
                object_id: "tag-1".into(),
                type_id: Some("core.tag".into()),
                local_device_id: node_b.device_id.clone(),
                mutation: CrdtMutation::SetTitle("Tag B".into()),
                expected_conflict_digest: None,
            },
        )
        .await
        .unwrap();
    node_a
        .db
        .crdt_mutate_object(
            CommandContext::engine(),
            CrdtMutateCommand {
                object_id: "widget-1".into(),
                type_id: Some("com.test.widget".into()),
                local_device_id: node_a.device_id.clone(),
                mutation: CrdtMutation::SetDeletionIntent {
                    state: "delete_requested".into(),
                    deleted_at: Some("2026-12-26T00:00:00Z".into()),
                    actor: node_a.device_id.clone(),
                    at: "2026-12-26T00:00:00Z".into(),
                    reason: "user_delete".into(),
                },
                expected_conflict_digest: None,
            },
        )
        .await
        .unwrap();
    node_b
        .db
        .crdt_mutate_object(
            CommandContext::engine(),
            CrdtMutateCommand {
                object_id: "widget-1".into(),
                type_id: Some("com.test.widget".into()),
                local_device_id: node_b.device_id.clone(),
                mutation: CrdtMutation::SetTitle("Widget B".into()),
                expected_conflict_digest: None,
            },
        )
        .await
        .unwrap();

    // 3. Reconnect & converge (restart/retry)
    let (server, client) = start_pair_sync(&node_a, &node_b, true).await;
    let tag_conflicts = tokio::time::timeout(Duration::from_secs(8), async {
        loop {
            server.broadcast_am_changes().await;
            client.broadcast_am_changes().await;
            let res_a = node_a
                .db
                .query_with_store(
                    CommandContext::engine(),
                    CrdtConflictSetsQuery {
                        object_id: "tag-1".into(),
                        type_id: Some("core.tag".into()),
                    },
                )
                .await
                .unwrap();
            let res_b = node_b
                .db
                .query_with_store(
                    CommandContext::engine(),
                    CrdtConflictSetsQuery {
                        object_id: "tag-1".into(),
                        type_id: Some("core.tag".into()),
                    },
                )
                .await
                .unwrap();
            let w_b = node_b
                .db
                .query_with_store(
                    CommandContext::engine(),
                    CrdtConflictSetsQuery {
                        object_id: "widget-1".into(),
                        type_id: Some("com.test.widget".into()),
                    },
                )
                .await
                .unwrap();
            let has_title_conflict = res_a
                .conflicts
                .iter()
                .any(|c| c.unit == "title" && c.variants.len() == 2)
                && res_a.canonical_dump == res_b.canonical_dump;
            let soft_deleted = w_b
                .canonical_dump
                .get("deletedAt")
                .and_then(|v| v.as_str())
                .is_some();
            if has_title_conflict && soft_deleted {
                break res_a;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("concurrent edits and soft-delete should converge");

    let title_conflict = tag_conflicts
        .conflicts
        .iter()
        .find(|c| c.unit == "title")
        .unwrap();
    node_a
        .db
        .crdt_mutate_object(
            CommandContext::engine(),
            CrdtMutateCommand {
                object_id: "tag-1".into(),
                type_id: Some("core.tag".into()),
                local_device_id: node_a.device_id.clone(),
                mutation: CrdtMutation::ResolveConflict {
                    conflict_digest: title_conflict.digest.clone(),
                    resolution_id: "res-1".into(),
                    intent_id: "intent-1".into(),
                    seen_variant_digests: vec![title_conflict.digest.clone()],
                    choice: "Tag A".into(),
                    actor: node_a.device_id.clone(),
                    at: "2026-12-26T00:01:00Z".into(),
                },
                expected_conflict_digest: Some(title_conflict.digest.clone()),
            },
        )
        .await
        .unwrap();

    // Verify confirmed heads converge to zero pending outbound batches after ACK
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            server.broadcast_am_changes().await;
            let pending_a = node_a
                .storage
                .prepare_am_outbound_batches(&node_b.device_id, 1024 * 1024)
                .await
                .unwrap();
            let pending_b = node_b
                .storage
                .prepare_am_outbound_batches(&node_a.device_id, 1024 * 1024)
                .await
                .unwrap();
            if pending_a.is_empty() && pending_b.is_empty() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("outbound batches should drain after resolution ACK");

    client.stop_and_join().await;
    server.stop().await;

    // 4. Restart again and verify zero duplicate outbound batches
    let (server, client) = start_pair_sync(&node_a, &node_b, true).await;
    let pending_after_restart = node_a
        .storage
        .prepare_am_outbound_batches(&node_b.device_id, 1024 * 1024)
        .await
        .unwrap();
    assert!(pending_after_restart.is_empty());
    client.stop_and_join().await;
    server.stop().await;
    node_a.shutdown().await;
    node_b.shutdown().await;
}

#[tokio::test]
async fn automerge_sync_disabled_by_default_does_not_exchange_am_docs() {
    let dir = crate::test_support::temp_dir();
    let node_a = open_node(&dir.path().join("a.sqlite"), "am-off-a").await;
    let node_b = open_node(&dir.path().join("b.sqlite"), "am-off-b").await;
    pair_nodes(&node_a, &node_b).await;
    create_and_enroll(
        &node_a,
        "tag-off",
        "core.tag",
        "Disabled",
        json!({"color": "#112233", "extensions": {}}),
    )
    .await;

    let (server, client) = start_pair_sync(&node_a, &node_b, false).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    server.broadcast_am_changes().await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(node_b.storage.list_am_doc_heads().await.unwrap().is_empty());
    client.stop_and_join().await;
    server.stop().await;
    node_a.shutdown().await;
    node_b.shutdown().await;
}
