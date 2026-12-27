use super::am_sync_tests::{open_node, pair_nodes, start_pair_sync, PeerNode};
use crate::db::{CommandContext, CrdtConflictSetsQuery, CrdtEnrollCommand, CrdtMutateCommand};
use ::crdt::CrdtMutation;
use ::domain::sync_storage::{AmInboundOutcome, AutomergeDeliveryPort};
use ::domain::types::{MundusCoreObject, MundusCoreObjectWrite};
use serde_json::json;
use std::path::Path;
use std::time::Duration;

fn seed_legacy_type_in_db(db_path: &Path, type_id: &str) {
    use sha2::{Digest, Sha256};
    let conn = ::store::open::open_db(&db_path.to_string_lossy()).unwrap();
    let schema = json!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "type": "object",
        "additionalProperties": true,
        "properties": { "legacyTag": { "type": "string" } }
    })
    .to_string();
    let policy = json!({
        "scope": "shared",
        "include": ["title", "content", "props", "links", "createdAt", "updatedAt", "deletedAt"],
        "exclude": ["objectLocalState", "secrets"]
    })
    .to_string();
    let mut hasher = Sha256::new();
    hasher.update(schema.as_bytes());
    let schema_hash = format!("sha256:{:x}", hasher.finalize());
    conn.execute(
        concat!(
            "INSERT OR IGNORE INTO object_types (",
            "id, name, schema_json, ui_schema_json, created_at, updated_at, ",
            "system_locked, current_version",
            ") VALUES (?1, ?1, ?2, '{}', '2026-12-26T00:00:00Z', ",
            "'2026-12-26T00:00:00Z', 0, '0.0.0-legacy')"
        ),
        [type_id, &schema],
    )
    .unwrap();
    conn.execute(
        "INSERT OR IGNORE INTO object_type_versions (
            type_id, version, schema_json, ui_schema_json,
            content_contract_json, relations_json, sync_policy_json,
            schema_hash, created_at
         ) VALUES (?1, '0.0.0-legacy', ?2, '{}', '{}', '[]', ?3, ?4, '2026-12-26T00:00:00Z')",
        [type_id, &schema, &policy, &schema_hash],
    )
    .unwrap();
}

fn insert_raw_object_in_db(db_path: &Path, obj: &MundusCoreObject) {
    let conn = ::store::open::open_db(&db_path.to_string_lossy()).unwrap();
    ::store::objects::upsert_object(&conn, obj).unwrap();
}

async fn upsert_and_enroll(
    node: &PeerNode,
    id: &str,
    type_id: &str,
    version: &str,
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
                    type_version: Some(version.into()),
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

fn task_props() -> serde_json::Value {
    json!({
        "state": {"kind": "open", "at": null},
        "planning": {"kind": "inbox", "period": "any", "date": null},
        "deadline": null,
        "reminders": [],
        "recurrence": null,
        "priority": "none",
        "checklist": [],
        "extensions": {}
    })
}

#[tokio::test]
async fn real_core_phase2_builtins_legacy_and_core_task_sync() {
    let dir = crate::test_support::temp_dir();
    let path_a = dir.path().join("a.sqlite");
    let path_b = dir.path().join("b.sqlite");
    let node_a = open_node(&path_a, "p2-a").await;
    let node_b = open_node(&path_b, "p2-b").await;
    pair_nodes(&node_a, &node_b).await;

    for t in [
        "system-type-journal",
        "workout_obj",
        "coding_submission_obj",
    ] {
        seed_legacy_type_in_db(&path_a, t);
        seed_legacy_type_in_db(&path_b, t);
    }

    upsert_and_enroll(
        &node_a,
        "note-1",
        "core.note",
        "0.2.0",
        "Phase 2 Note",
        json!({"description": null, "kind": "note"}),
    )
    .await;

    upsert_and_enroll(
        &node_a,
        "file-1",
        "core.file",
        "0.1.0",
        "Report",
        json!({
            "fileName": "report.pdf",
            "mimeType": "application/pdf",
            "sizeBytes": 512,
            "localPath": "/tmp/private/report.pdf",
            "category": "work"
        }),
    )
    .await;

    for (id, ty, title, tag) in [
        ("wo-leg-1", "workout_obj", "Legacy Run", "run"),
        ("sub-1", "coding_submission_obj", "Accepted", "rust"),
    ] {
        insert_raw_object_in_db(
            &path_a,
            &MundusCoreObject {
                id: id.into(),
                type_id: ty.into(),
                type_version: "0.0.0-legacy".into(),
                title: title.into(),
                content_json: json!({}),
                props_json: json!({"legacyTag": tag}),
                created_at: "2026-12-26T00:00:00Z".into(),
                updated_at: "2026-12-26T00:00:00Z".into(),
                deleted_at: None,
            },
        );
        node_a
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
    }

    // M2 core.task soft-deleted + P20 preservation
    insert_raw_object_in_db(
        &path_a,
        &MundusCoreObject {
            id: "task-del-1".into(),
            type_id: "core.task".into(),
            type_version: "0.2.0".into(),
            title: "Soft Deleted Task".into(),
            content_json: json!({"type":"doc","content":[]}),
            props_json: task_props(),
            created_at: "2026-12-26T00:00:00Z".into(),
            updated_at: "2026-12-26T00:00:00Z".into(),
            deleted_at: Some("2026-12-26T00:00:10Z".into()),
        },
    );
    node_a
        .db
        .crdt_enroll_object(
            CommandContext::engine(),
            CrdtEnrollCommand {
                object_id: "task-del-1".into(),
                type_id: Some("core.task".into()),
                local_device_id: node_a.device_id.clone(),
            },
        )
        .await
        .unwrap();

    // P14: task_merge-managed task cannot be CRDT-enrolled
    let tm_obj = MundusCoreObject {
        id: "task-tm-1".into(),
        type_id: "core.task".into(),
        type_version: "0.2.0".into(),
        title: "TM Task".into(),
        content_json: json!({"type":"doc","content":[]}),
        props_json: task_props(),
        created_at: "2026-12-26T00:00:00Z".into(),
        updated_at: "2026-12-26T00:00:00Z".into(),
        deleted_at: None,
    };
    insert_raw_object_in_db(&path_a, &tm_obj);
    {
        let conn = ::store::open::open_db(&path_a.to_string_lossy()).unwrap();
        let boot = ::domain::task_merge::TaskMergeBootstrap {
            id: ::domain::task_merge::OperationId::parse("10000000000000000000000000000011")
                .unwrap(),
            object: tm_obj,
            links: Vec::new(),
            source_hlc: ::domain::hlc::HLC::now(&node_a.device_id).to_string(),
            baseline_ids: ::domain::task_merge::TaskMergeUnit::ALL
                .into_iter()
                .enumerate()
                .map(|(i, u)| {
                    (
                        u,
                        ::domain::task_merge::OperationId::parse(format!(
                            "200000000000000000000000000000{:02x}",
                            i
                        ))
                        .unwrap(),
                    )
                })
                .collect(),
        };
        if let ::store::task_merge::TaskMergeBootstrapCheck::New(prepared) =
            ::store::task_merge::check_bootstrap(&conn, &boot).unwrap()
        {
            ::store::task_merge::persist_bootstrap(&conn, prepared).unwrap();
        }
    }
    assert!(node_a
        .db
        .crdt_enroll_object(
            CommandContext::engine(),
            CrdtEnrollCommand {
                object_id: "task-tm-1".into(),
                type_id: Some("core.task".into()),
                local_device_id: node_a.device_id.clone(),
            },
        )
        .await
        .is_err());

    let (server, client) = start_pair_sync(&node_a, &node_b, true).await;
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            server.broadcast_am_changes().await;
            if node_b.storage.list_am_doc_heads().await.unwrap().len() >= 5 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("phase 2 docs should replicate to node_b");

    let file_b = node_b
        .db
        .query_with_store(
            CommandContext::engine(),
            CrdtConflictSetsQuery {
                object_id: "file-1".into(),
                type_id: Some("core.file".into()),
            },
        )
        .await
        .unwrap();
    assert!(file_b.canonical_dump["props"].get("localPath").is_none());

    let heads_b = node_b.storage.list_am_doc_heads().await.unwrap();
    assert!(heads_b
        .iter()
        .any(|h| h.doc_key.entity_type == "workout_obj" && h.doc_key.family == "legacy"));

    node_b
        .db
        .crdt_mutate_object(
            CommandContext::engine(),
            CrdtMutateCommand {
                object_id: "task-del-1".into(),
                type_id: Some("core.task".into()),
                local_device_id: node_b.device_id.clone(),
                mutation: CrdtMutation::SetTitle("Edited Soft Deleted Task".into()),
                expected_conflict_digest: None,
            },
        )
        .await
        .unwrap();
    let task_b = node_b
        .db
        .query_with_store(
            CommandContext::engine(),
            CrdtConflictSetsQuery {
                object_id: "task-del-1".into(),
                type_id: Some("core.task".into()),
            },
        )
        .await
        .unwrap();
    assert_eq!(
        task_b
            .canonical_dump
            .get("deletedAt")
            .and_then(|v| v.as_str()),
        Some("2026-12-26T00:00:10Z")
    );

    client.stop_and_join().await;
    server.stop().await;
    node_a.shutdown().await;
    node_b.shutdown().await;
}

#[tokio::test]
async fn real_core_td8_independent_dbs_corrupt_digest_and_td9_quarantine() {
    let dir = crate::test_support::temp_dir();
    let path_a = dir.path().join("td8a.sqlite");
    let node_a = open_node(&path_a, "td8-a").await;
    let node_b = open_node(&dir.path().join("td8b.sqlite"), "td8-b").await;
    pair_nodes(&node_a, &node_b).await;

    // TD-9: bad-apple core.workout quarantined, good core.note still enrolls
    insert_raw_object_in_db(
        &path_a,
        &MundusCoreObject {
            id: "wo-bad-td9".into(),
            type_id: "core.workout".into(),
            type_version: "0.1.0".into(),
            title: "Bad Workout".into(),
            content_json: json!({}),
            props_json: json!({"activity": "run"}),
            created_at: "2026-12-26T00:00:00Z".into(),
            updated_at: "2026-12-26T00:00:00Z".into(),
            deleted_at: None,
        },
    );
    let (_, enrolled_bad) = node_a
        .db
        .crdt_enroll_object(
            CommandContext::engine(),
            CrdtEnrollCommand {
                object_id: "wo-bad-td9".into(),
                type_id: Some("core.workout".into()),
                local_device_id: node_a.device_id.clone(),
            },
        )
        .await
        .unwrap();
    assert!(!enrolled_bad);

    // TD-8: two independently populated DBs with overlapping ID
    upsert_and_enroll(
        &node_a,
        "note-td8",
        "core.note",
        "0.2.0",
        "From A",
        json!({"description": null, "kind": "note"}),
    )
    .await;
    upsert_and_enroll(
        &node_b,
        "note-td8",
        "core.note",
        "0.2.0",
        "From B",
        json!({"description": null, "kind": "note"}),
    )
    .await;

    let mut bad_frame = node_a
        .storage
        .prepare_am_outbound_batches(&node_b.device_id, 65_536)
        .await
        .unwrap()
        .pop()
        .unwrap();
    bad_frame.digest = "sha256:corrupt".into();
    let outcome = node_b
        .storage
        .apply_am_inbound_changes(&node_a.device_id, &node_b.device_id, &bad_frame)
        .await
        .unwrap();
    assert_eq!(outcome, AmInboundOutcome::RejectedBadDigest);

    let (server, client) = start_pair_sync(&node_a, &node_b, true).await;
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            server.broadcast_am_changes().await;
            let a = node_a
                .db
                .query_with_store(
                    CommandContext::engine(),
                    CrdtConflictSetsQuery {
                        object_id: "note-td8".into(),
                        type_id: Some("core.note".into()),
                    },
                )
                .await
                .unwrap();
            let b = node_b
                .db
                .query_with_store(
                    CommandContext::engine(),
                    CrdtConflictSetsQuery {
                        object_id: "note-td8".into(),
                        type_id: Some("core.note".into()),
                    },
                )
                .await
                .unwrap();
            if a.canonical_dump == b.canonical_dump
                && a.conflicts.iter().any(|c| c.unit == "$payload")
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("TD-8 independent DBs should converge with $payload conflict");

    client.stop_and_join().await;
    server.stop().await;
    node_a.shutdown().await;
    node_b.shutdown().await;
}
