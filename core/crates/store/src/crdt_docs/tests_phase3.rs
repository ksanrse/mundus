use super::tests::open_temp_db;
use super::*;
use crdt::{usage_day_doc_id, CrdtMutation, DocKey, SyncFamily, UsageDayAdapter, UsageDaySpanOp};
use domain::types::{UsageDay, UsageSession};
use serde_json::json;
use sha2::{Digest, Sha256};

fn seed_runtime_type(
    conn: &rusqlite::Connection,
    type_id: &str,
    version: &str,
    schema_json: &str,
    sync_policy_json: &str,
) {
    let mut hasher = Sha256::new();
    hasher.update(schema_json.as_bytes());
    let schema_hash = format!("sha256:{:x}", hasher.finalize());
    conn.execute(
        "INSERT OR IGNORE INTO object_types (
            id, name, schema_json, ui_schema_json, created_at, updated_at,
            system_locked, current_version
         ) VALUES (?1, ?1, ?2, '{}', '2026-12-26T00:00:00Z', '2026-12-26T00:00:00Z', 0, ?3)",
        rusqlite::params![type_id, schema_json, version],
    )
    .expect("insert object_type");
    conn.execute(
        "INSERT OR IGNORE INTO object_type_versions (
            type_id, version, schema_json, ui_schema_json,
            content_contract_json, relations_json, sync_policy_json,
            schema_hash, created_at
         ) VALUES (?1, ?2, ?3, '{}', '{}', '[]', ?4, ?5, '2026-12-26T00:00:00Z')",
        rusqlite::params![type_id, version, schema_json, sync_policy_json, schema_hash],
    )
    .expect("insert type version");
}

#[test]
fn usage_day_ad2_two_node_sync_and_p24_compaction_does_not_block_offliner() {
    let dir = crate::test_support::test_temp_dir().expect("temp dir");
    let db_a = open_temp_db(&dir.path().join("a.db"));
    let db_b = open_temp_db(&dir.path().join("b.db"));

    register_usage_adapters_in_tx(&db_a, "active").expect("register usage adapters");
    let day_id = usage_day_doc_id("dev-a", "2026-12-26");
    crate::usage::upsert_usage_day(
        &db_a,
        &UsageDay {
            id: day_id.clone(),
            device_id: "dev-a".into(),
            day: "2026-12-26".into(),
            payload_json: json!({ "a": [], "t": [], "s": [] }),
            updated_at: "2026-12-26T00:00:00Z".into(),
        },
    )
    .expect("upsert usage_day");

    let adapter = UsageDayAdapter::new();
    let key = DocKey {
        family: SyncFamily::Sequenced,
        entity_type: "usage_day".into(),
        entity_id: day_id.clone(),
    };
    assert!(
        enroll_object_in_tx(&db_a, &adapter, &key, "dev-a", "2026-12-26T00:00:00Z").expect("ok")
    );

    // Append two 60s-batched span projections on node A.
    let stored = load_doc(&db_a, &key).expect("ok").expect("ok");
    let next1 = adapter
        .append_spans_batch(
            &stored.doc_bytes,
            "dev-a",
            Some("dev-a"),
            2,
            "2026-12-26T00:01:00.000Z-0000-dev-a",
            "2026-12-26T00:01:00Z",
            &[UsageDaySpanOp {
                start: 100,
                dur: 60,
                app: "app.code".into(),
                title: "lib.rs".into(),
                flags: 1,
                hlc: "2026-12-26T00:01:00.000Z-0000-dev-a".into(),
            }],
        )
        .expect("ok");
    save_doc_in_tx(
        &db_a,
        &key,
        &stored.actor_hex,
        &next1,
        None,
        &stored.type_version,
        &stored.schema_hash,
        "dev-a",
        "2026-12-26T00:01:00Z",
    )
    .expect("ok");

    // P24 Compaction guard: insert superseded usage_sync_log rows and compact them aggressively.
    for (idx, seq) in (10..=12).enumerate() {
        db_a.execute(
            "INSERT INTO usage_sync_log (device_id, seq, entity_type, entity_id, hlc, deleted)
             VALUES (?1, ?2, 'usage_day', ?3, ?4, 0)",
            rusqlite::params![
                "dev-a",
                seq,
                day_id,
                format!("2026-12-0{}T00:00:00.000Z-0000-dev-a", idx + 1)
            ],
        )
        .expect("ok");
    }
    db_a.execute(
        "INSERT INTO usage_sync_heads (device_id, max_seq) VALUES ('dev-a', 12)
         ON CONFLICT(device_id) DO UPDATE SET max_seq = 12",
        [],
    )
    .expect("ok");
    let deleted = crate::usage_sync_log::compact_usage_sync_log(
        &db_a,
        Some("dev-a"),
        "2026-12-20T00:00:00",
        10,
    )
    .expect("compact");
    assert!(deleted >= 2);

    // Offline peer B (with empty confirmed_heads) still receives full CRDT history from crdt_docs.
    let batches = prepare_outbound_batches(&db_a, "dev-b", &key, 1024 * 1024).expect("ok");
    assert!(!batches.is_empty());
    let runtime_b = resolve_runtime_adapter(&db_b, "usage_day").expect("ok");
    for b in &batches {
        let outcome = apply_inbound_am_changes_in_tx(
            &db_b,
            runtime_b.as_ref(),
            "dev-a",
            &key,
            "dev-b",
            &b.base_heads,
            &b.through_heads,
            &b.changes,
            &b.digest,
            b.chunk.as_ref(),
            "2026-12-26T00:02:00Z",
        )
        .expect("ok");
        assert!(matches!(outcome, InboundApplyOutcome::Applied { .. }));
        advance_confirmed_heads_in_tx(
            &db_a,
            "dev-b",
            &key,
            &b.through_heads,
            Some(&b.digest),
            "2026-12-26T00:02:00Z",
        )
        .expect("ok");
    }

    let projected_b = crate::usage::load_usage_day(&db_b, &day_id)
        .expect("ok")
        .expect("usage_day projected on B");
    assert_eq!(
        projected_b.payload_json["s"].as_array().expect("ok").len(),
        1
    );
    assert!(prepare_outbound_batches(&db_a, "dev-b", &key, 1024 * 1024)
        .expect("ok")
        .is_empty());
}

#[test]
fn usage_session_store_conflict_resolves_via_max_hlc() {
    let dir = crate::test_support::test_temp_dir().expect("temp dir");
    let db_a = open_temp_db(&dir.path().join("sa.db"));
    let db_b = open_temp_db(&dir.path().join("sb.db"));

    let sess = UsageSession {
        id: "sess-store-1".into(),
        tracked_app_id: "app.code".into(),
        device_id: "dev-a".into(),
        device_name: "Mac".into(),
        platform: "macos".into(),
        started_at: "2026-12-26T00:00:00Z".into(),
        ended_at: None,
        runtime_ms: 1000,
        foreground_ms: 900,
        idle_ms: 100,
        window_title: Some("init".into()),
        process_name: "code".into(),
        exe_path: "/usr/bin/code".into(),
        pid_start: Some(10),
        pid_end: None,
        meta_json: json!({}),
    };
    crate::usage::upsert_usage_session(&db_a, &sess).expect("ok");

    let adapter = resolve_runtime_adapter(&db_a, "usage_session").expect("ok");
    let key = DocKey {
        family: SyncFamily::Sequenced,
        entity_type: "usage_session".into(),
        entity_id: "sess-store-1".into(),
    };
    assert!(enroll_object_in_tx(
        &db_a,
        adapter.as_ref(),
        &key,
        "dev-a",
        "2026-12-26T00:00:00Z"
    )
    .expect("ok"));

    // Sync initial doc to B.
    for b in prepare_outbound_batches(&db_a, "dev-b", &key, 1024 * 1024).expect("ok") {
        apply_inbound_am_changes_in_tx(
            &db_b,
            adapter.as_ref(),
            "dev-a",
            &key,
            "dev-b",
            &b.base_heads,
            &b.through_heads,
            &b.changes,
            &b.digest,
            b.chunk.as_ref(),
            "2026-12-26T00:00:01Z",
        )
        .expect("ok");
    }

    // Concurrent updates: A has older HLC, B has newer HLC.
    apply_crdt_mutation_in_tx(
        &db_a,
        adapter.as_ref(),
        &key,
        "dev-a",
        &CrdtMutation::SetUsageProp {
            name: "windowTitle".into(),
            value: json!("older-title"),
            hlc: "2026-12-26T00:00:05.000Z-0000-dev-a".into(),
        },
        None,
        "2026-12-26T00:00:05Z",
    )
    .expect("ok");
    apply_crdt_mutation_in_tx(
        &db_b,
        adapter.as_ref(),
        &key,
        "dev-b",
        &CrdtMutation::SetUsageProp {
            name: "windowTitle".into(),
            value: json!("newer-title"),
            hlc: "2026-12-26T00:00:10.000Z-0000-dev-b".into(),
        },
        None,
        "2026-12-26T00:00:10Z",
    )
    .expect("ok");

    // Sync A -> B and B -> A.
    for b in prepare_outbound_batches(&db_a, "dev-b", &key, 1024 * 1024).expect("ok") {
        apply_inbound_am_changes_in_tx(
            &db_b,
            adapter.as_ref(),
            "dev-a",
            &key,
            "dev-b",
            &b.base_heads,
            &b.through_heads,
            &b.changes,
            &b.digest,
            b.chunk.as_ref(),
            "2026-12-26T00:00:11Z",
        )
        .expect("ok");
    }
    for b in prepare_outbound_batches(&db_b, "dev-a", &key, 1024 * 1024).expect("ok") {
        apply_inbound_am_changes_in_tx(
            &db_a,
            adapter.as_ref(),
            "dev-b",
            &key,
            "dev-a",
            &b.base_heads,
            &b.through_heads,
            &b.changes,
            &b.digest,
            b.chunk.as_ref(),
            "2026-12-26T00:00:11Z",
        )
        .expect("ok");
    }

    let doc_a = load_doc(&db_a, &key).expect("ok").expect("ok");
    let doc_b = load_doc(&db_b, &key).expect("ok").expect("ok");
    assert_eq!(
        adapter
            .canonical_dump(&doc_a.doc_bytes, "sess-store-1")
            .expect("ok"),
        adapter
            .canonical_dump(&doc_b.doc_bytes, "sess-store-1")
            .expect("ok")
    );
    let title_b: Option<String> = db_b
        .query_row(
            "SELECT window_title FROM usage_sessions WHERE id = 'sess-store-1'",
            [],
            |r| r.get(0),
        )
        .expect("ok");
    assert_eq!(title_b.as_deref(), Some("newer-title"));
}

#[test]
fn m11_m12_legacy_custom_types_and_blocklist_security_gate() {
    let dir = crate::test_support::test_temp_dir().expect("temp dir");
    let db = open_temp_db(&dir.path().join("m11_12.db"));
    let shared_policy = json!({
        "scope": "shared",
        "include": ["title", "content", "props", "links", "createdAt", "updatedAt", "deletedAt"],
        "exclude": ["objectLocalState", "secrets"]
    })
    .to_string();
    let verified_policy = json!({
        "scope": "shared",
        "include": ["title", "content", "props", "links", "createdAt", "updatedAt", "deletedAt"],
        "exclude": ["objectLocalState", "secrets"],
        "verified": true
    })
    .to_string();

    let profile_schema = serde_json::json!({
        "type": "object",
        "additionalProperties": true,
        "properties": {"handle": {"type": "string"}}
    })
    .to_string();
    seed_runtime_type(
        &db,
        "coding_profile_obj",
        "0.0.0+legacy.1c900d4d0e8f",
        &profile_schema,
        &shared_policy,
    );
    seed_runtime_type(
        &db,
        "collection_obj",
        "0.0.0-legacy",
        r#"{"type":"object","additionalProperties":true}"#,
        &shared_policy,
    );
    seed_runtime_type(
        &db,
        "com.kosmos.snippet",
        "0.0.0-legacy",
        r#"{"type":"object","additionalProperties":true}"#,
        &shared_policy,
    );
    seed_runtime_type(
        &db,
        "com.mundus.atlas.page",
        "0.1.0",
        r#"{"type":"object","additionalProperties":true}"#,
        &shared_policy,
    );
    seed_runtime_type(
        &db,
        "blocklist_obj",
        "0.0.0-legacy",
        r#"{"type":"object","additionalProperties":true}"#,
        &shared_policy,
    );

    let cp = resolve_runtime_adapter(&db, "coding_profile_obj").expect("coding_profile_obj");
    assert_eq!(cp.registration().type_version, "0.0.0+legacy.1c900d4d0e8f");
    assert_eq!(cp.registration().family, SyncFamily::Legacy);
    assert_eq!(
        resolve_runtime_adapter(&db, "collection_obj")
            .expect("ok")
            .registration()
            .family,
        SyncFamily::Legacy
    );
    assert_eq!(
        resolve_runtime_adapter(&db, "com.kosmos.snippet")
            .expect("ok")
            .registration()
            .family,
        SyncFamily::Legacy
    );
    assert_eq!(
        resolve_runtime_adapter(&db, "com.mundus.atlas.page")
            .expect("ok")
            .registration()
            .family,
        SyncFamily::Object
    );

    // Unverified blocklist_obj is blocked even when scope=shared.
    let blocked = resolve_runtime_adapter(&db, "blocklist_obj");
    assert!(matches!(
        blocked,
        Err(CrdtStoreError::Contract(
            crdt::ContractError::SyncPolicyBlocked { .. }
        ))
    ));

    // Updating to an explicitly verified syncPolicy allows blocklist_obj.
    db.execute(
        "UPDATE object_type_versions SET sync_policy_json = ?1 WHERE type_id = 'blocklist_obj'",
        rusqlite::params![verified_policy],
    )
    .expect("ok");
    assert!(resolve_runtime_adapter(&db, "blocklist_obj").is_ok());
}
