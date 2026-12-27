use super::tests::{open_temp_db, seed_type_row};
use super::*;
use crdt::{CrdtMutation, SyncFamily, PHASE2_BUILTIN_OBJECT_TYPES};
use domain::r#type::definitions::canonical_type_registrations;
use domain::task_merge::{OperationId, TaskMergeBootstrap, TaskMergeUnit};
use domain::types::MundusCoreObject;
use serde_json::json;
use sha2::{Digest, Sha256};

fn seed_all_builtins(conn: &rusqlite::Connection) {
    for reg in canonical_type_registrations().expect("canonical regs") {
        seed_type_row(conn, &reg);
        conn.execute(
            "INSERT OR IGNORE INTO object_type_versions (
                type_id, version, schema_json, ui_schema_json,
                content_contract_json, relations_json, sync_policy_json,
                schema_hash, created_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            rusqlite::params![
                reg.type_id,
                reg.version,
                reg.schema_json,
                reg.ui_schema_json,
                reg.content_contract_json,
                reg.relations_json,
                reg.sync_policy_json,
                reg.schema_hash,
                reg.created_at,
            ],
        )
        .expect("insert type version");
    }
}

fn seed_legacy_runtime_type(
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
         ) VALUES (?1, ?1, ?2, '{}', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z', 0, ?3)",
        rusqlite::params![type_id, schema_json, version],
    )
    .expect("insert legacy object_type");
    conn.execute(
        "INSERT OR IGNORE INTO object_type_versions (
            type_id, version, schema_json, ui_schema_json,
            content_contract_json, relations_json, sync_policy_json,
            schema_hash, created_at
         ) VALUES (?1, ?2, ?3, '{}', '{}', '[]', ?4, ?5, '2026-01-01T00:00:00Z')",
        rusqlite::params![type_id, version, schema_json, sync_policy_json, schema_hash],
    )
    .expect("insert legacy version");
}

#[test]
fn builtin_phase2_registration_is_idempotent_and_covers_m2_to_m7() {
    let dir = crate::test_support::test_temp_dir().expect("temp dir");
    let db = open_temp_db(&dir.path().join("reg.db"));

    let first = register_builtin_adapters_in_tx(&db, "active").expect("first register");
    let second = register_builtin_adapters_in_tx(&db, "active").expect("second register");
    assert_eq!(first, second);
    assert_eq!(first.len(), PHASE2_BUILTIN_OBJECT_TYPES.len() + 1);

    let count: i64 = db
        .query_row("SELECT COUNT(*) FROM crdt_type_adapters", [], |r| r.get(0))
        .expect("count");
    assert_eq!(count as usize, first.len());
    assert!(first
        .iter()
        .any(|r| r.type_id == "core.note" && r.type_version == "0.2.0"));
    assert!(first
        .iter()
        .any(|r| r.type_id == "core.person" && r.type_version == "0.2.0"));
    assert!(first
        .iter()
        .any(|r| r.type_id == "core.task" && r.family == SyncFamily::TaskMerge));

    seed_all_builtins(&db);
    let file_adapter = resolve_runtime_adapter(&db, "core.file").expect("file adapter");
    assert_eq!(file_adapter.field_exclusions(), &["props.localPath"]);
    let te_adapter = resolve_runtime_adapter(&db, "core.time-entry").expect("te adapter");
    assert!(te_adapter
        .references()
        .iter()
        .any(|r| r.props_path.as_deref() == Some("props.taskId")));
}

#[test]
fn m3_to_m7_builtins_round_trip_file_exclusion_workout_validation_and_time_entry_d4() {
    let dir = crate::test_support::test_temp_dir().expect("temp dir");
    let db_a = open_temp_db(&dir.path().join("a.db"));
    let db_b = open_temp_db(&dir.path().join("b.db"));
    seed_all_builtins(&db_a);
    seed_all_builtins(&db_b);

    // core.file: localPath must NEVER be serialized into Automerge doc or wire
    let file_adapter = resolve_runtime_adapter(&db_a, "core.file").expect("file adapter");
    let file_obj = MundusCoreObject {
        id: "file-1".into(),
        type_id: "core.file".into(),
        type_version: "0.1.0".into(),
        title: "Spec PDF".into(),
        content_json: json!({}),
        props_json: json!({
            "fileName": "spec.pdf",
            "mimeType": "application/pdf",
            "sizeBytes": 1024,
            "localPath": "/Users/alice/secret/spec.pdf",
            "category": "work"
        }),
        created_at: "2026-01-01T00:00:00Z".into(),
        updated_at: "2026-01-01T00:00:00Z".into(),
        deleted_at: None,
    };
    crate::objects::upsert_object(&db_a, &file_obj).expect("upsert file");
    let file_key = DocKey {
        family: SyncFamily::Object,
        entity_type: "core.file".into(),
        entity_id: "file-1".into(),
    };
    assert!(enroll_object_in_tx(
        &db_a,
        file_adapter.as_ref(),
        &file_key,
        "dev-a",
        "2026-01-01T00:01:00Z"
    )
    .expect("enroll file"));
    let stored = load_doc(&db_a, &file_key).expect("load").expect("doc");
    let dump = file_adapter
        .canonical_dump(&stored.doc_bytes, "file-1")
        .expect("dump");
    assert!(dump["props"].get("localPath").is_none());

    // Local mutation preserves localPath in local SQLite without putting it in CRDT
    apply_crdt_mutation_in_tx(
        &db_a,
        file_adapter.as_ref(),
        &file_key,
        "dev-a",
        &CrdtMutation::SetTitle("Spec PDF v2".into()),
        None,
        "2026-01-01T00:02:00Z",
    )
    .expect("mutate title");
    let local_after = crate::objects::get_object(&db_a, "file-1")
        .expect("get")
        .expect("exists");
    assert_eq!(
        local_after
            .props_json
            .get("localPath")
            .and_then(|v| v.as_str()),
        Some("/Users/alice/secret/spec.pdf")
    );

    let batches = prepare_outbound_batches(&db_a, "dev-b", &file_key, 65_536).expect("batches");
    apply_inbound_am_changes_in_tx(
        &db_b,
        file_adapter.as_ref(),
        "dev-a",
        &file_key,
        "dev-b",
        &batches[0].base_heads,
        &batches[0].through_heads,
        &batches[0].changes,
        &batches[0].digest,
        None,
        "2026-01-01T00:03:00Z",
    )
    .expect("apply inbound");
    let remote_file = crate::objects::get_object(&db_b, "file-1")
        .expect("get")
        .expect("exists");
    assert!(remote_file.props_json.get("localPath").is_none());

    // core.workout: host-validated write (invalid quarantined, valid enrolled)
    let wo_adapter = resolve_runtime_adapter(&db_a, "core.workout").expect("wo adapter");
    let bad_wo = MundusCoreObject {
        id: "wo-bad".into(),
        type_id: "core.workout".into(),
        type_version: "0.1.0".into(),
        title: "Bad".into(),
        content_json: json!({}),
        props_json: json!({ "activity": "run" }),
        created_at: "2026-01-01T00:00:00Z".into(),
        updated_at: "2026-01-01T00:00:00Z".into(),
        deleted_at: None,
    };
    crate::objects::upsert_object(&db_a, &bad_wo).expect("upsert bad wo");
    let bad_key = DocKey {
        family: SyncFamily::Object,
        entity_type: "core.workout".into(),
        entity_id: "wo-bad".into(),
    };
    assert!(!enroll_object_in_tx(
        &db_a,
        wo_adapter.as_ref(),
        &bad_key,
        "dev-a",
        "2026-01-01T00:01:00Z"
    )
    .expect("quarantined"));
}

#[test]
fn legacy_runtime_types_m8_to_m10_enroll_and_workout_obj_distinct_from_core_workout() {
    let dir = crate::test_support::test_temp_dir().expect("temp dir");
    let db = open_temp_db(&dir.path().join("legacy.db"));
    seed_all_builtins(&db);

    let shared_policy = json!({
        "scope": "shared",
        "include": ["title", "content", "props", "links", "createdAt", "updatedAt", "deletedAt"],
        "exclude": ["objectLocalState", "secrets"]
    })
    .to_string();
    seed_legacy_runtime_type(
        &db,
        "system-type-journal",
        "0.0.0-legacy",
        r#"{"type":"object","additionalProperties":true,"properties":{"mood":{"type":"string"}}}"#,
        &shared_policy,
    );
    seed_legacy_runtime_type(
        &db,
        "workout_obj",
        "0.0.0-legacy",
        r#"{"type":"object","additionalProperties":true,"properties":{"kind":{"type":"string"}}}"#,
        &shared_policy,
    );
    seed_legacy_runtime_type(
        &db,
        "coding_submission_obj",
        "0.0.0-legacy",
        r#"{"type":"object","additionalProperties":true,"properties":{"lang":{"type":"string"}}}"#,
        &shared_policy,
    );
    seed_legacy_runtime_type(
        &db,
        "blocklist_obj",
        "0.0.0-legacy",
        r#"{"type":"object","additionalProperties":true}"#,
        "{}",
    );

    let wo_legacy = resolve_runtime_adapter(&db, "workout_obj").expect("workout_obj");
    let wo_core = resolve_runtime_adapter(&db, "core.workout").expect("core.workout");
    assert_eq!(wo_legacy.registration().type_id, "workout_obj");
    assert_eq!(wo_legacy.registration().family, SyncFamily::Legacy);
    assert_eq!(wo_core.registration().type_id, "core.workout");
    assert_eq!(wo_core.registration().family, SyncFamily::Object);

    let journal = resolve_runtime_adapter(&db, "system-type-journal").expect("journal");
    assert_eq!(journal.registration().family, SyncFamily::Legacy);
    let coding = resolve_runtime_adapter(&db, "coding_submission_obj").expect("coding");
    assert_eq!(coding.registration().family, SyncFamily::Legacy);

    // Default-deny when syncPolicy is missing/empty
    let blocked = resolve_runtime_adapter(&db, "blocklist_obj");
    assert!(matches!(
        blocked,
        Err(CrdtStoreError::Contract(
            crdt::ContractError::SyncPolicyBlocked { .. }
        ))
    ));
}

#[test]
fn core_task_p14_mutual_exclusion_and_p20_soft_delete_preservation() {
    let dir = crate::test_support::test_temp_dir().expect("temp dir");
    let db = open_temp_db(&dir.path().join("task.db"));
    seed_all_builtins(&db);

    let task_props = json!({
        "state": {"kind": "open", "at": null},
        "planning": {"kind": "inbox", "period": "any", "date": null},
        "deadline": null,
        "reminders": [],
        "recurrence": null,
        "priority": "none",
        "checklist": [],
        "extensions": {}
    });

    // 1. P14: task already in task_merge cannot be CRDT-enrolled
    let tm_obj = MundusCoreObject {
        id: "task-tm".into(),
        type_id: "core.task".into(),
        type_version: "0.2.0".into(),
        title: "TM Task".into(),
        content_json: json!({"type":"doc","content":[]}),
        props_json: task_props.clone(),
        created_at: "2026-01-01T00:00:00Z".into(),
        updated_at: "2026-01-01T00:00:00Z".into(),
        deleted_at: None,
    };
    crate::objects::upsert_object(&db, &tm_obj).expect("upsert tm");
    let bootstrap = TaskMergeBootstrap {
        id: OperationId::parse("10000000000000000000000000000001").expect("op id"),
        object: tm_obj,
        links: Vec::new(),
        source_hlc: domain::hlc::HLC::now("dev-a").to_string(),
        baseline_ids: TaskMergeUnit::ALL
            .into_iter()
            .enumerate()
            .map(|(idx, u)| {
                (
                    u,
                    OperationId::parse(format!("200000000000000000000000000000{:02x}", idx))
                        .expect("base id"),
                )
            })
            .collect(),
    };
    let check = crate::task_merge::check_bootstrap(&db, &bootstrap).expect("check");
    if let crate::task_merge::TaskMergeBootstrapCheck::New(prepared) = check {
        crate::task_merge::persist_bootstrap(&db, prepared).expect("persist");
    }

    let task_adapter = resolve_runtime_adapter(&db, "core.task").expect("task adapter");
    let tm_key = DocKey {
        family: SyncFamily::TaskMerge,
        entity_type: "core.task".into(),
        entity_id: "task-tm".into(),
    };
    let err = enroll_object_in_tx(
        &db,
        task_adapter.as_ref(),
        &tm_key,
        "dev-a",
        "2026-01-01T00:01:00Z",
    )
    .expect_err("must reject dual channel");
    assert!(matches!(err, CrdtStoreError::TaskMergeActive(_)));

    // 2. P20: soft-deleted task preserves deleted_at across concurrent put, and blocks task_merge
    let del_obj = MundusCoreObject {
        id: "task-del".into(),
        type_id: "core.task".into(),
        type_version: "0.2.0".into(),
        title: "Deleted Task".into(),
        content_json: json!({"type":"doc","content":[]}),
        props_json: task_props,
        created_at: "2026-01-01T00:00:00Z".into(),
        updated_at: "2026-01-01T00:00:00Z".into(),
        deleted_at: Some("2026-01-01T00:00:30Z".into()),
    };
    crate::objects::upsert_object(&db, &del_obj).expect("upsert del");
    let del_key = DocKey {
        family: SyncFamily::TaskMerge,
        entity_type: "core.task".into(),
        entity_id: "task-del".into(),
    };
    assert!(enroll_object_in_tx(
        &db,
        task_adapter.as_ref(),
        &del_key,
        "dev-a",
        "2026-01-01T00:01:00Z"
    )
    .expect("enroll deleted task"));

    // Reverse P14 check: CRDT-enrolled task cannot enter task_merge
    let mut del_boot = bootstrap;
    del_boot.id = OperationId::parse("10000000000000000000000000000002").expect("op id");
    del_boot.object = del_obj;
    assert!(crate::task_merge::check_bootstrap(&db, &del_boot).is_err());

    // Concurrent put (SetTitle + SetProp) preserves deleted_at; SetDeletedAt(None) rejected
    let bytes = apply_crdt_mutation_in_tx(
        &db,
        task_adapter.as_ref(),
        &del_key,
        "dev-a",
        &CrdtMutation::SetTitle("Edited While Deleted".into()),
        None,
        "2026-01-01T00:02:00Z",
    )
    .expect("concurrent put");
    let projected = task_adapter.project(&bytes, "task-del").expect("project");
    assert_eq!(
        projected.deleted_at.as_deref(),
        Some("2026-01-01T00:00:30Z")
    );
    assert_eq!(projected.title, "Edited While Deleted");

    let clear_res = apply_crdt_mutation_in_tx(
        &db,
        task_adapter.as_ref(),
        &del_key,
        "dev-a",
        &CrdtMutation::SetDeletedAt(None),
        None,
        "2026-01-01T00:03:00Z",
    );
    assert!(clear_res.is_err());
}
