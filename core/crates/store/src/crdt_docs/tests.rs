use super::enroll::actor_hex_for_device;
use super::*;
use crate::content_files::{collect_unneeded, referenced_files, ContentFiles};
use crdt::{CrdtMutation, CrdtTypeAdapter, ObjectTypeAdapter, SyncFamily};
use domain::r#type::TypeRegistration;
use domain::types::{MundusCoreObject, VersionVector};
use rusqlite::Connection;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

pub(super) fn tag_registration() -> TypeRegistration {
    let schema_json = serde_json::json!({
        "type": "object",
        "additionalProperties": false,
        "required": ["slug"],
        "properties": { "slug": { "type": "string" } }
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

    TypeRegistration {
        type_id: "core.tag".into(),
        name: "Tag".into(),
        version: "0.1.0".into(),
        owner_kind: "core".into(),
        owner_id: None,
        base_type_id: None,
        schema_json,
        ui_schema_json: "{}".into(),
        content_contract_json: r#"{"mimeType":"application/json"}"#.into(),
        relations_json: serde_json::json!([{ "type": "related", "targetTypeId": "core.tag" }])
            .to_string(),
        sync_policy_json,
        schema_hash,
        aliases: Vec::new(),
        status: "active".into(),
        created_at: "2026-01-01T00:00:00Z".into(),
    }
}

pub(super) fn tag_adapter() -> ObjectTypeAdapter {
    ObjectTypeAdapter::from_type_registration(&tag_registration(), &BTreeMap::new(), Vec::new())
        .expect("tag adapter")
}

pub(super) fn seed_type_row(conn: &Connection, reg: &TypeRegistration) {
    conn.execute(
        concat!(
            "INSERT OR IGNORE INTO object_types (",
            "id, name, schema_json, ui_schema_json, created_at, updated_at, ",
            "system_locked, current_version",
            ") VALUES (?1, ?2, ?3, ?4, '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z', 1, ?5)"
        ),
        rusqlite::params![
            reg.type_id,
            reg.name,
            reg.schema_json,
            reg.ui_schema_json,
            reg.version
        ],
    )
    .expect("insert object_type");
}

pub(super) fn insert_object_row(
    conn: &Connection,
    id: &str,
    type_id: &str,
    title: &str,
    slug: &str,
) {
    let obj = MundusCoreObject {
        id: id.into(),
        type_id: type_id.into(),
        type_version: "0.1.0".into(),
        title: title.into(),
        content_json: serde_json::json!({}),
        props_json: serde_json::json!({ "slug": slug }),
        created_at: "2026-01-01T00:00:00Z".into(),
        updated_at: "2026-01-01T00:00:00Z".into(),
        deleted_at: None,
    };
    crate::objects::upsert_object(conn, &obj).expect("upsert object");
}

pub(super) fn open_temp_db(path: &std::path::Path) -> Connection {
    let conn = Connection::open(path).expect("open db");
    conn.execute_batch("PRAGMA foreign_keys = ON;")
        .expect("fk on");
    crate::open::init_schema(&conn).expect("init_schema");
    seed_type_row(&conn, &tag_registration());
    conn
}

pub(super) fn tag_key(id: &str) -> DocKey {
    DocKey {
        family: SyncFamily::Object,
        entity_type: "object".into(),
        entity_id: id.into(),
    }
}

#[test]
fn sqlite_persistence_across_reopen_actor_mismatch_and_lww_exclusion() {
    let dir = crate::test_support::test_temp_dir().expect("temp dir");
    let db_path = dir.path().join("ark.db");
    let adapter = tag_adapter();
    let key = tag_key("tag-1");

    {
        let conn = open_temp_db(&db_path);
        insert_object_row(&conn, "tag-1", "core.tag", "Rust", "rust");
        insert_object_row(&conn, "tag-lww", "core.tag", "LWW", "lww");
        assert!(
            enroll_object_in_tx(&conn, &adapter, &key, "dev-a", "2026-01-01T00:01:00Z")
                .expect("enroll")
        );

        apply_crdt_mutation_in_tx(
            &conn,
            &adapter,
            &key,
            "dev-a",
            &CrdtMutation::SetTitle("Rust Lang".into()),
            None,
            "2026-01-01T00:02:00Z",
        )
        .expect("mutate");

        let entities = crate::sync_entities::collect_entities_page(
            &conn,
            &VersionVector::new(),
            "dev-a",
            0,
            100,
        )
        .expect("collect entities");
        assert!(entities.iter().any(|e| e.id == "tag-lww"));
        assert!(!entities.iter().any(|e| e.id == "tag-1"));
    }

    let conn = open_temp_db(&db_path);
    let loaded = load_doc(&conn, &key).expect("load").expect("present");
    assert_eq!(loaded.actor_hex, actor_hex_for_device("dev-a"));
    assert!(!loaded.heads.is_empty());

    let err = save_doc_in_tx(
        &conn,
        &key,
        &actor_hex_for_device("dev-b"),
        &loaded.doc_bytes,
        None,
        "0.1.0",
        &adapter.registration().schema_hash,
        "dev-b",
        "2026-01-01T00:03:00Z",
    )
    .expect_err("actor mismatch must fail closed");
    assert!(matches!(err, CrdtStoreError::ActorMismatch { .. }));
}

#[test]
fn td8_two_independent_dbs_converge_and_reject_corrupt_digest() {
    let dir = crate::test_support::test_temp_dir().expect("temp dir");
    let db_a = open_temp_db(&dir.path().join("a.db"));
    let db_b = open_temp_db(&dir.path().join("b.db"));
    let adapter = tag_adapter();
    let key = tag_key("tag-ind");

    insert_object_row(&db_a, "tag-ind", "core.tag", "Alpha", "alpha");
    insert_object_row(&db_b, "tag-ind", "core.tag", "Beta", "beta");
    assert!(
        enroll_object_in_tx(&db_a, &adapter, &key, "dev-a", "2026-01-01T00:01:00Z")
            .expect("enroll a")
    );
    assert!(
        enroll_object_in_tx(&db_b, &adapter, &key, "dev-b", "2026-01-01T00:01:00Z")
            .expect("enroll b")
    );

    let a_batches = prepare_outbound_batches(&db_a, "dev-b", &key, 65_536).expect("batches a");
    assert_eq!(a_batches.len(), 1);
    let batch = &a_batches[0];

    let rejected = apply_inbound_am_changes_in_tx(
        &db_b,
        &adapter,
        "dev-a",
        &key,
        "dev-b",
        &batch.base_heads,
        &batch.through_heads,
        &batch.changes,
        "sha256:0000000000000000000000000000000000000000000000000000000000000000",
        batch.chunk.as_ref(),
        "2026-01-01T00:02:00Z",
    )
    .expect("reject corrupt");
    assert_eq!(rejected, InboundApplyOutcome::RejectedBadDigest);
    assert!(confirmed_heads(&db_b, "dev-a", &key)
        .expect("confirmed")
        .is_empty());

    let applied = apply_inbound_am_changes_in_tx(
        &db_b,
        &adapter,
        "dev-a",
        &key,
        "dev-b",
        &batch.base_heads,
        &batch.through_heads,
        &batch.changes,
        &batch.digest,
        batch.chunk.as_ref(),
        "2026-01-01T00:02:00Z",
    )
    .expect("apply a->b");
    assert!(matches!(applied, InboundApplyOutcome::Applied { .. }));
    assert!(advance_confirmed_heads_in_tx(
        &db_a,
        "dev-b",
        &key,
        &batch.through_heads,
        Some(&batch.digest),
        "2026-01-01T00:02:01Z",
    )
    .expect("ack a"));

    let b_batches = prepare_outbound_batches(&db_b, "dev-a", &key, 65_536).expect("batches b");
    assert_eq!(b_batches.len(), 1);
    let b_applied = apply_inbound_am_changes_in_tx(
        &db_a,
        &adapter,
        "dev-b",
        &key,
        "dev-a",
        &b_batches[0].base_heads,
        &b_batches[0].through_heads,
        &b_batches[0].changes,
        &b_batches[0].digest,
        b_batches[0].chunk.as_ref(),
        "2026-01-01T00:03:00Z",
    )
    .expect("apply b->a");
    assert!(matches!(b_applied, InboundApplyOutcome::Applied { .. }));
    assert!(advance_confirmed_heads_in_tx(
        &db_b,
        "dev-a",
        &key,
        &b_batches[0].through_heads,
        Some(&b_batches[0].digest),
        "2026-01-01T00:03:01Z",
    )
    .expect("ack b"));

    let doc_a = load_doc(&db_a, &key).expect("load a").expect("doc a");
    let doc_b = load_doc(&db_b, &key).expect("load b").expect("doc b");
    assert_eq!(doc_a.heads, doc_b.heads);
    assert_eq!(
        adapter
            .canonical_dump(&doc_a.doc_bytes, "tag-ind")
            .expect("dump a"),
        adapter
            .canonical_dump(&doc_b.doc_bytes, "tag-ind")
            .expect("dump b")
    );
    assert!(prepare_outbound_batches(&db_a, "dev-b", &key, 65_536)
        .expect("empty a")
        .is_empty());
    assert!(prepare_outbound_batches(&db_b, "dev-a", &key, 65_536)
        .expect("empty b")
        .is_empty());
}

#[test]
fn a_file_reference_delivered_by_automerge_is_found_among_changed_objects() {
    let dir = crate::test_support::test_temp_dir().expect("temp dir");
    let db_a = open_temp_db(&dir.path().join("a.db"));
    let db_b = open_temp_db(&dir.path().join("b.db"));
    let adapter = tag_adapter();
    let key = tag_key("tag-file");
    let reference = format!("mundus://image/{}", "a".repeat(64));
    for (db, device) in [(&db_a, "dev-a"), (&db_b, "dev-b")] {
        insert_object_row(db, "tag-file", "core.tag", "File", &reference);
        enroll_object_in_tx(db, &adapter, &key, device, "2026-01-01T00:01:00Z").expect("enroll");
    }
    let (_, cursor, _) = referenced_files(&db_b, None).expect("full scan");
    let batch = &prepare_outbound_batches(&db_a, "dev-b", &key, 65_536).expect("batches")[0];
    apply_inbound_am_changes_in_tx(
        &db_b,
        &adapter,
        "dev-a",
        &key,
        "dev-b",
        &batch.base_heads,
        &batch.through_heads,
        &batch.changes,
        &batch.digest,
        batch.chunk.as_ref(),
        "2026-01-01T00:02:00Z",
    )
    .expect("apply");

    let (found, _, full) = referenced_files(&db_b, Some(cursor)).expect("changed objects");
    assert!(!full);
    assert_eq!(found.len(), 1);
}

#[test]
fn a_file_an_automerge_conflict_can_bring_back_is_not_removed() {
    let dir = crate::test_support::test_temp_dir().expect("temp dir");
    let db_a = open_temp_db(&dir.path().join("a.db"));
    let db_b = open_temp_db(&dir.path().join("b.db"));
    let db_path = dir.path().join("b.db");
    let files = ContentFiles::beside_database(&db_path).expect("file store");
    let adapter = tag_adapter();
    let key = tag_key("tag-file");
    let mut stored = Vec::new();
    for (db, device) in [(&db_a, "dev-a"), (&db_b, "dev-b")] {
        let mut pending = files.begin().expect("begin");
        pending.write(device.as_bytes()).expect("write");
        let hash = pending.commit().expect("commit").hash;
        let reference = format!("mundus://image/{hash}");
        stored.push(hash);
        insert_object_row(db, "tag-file", "core.tag", "File", &reference);
        enroll_object_in_tx(db, &adapter, &key, device, "2026-01-01T00:01:00Z").expect("enroll");
    }
    let batch = &prepare_outbound_batches(&db_a, "dev-b", &key, 65_536).expect("batches")[0];
    apply_inbound_am_changes_in_tx(
        &db_b,
        &adapter,
        "dev-a",
        &key,
        "dev-b",
        &batch.base_heads,
        &batch.through_heads,
        &batch.changes,
        &batch.digest,
        batch.chunk.as_ref(),
        "2026-01-01T00:02:00Z",
    )
    .expect("apply");

    let shown = referenced_files(&db_b, None).expect("scan").0;
    assert_eq!(shown.len(), 1, "only one of the two values is shown");
    let start = std::time::SystemTime::now();
    for day in 0..40 {
        let now = start + std::time::Duration::from_secs(day * 24 * 60 * 60);
        collect_unneeded(&db_b, &files, now, &mut |_| {}).expect("pass");
    }
    assert!(stored.iter().all(|hash| files.path(hash).exists()));
}
