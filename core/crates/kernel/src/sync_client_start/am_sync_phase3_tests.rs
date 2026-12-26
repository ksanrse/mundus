use super::am_sync_tests::{open_node, pair_nodes, start_pair_sync};
use crate::db::{CommandContext, CrdtEnrollCommand, DbError};
use ::crdt::{
    usage_day_doc_id, CrdtTypeAdapter, DocKey, SyncFamily, UsageDayAdapter, UsageDaySpanOp,
};
use ::domain::sync_storage::AutomergeDeliveryPort;
use ::domain::types::{MundusCoreObject, UsageDay};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::path::Path;
use std::time::Duration;

fn seed_runtime_type(db_path: &Path, type_id: &str, version: &str, sync_policy_json: &str) {
    let conn = ::store::open::open_db(&db_path.to_string_lossy()).unwrap();
    let schema = json!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "type": "object",
        "additionalProperties": true,
        "properties": { "name": { "type": "string" } }
    })
    .to_string();
    let mut hasher = Sha256::new();
    hasher.update(schema.as_bytes());
    let schema_hash = format!("sha256:{:x}", hasher.finalize());
    conn.execute(
        "INSERT OR IGNORE INTO object_types (
            id, name, schema_json, ui_schema_json, created_at, updated_at,
            system_locked, current_version
         ) VALUES (?1, ?1, ?2, '{}', '2026-12-26T00:00:00Z', '2026-12-26T00:00:00Z', 0, ?3)",
        [type_id, &schema, version],
    )
    .unwrap();
    conn.execute(
        "INSERT OR IGNORE INTO object_type_versions (
            type_id, version, schema_json, ui_schema_json,
            content_contract_json, relations_json, sync_policy_json,
            schema_hash, created_at
         ) VALUES (?1, ?2, ?3, '{}', '{}', '[]', ?4, ?5, '2026-12-26T00:00:00Z')",
        [type_id, version, &schema, sync_policy_json, &schema_hash],
    )
    .unwrap();
}

#[tokio::test]
async fn real_core_phase3_usage_day_and_m11_m12_sync_and_blocklist_gate() {
    let dir = crate::test_support::temp_dir();
    let path_a = dir.path().join("p3_a.sqlite");
    let path_b = dir.path().join("p3_b.sqlite");
    let node_a = open_node(&path_a, "p3-peer-a").await;
    let node_b = open_node(&path_b, "p3-peer-b").await;
    pair_nodes(&node_a, &node_b).await;

    let shared_policy = json!({
        "scope": "shared",
        "include": ["title", "content", "props", "links", "createdAt", "updatedAt", "deletedAt"],
        "exclude": ["objectLocalState", "secrets"]
    })
    .to_string();
    for db_path in [&path_a, &path_b] {
        seed_runtime_type(
            db_path,
            "coding_profile_obj",
            "0.0.0+legacy.1c900d4d0e8f",
            &shared_policy,
        );
        seed_runtime_type(db_path, "collection_obj", "0.0.0-legacy", &shared_policy);
        seed_runtime_type(db_path, "com.mundus.atlas.card", "0.1.0", &shared_policy);
        seed_runtime_type(db_path, "blocklist_obj", "0.0.0-legacy", &shared_policy);
    }

    // 1. blocklist_obj is blocked with DbError::Permission unless verified.
    {
        let conn = ::store::open::open_db(&path_a.to_string_lossy()).unwrap();
        ::store::objects::upsert_object(
            &conn,
            &MundusCoreObject {
                id: "blk-1".into(),
                type_id: "blocklist_obj".into(),
                type_version: "0.0.0-legacy".into(),
                title: "Blocked".into(),
                content_json: json!({}),
                props_json: json!({}),
                created_at: "2026-12-26T00:00:00Z".into(),
                updated_at: "2026-12-26T00:00:00Z".into(),
                deleted_at: None,
            },
        )
        .unwrap();
    }
    let blk_err = node_a
        .db
        .crdt_enroll_object(
            CommandContext::engine(),
            CrdtEnrollCommand {
                object_id: "blk-1".into(),
                type_id: Some("blocklist_obj".into()),
                local_device_id: node_a.device_id.clone(),
            },
        )
        .await
        .expect_err("blocklist_obj must be denied without verified syncPolicy");
    assert!(matches!(blk_err, DbError::Permission(_)));

    // 2. Enroll coding_profile_obj and com.mundus.atlas.card.
    for (id, ty, ver) in [
        ("cp-1", "coding_profile_obj", "0.0.0+legacy.1c900d4d0e8f"),
        ("atlas-1", "com.mundus.atlas.card", "0.1.0"),
    ] {
        {
            let conn = ::store::open::open_db(&path_a.to_string_lossy()).unwrap();
            ::store::objects::upsert_object(
                &conn,
                &MundusCoreObject {
                    id: id.into(),
                    type_id: ty.into(),
                    type_version: ver.into(),
                    title: id.into(),
                    content_json: json!({}),
                    props_json: json!({ "name": id }),
                    created_at: "2026-12-26T00:00:00Z".into(),
                    updated_at: "2026-12-26T00:00:00Z".into(),
                    deleted_at: None,
                },
            )
            .unwrap();
        }
        let (_, enrolled) = node_a
            .db
            .crdt_enroll_object(
                CommandContext::engine(),
                CrdtEnrollCommand {
                    object_id: id.into(),
                    type_id: Some(ty.into()),
                    local_device_id: node_a.device_id.clone(),
                },
            )
            .await
            .unwrap();
        assert!(enrolled);
    }

    // 3. Seed usage_day AD-2 doc on node A directly into store + append a 60s span batch.
    let day_id = usage_day_doc_id(&node_a.device_id, "2026-12-26");
    {
        let conn = ::store::open::open_db(&path_a.to_string_lossy()).unwrap();
        ::store::usage::upsert_usage_day(
            &conn,
            &UsageDay {
                id: day_id.clone(),
                device_id: node_a.device_id.clone(),
                day: "2026-12-26".into(),
                payload_json: json!({ "a": [], "t": [], "s": [] }),
                updated_at: "2026-12-26T00:00:00Z".into(),
            },
        )
        .unwrap();
        let adapter = UsageDayAdapter::new();
        let key = DocKey {
            family: SyncFamily::Sequenced,
            entity_type: "usage_day".into(),
            entity_id: day_id.clone(),
        };
        ::store::crdt_docs::enroll_object_in_tx(
            &conn,
            &adapter,
            &key,
            &node_a.device_id,
            "2026-12-26T00:00:00Z",
        )
        .unwrap();
        let stored = ::store::crdt_docs::load_doc(&conn, &key).unwrap().unwrap();
        let next = adapter
            .append_spans_batch(
                &stored.doc_bytes,
                &node_a.device_id,
                Some(&node_a.device_id),
                2,
                "2026-12-26T00:01:00.000Z-0000-p3-peer-a",
                "2026-12-26T00:01:00Z",
                &[UsageDaySpanOp {
                    start: 500,
                    dur: 60,
                    app: "app.zed".into(),
                    title: "crdt".into(),
                    flags: 1,
                    hlc: "2026-12-26T00:01:00.000Z-0000-p3-peer-a".into(),
                }],
            )
            .unwrap();
        ::store::crdt_docs::save_doc_in_tx(
            &conn,
            &key,
            &stored.actor_hex,
            &next,
            None,
            adapter.registration().type_version.as_str(),
            adapter.registration().schema_hash.as_str(),
            &node_a.device_id,
            "2026-12-26T00:01:00Z",
        )
        .unwrap();
    }

    // 4. Live two-node sync via am_hello/am_changes/am_ack.
    let (server, client) = start_pair_sync(&node_a, &node_b, true).await;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        let heads_b = node_b.storage.list_am_doc_heads().await.unwrap();
        let has_day = heads_b.iter().any(|h| h.doc_key.entity_id == day_id);
        let has_cp = heads_b.iter().any(|h| h.doc_key.entity_id == "cp-1");
        let has_atlas = heads_b.iter().any(|h| h.doc_key.entity_id == "atlas-1");
        if has_day && has_cp && has_atlas {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for phase 3 docs on node B"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    let conn_b = ::store::open::open_db(&path_b.to_string_lossy()).unwrap();
    let day_b = ::store::usage::load_usage_day(&conn_b, &day_id)
        .unwrap()
        .expect("usage_day projected on B");
    assert_eq!(day_b.payload_json["s"].as_array().unwrap().len(), 1);
    assert!(::store::objects::get_object(&conn_b, "cp-1")
        .unwrap()
        .is_some());
    assert!(::store::objects::get_object(&conn_b, "atlas-1")
        .unwrap()
        .is_some());

    drop(conn_b);
    client.stop_and_join().await;
    server.stop().await;
    node_a.shutdown().await;
    node_b.shutdown().await;
}

#[test]
fn automerge_sync_env_flag_defaults_false_and_opts_in() {
    let prev = std::env::var_os("MUNDUS_AUTOMERGE_SYNC");
    std::env::remove_var("MUNDUS_AUTOMERGE_SYNC");
    assert!(!crate::service::automerge_sync_enabled_from_env());
    std::env::set_var("MUNDUS_AUTOMERGE_SYNC", "1");
    assert!(crate::service::automerge_sync_enabled_from_env());
    match prev {
        Some(v) => std::env::set_var("MUNDUS_AUTOMERGE_SYNC", v),
        None => std::env::remove_var("MUNDUS_AUTOMERGE_SYNC"),
    }
}
