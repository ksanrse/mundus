use super::tests::{insert_object_row, open_temp_db, seed_type_row, tag_adapter, tag_key};
use super::*;
use crdt::{CrdtMutation, CrdtTypeAdapter, ObjectTypeAdapter, SyncFamily};
use domain::r#type::TypeRegistration;
use domain::types::MundusCoreObject;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashSet};

#[test]
fn td9_quarantine_bad_apple_isolates_enroll_failure() {
    let dir = crate::test_support::test_temp_dir().expect("temp dir");
    let db = open_temp_db(&dir.path().join("q.db"));
    let adapter = tag_adapter();

    insert_object_row(&db, "tag-good", "core.tag", "Good", "good");
    let bad_obj = MundusCoreObject {
        id: "tag-bad".into(),
        type_id: "core.tag".into(),
        type_version: "0.1.0".into(),
        title: "Bad".into(),
        content_json: serde_json::json!({}),
        props_json: serde_json::json!({}),
        created_at: "2026-01-01T00:00:00Z".into(),
        updated_at: "2026-01-01T00:00:00Z".into(),
        deleted_at: None,
    };
    crate::objects::upsert_object(&db, &bad_obj).expect("upsert bad");

    assert!(!enroll_object_in_tx(
        &db,
        &adapter,
        &tag_key("tag-bad"),
        "dev-a",
        "2026-01-01T00:01:00Z"
    )
    .expect("bad quarantined"));
    assert!(enroll_object_in_tx(
        &db,
        &adapter,
        &tag_key("tag-good"),
        "dev-a",
        "2026-01-01T00:01:00Z"
    )
    .expect("good enrolled"));

    assert!(
        crate::objects::get_migration_quarantine_fields_json(&db, "tag-bad", "crdt-phase1")
            .expect("quarantine read")
            .is_some()
    );
    assert!(load_doc(&db, &tag_key("tag-bad"))
        .expect("load bad")
        .is_none());
    assert!(load_doc(&db, &tag_key("tag-good"))
        .expect("load good")
        .is_some());
}

#[test]
fn td10_confirmed_heads_survive_restart_and_retry_is_idempotent() {
    let dir = crate::test_support::test_temp_dir().expect("temp dir");
    let path_a = dir.path().join("a.db");
    let path_b = dir.path().join("b.db");
    let adapter = tag_adapter();
    let key = tag_key("tag-10");

    {
        let db_a = open_temp_db(&path_a);
        let db_b = open_temp_db(&path_b);
        insert_object_row(&db_a, "tag-10", "core.tag", "Start", "start");
        enroll_object_in_tx(&db_a, &adapter, &key, "dev-a", "2026-01-01T00:01:00Z")
            .expect("enroll");
        let b1 = prepare_outbound_batches(&db_a, "dev-b", &key, 65_536).expect("batches");
        apply_inbound_am_changes_in_tx(
            &db_b,
            &adapter,
            "dev-a",
            &key,
            "dev-b",
            &b1[0].base_heads,
            &b1[0].through_heads,
            &b1[0].changes,
            &b1[0].digest,
            None,
            "2026-01-01T00:02:00Z",
        )
        .expect("apply");
    }

    let db_a = open_temp_db(&path_a);
    let db_b = open_temp_db(&path_b);

    let bogus_head = base64::engine::Engine::encode(
        &base64::engine::general_purpose::URL_SAFE_NO_PAD,
        [9u8; 32],
    );
    assert!(!advance_confirmed_heads_in_tx(
        &db_a,
        "dev-b",
        &key,
        &[bogus_head],
        None,
        "2026-01-01T00:03:00Z"
    )
    .expect("ignore bogus"));

    let retry = prepare_outbound_batches(&db_a, "dev-b", &key, 65_536).expect("retry");
    assert_eq!(retry.len(), 1);
    apply_inbound_am_changes_in_tx(
        &db_b,
        &adapter,
        "dev-a",
        &key,
        "dev-b",
        &retry[0].base_heads,
        &retry[0].through_heads,
        &retry[0].changes,
        &retry[0].digest,
        None,
        "2026-01-01T00:04:00Z",
    )
    .expect("idempotent retry");
    assert!(advance_confirmed_heads_in_tx(
        &db_a,
        "dev-b",
        &key,
        &retry[0].through_heads,
        Some(&retry[0].digest),
        "2026-01-01T00:04:01Z",
    )
    .expect("ack"));

    assert!(prepare_outbound_batches(&db_a, "dev-b", &key, 65_536)
        .expect("empty")
        .is_empty());
}
fn time_entry_adapter() -> ObjectTypeAdapter {
    let schema_json = serde_json::json!({
        "type": "object",
        "additionalProperties": false,
        "properties": { "taskId": { "type": "string" } }
    })
    .to_string();
    let sync_policy_json = serde_json::json!({
        "scope": "shared",
        "include": ["title", "content", "props", "links", "createdAt", "updatedAt", "deletedAt"],
        "exclude": ["objectLocalState", "secrets"]
    })
    .to_string();
    let mut hasher = Sha256::new();
    hasher.update(schema_json.as_bytes());
    let schema_hash = format!("sha256:{:x}", hasher.finalize());

    let reg = TypeRegistration {
        type_id: "core.time-entry".into(),
        name: "Time Entry".into(),
        version: "0.1.0".into(),
        owner_kind: "core".into(),
        owner_id: None,
        base_type_id: None,
        schema_json,
        ui_schema_json: "{}".into(),
        content_contract_json: "{}".into(),
        relations_json: serde_json::json!([
            { "type": "task", "targetTypeId": "core.task", "path": "props.taskId" }
        ])
        .to_string(),
        sync_policy_json,
        schema_hash,
        aliases: Vec::new(),
        status: "active".into(),
        created_at: "2026-01-01T00:00:00Z".into(),
    };
    ObjectTypeAdapter::from_type_registration(&reg, &BTreeMap::new(), Vec::new())
        .expect("time entry adapter")
}

#[test]
fn td11_to_td14_and_td20_d4_strict_local_sweep() {
    let dir = crate::test_support::test_temp_dir().expect("temp dir");
    let db = open_temp_db(&dir.path().join("d4.db"));
    let adapter = tag_adapter();
    let te_adapter = time_entry_adapter();
    seed_type_row(
        &db,
        &TypeRegistration {
            type_id: "core.time-entry".into(),
            name: "Time Entry".into(),
            version: "0.1.0".into(),
            owner_kind: "core".into(),
            owner_id: None,
            base_type_id: None,
            schema_json: "{}".into(),
            ui_schema_json: "{}".into(),
            content_contract_json: "{}".into(),
            relations_json: "[]".into(),
            sync_policy_json: "{}".into(),
            schema_hash: te_adapter.registration().schema_hash.clone(),
            aliases: Vec::new(),
            status: "active".into(),
            created_at: "2026-01-01T00:00:00Z".into(),
        },
    );

    let key = tag_key("tag-src");
    insert_object_row(&db, "tag-src", "core.tag", "Source", "src");
    enroll_object_in_tx(&db, &adapter, &key, "dev-a", "2026-01-01T00:01:00Z").expect("enroll");

    let linked = apply_crdt_mutation_in_tx(
        &db,
        &adapter,
        &key,
        "dev-a",
        &CrdtMutation::AddLink {
            rel: "related".into(),
            target: "tag-target".into(),
        },
        None,
        "2026-01-01T00:02:00Z",
    )
    .expect("add link");
    let heads_before = load_doc(&db, &key).expect("load").expect("doc").heads;

    let marks_pending = sweep_references_in_tx(
        &db,
        &adapter,
        &key,
        &linked,
        "dev-a",
        &HashSet::new(),
        "2026-01-01T00:02:01Z",
    )
    .expect("sweep pending");
    assert_eq!(marks_pending.len(), 1);
    assert_eq!(marks_pending[0].status, LocalAbsentStatus::AbsentPending);
    assert_eq!(
        load_doc(&db, &key).expect("load").expect("doc").heads,
        heads_before
    );

    let excluded = HashSet::from(["tag-target".to_string()]);
    let marks_policy = sweep_references_in_tx(
        &db,
        &adapter,
        &key,
        &linked,
        "dev-a",
        &excluded,
        "2026-01-01T00:02:02Z",
    )
    .expect("sweep policy");
    assert_eq!(marks_policy[0].status, LocalAbsentStatus::AbsentPolicy);

    insert_object_row(&db, "tag-target", "core.tag", "Target", "target");
    let marks_cleared = sweep_references_in_tx(
        &db,
        &adapter,
        &key,
        &linked,
        "dev-a",
        &HashSet::new(),
        "2026-01-01T00:03:00Z",
    )
    .expect("sweep cleared");
    assert!(marks_cleared.is_empty());

    let te_obj = MundusCoreObject {
        id: "te-1".into(),
        type_id: "core.time-entry".into(),
        type_version: "0.1.0".into(),
        title: "Work".into(),
        content_json: serde_json::json!({}),
        props_json: serde_json::json!({ "taskId": "task-missing" }),
        created_at: "2026-01-01T00:00:00Z".into(),
        updated_at: "2026-01-01T00:00:00Z".into(),
        deleted_at: None,
    };
    crate::objects::upsert_object(&db, &te_obj).expect("upsert te");
    let te_key = DocKey {
        family: SyncFamily::Object,
        entity_type: "object".into(),
        entity_id: "te-1".into(),
    };
    enroll_object_in_tx(&db, &te_adapter, &te_key, "dev-a", "2026-01-01T00:04:00Z")
        .expect("enroll te");
    let te_doc = load_doc(&db, &te_key).expect("load te").expect("te doc");
    let te_marks = sweep_references_in_tx(
        &db,
        &te_adapter,
        &te_key,
        &te_doc.doc_bytes,
        "dev-a",
        &HashSet::new(),
        "2026-01-01T00:04:01Z",
    )
    .expect("sweep te");
    assert_eq!(te_marks.len(), 1);
    assert_eq!(te_marks[0].representation, AbsenceRepresentation::PropsRef);
    assert_eq!(te_marks[0].status, LocalAbsentStatus::AbsentPending);
}
