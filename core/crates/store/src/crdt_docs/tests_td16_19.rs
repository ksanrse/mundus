use super::tests::{insert_object_row, open_temp_db, tag_adapter, tag_key};
use super::*;
use crdt::{CrdtMutation, CrdtTypeAdapter};

#[test]
fn td15_chunked_over_1mib_transfer_and_ack_after_whole() {
    let dir = crate::test_support::test_temp_dir().expect("temp dir");
    let db_a = open_temp_db(&dir.path().join("a.db"));
    let db_b = open_temp_db(&dir.path().join("b.db"));
    let adapter = tag_adapter();
    let key = tag_key("tag-big");

    insert_object_row(&db_a, "tag-big", "core.tag", "Small", "small");
    enroll_object_in_tx(&db_a, &adapter, &key, "dev-a", "2026-01-01T00:01:00Z").expect("enroll");

    let big_title = "x".repeat(1_200_000);
    apply_crdt_mutation_in_tx(
        &db_a,
        &adapter,
        &key,
        "dev-a",
        &CrdtMutation::SetTitle(big_title.clone()),
        None,
        "2026-01-01T00:02:00Z",
    )
    .expect("mutate big");

    let batches = prepare_outbound_batches(&db_a, "dev-b", &key, 256 * 1024).expect("batches");
    assert!(batches.iter().any(|b| b.chunk.is_some()));

    let mut applied_count = 0;
    for batch in &batches {
        let outcome = apply_inbound_am_changes_in_tx(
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
            "2026-01-01T00:03:00Z",
        )
        .expect("apply chunk");
        match outcome {
            InboundApplyOutcome::Applied { through_heads } => {
                applied_count += 1;
                assert!(advance_confirmed_heads_in_tx(
                    &db_a,
                    "dev-b",
                    &key,
                    &through_heads,
                    Some(&batch.digest),
                    "2026-01-01T00:03:01Z",
                )
                .expect("ack"));
            }
            InboundApplyOutcome::BufferedChunk => {}
            InboundApplyOutcome::RejectedBadDigest => panic!("unexpected bad digest"),
        }
    }
    assert!(applied_count >= 1);
    let doc_b = load_doc(&db_b, &key).expect("load b").expect("doc b");
    let proj_b = adapter
        .project(&doc_b.doc_bytes, "tag-big")
        .expect("proj b");
    assert_eq!(proj_b.title, big_title);
    assert!(prepare_outbound_batches(&db_a, "dev-b", &key, 256 * 1024)
        .expect("empty")
        .is_empty());
}

#[test]
fn td16_to_td19_d3_resolution_guards_and_d5_preserve_deleted() {
    let dir = crate::test_support::test_temp_dir().expect("temp dir");
    let db_a = open_temp_db(&dir.path().join("a.db"));
    let db_b = open_temp_db(&dir.path().join("b.db"));
    let adapter = tag_adapter();
    let key = tag_key("tag-res");

    insert_object_row(&db_a, "tag-res", "core.tag", "Init", "init");
    enroll_object_in_tx(&db_a, &adapter, &key, "dev-a", "2026-01-01T00:01:00Z").expect("enroll");

    let init_b = prepare_outbound_batches(&db_a, "dev-b", &key, 65_536).expect("init b");
    apply_inbound_am_changes_in_tx(
        &db_b,
        &adapter,
        "dev-a",
        &key,
        "dev-b",
        &init_b[0].base_heads,
        &init_b[0].through_heads,
        &init_b[0].changes,
        &init_b[0].digest,
        None,
        "2026-01-01T00:01:01Z",
    )
    .expect("apply init");
    advance_confirmed_heads_in_tx(
        &db_a,
        "dev-b",
        &key,
        &init_b[0].through_heads,
        Some(&init_b[0].digest),
        "2026-01-01T00:01:02Z",
    )
    .expect("ack init");

    apply_crdt_mutation_in_tx(
        &db_a,
        &adapter,
        &key,
        "dev-a",
        &CrdtMutation::SetTitle("Choice A".into()),
        None,
        "2026-01-01T00:02:00Z",
    )
    .expect("mutate a");
    apply_crdt_mutation_in_tx(
        &db_b,
        &adapter,
        &key,
        "dev-b",
        &CrdtMutation::SetTitle("Choice B".into()),
        None,
        "2026-01-01T00:02:00Z",
    )
    .expect("mutate b");

    let b_out = prepare_outbound_batches(&db_b, "dev-a", &key, 65_536).expect("b out");
    apply_inbound_am_changes_in_tx(
        &db_a,
        &adapter,
        "dev-b",
        &key,
        "dev-a",
        &b_out[0].base_heads,
        &b_out[0].through_heads,
        &b_out[0].changes,
        &b_out[0].digest,
        None,
        "2026-01-01T00:02:01Z",
    )
    .expect("apply b");

    let doc_a = load_doc(&db_a, &key).expect("load a").expect("doc a");
    let digest = adapter
        .conflict_sets(&doc_a.doc_bytes)
        .expect("conflicts")
        .into_iter()
        .find(|c| c.unit == "title")
        .expect("title conflict")
        .digest;

    let stale_err = apply_crdt_mutation_in_tx(
        &db_a,
        &adapter,
        &key,
        "dev-a",
        &CrdtMutation::ResolveConflict {
            conflict_digest:
                "sha256:0000000000000000000000000000000000000000000000000000000000000000".into(),
            resolution_id: "res-stale".into(),
            intent_id: "int-1".into(),
            seen_variant_digests: vec!["v1".into()],
            choice: "Choice A".into(),
            actor: "dev-a".into(),
            at: "2026-01-01T00:03:00Z".into(),
        },
        Some(&digest),
        "2026-01-01T00:03:00Z",
    )
    .expect_err("stale digest must fail closed");
    assert!(matches!(
        stale_err,
        CrdtStoreError::StaleConflictDigest { .. }
    ));

    apply_crdt_mutation_in_tx(
        &db_a,
        &adapter,
        &key,
        "dev-a",
        &CrdtMutation::ResolveConflict {
            conflict_digest: digest.clone(),
            resolution_id: "res-1".into(),
            intent_id: "int-1".into(),
            seen_variant_digests: vec!["v1".into(), "v2".into()],
            choice: "Choice A".into(),
            actor: "dev-a".into(),
            at: "2026-01-01T00:03:01Z".into(),
        },
        Some(&digest),
        "2026-01-01T00:03:01Z",
    )
    .expect("resolve");

    apply_crdt_mutation_in_tx(
        &db_a,
        &adapter,
        &key,
        "dev-a",
        &CrdtMutation::SetDeletionIntent {
            state: "delete_requested".into(),
            deleted_at: Some("2026-01-01T00:04:00Z".into()),
            actor: "dev-a".into(),
            at: "2026-01-01T00:04:00Z".into(),
            reason: "delete".into(),
        },
        None,
        "2026-01-01T00:04:00Z",
    )
    .expect("soft delete");
    apply_crdt_mutation_in_tx(
        &db_a,
        &adapter,
        &key,
        "dev-a",
        &CrdtMutation::SetTitle("Edited Deleted".into()),
        None,
        "2026-01-01T00:04:01Z",
    )
    .expect("inner edit");
    let row = crate::objects::get_object(&db_a, "tag-res")
        .expect("get obj")
        .expect("obj row");
    assert_eq!(row.title, "Edited Deleted");
    assert_eq!(row.deleted_at.as_deref(), Some("2026-01-01T00:04:00Z"));
}
