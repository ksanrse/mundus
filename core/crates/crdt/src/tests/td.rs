use super::{merge_docs, tag_adapter, tag_payload};
use crate::{CrdtMutation, CrdtTypeAdapter};

#[test]
fn td1_to_td7_d1_d2_d3_d5_contracts() {
    let adapter = tag_adapter();
    let base = adapter
        .seed(&tag_payload("tag-td", "Initial", None), "dev-a")
        .expect("seed");

    // TD-1 / D2: fieldIntent stored in _service outside closed user props
    let with_intent = adapter
        .apply_mutation(
            &base,
            "dev-a",
            &CrdtMutation::SetFieldIntent {
                unit_path: "title".into(),
                intent: "rename".into(),
                actor: "dev-a".into(),
                at: "2026-01-01T00:01:00Z".into(),
                status: "open".into(),
            },
        )
        .expect("field intent");
    let dump = adapter
        .canonical_dump(&with_intent, "tag-td")
        .expect("dump");
    assert_eq!(dump["service"]["fieldIntents"]["title"]["status"], "open");

    // TD-2 / TD-3 / D3: concurrent title edits -> conflict_sets + ResolveConflict validation
    let a = adapter
        .apply_mutation(&base, "dev-a", &CrdtMutation::SetTitle("Title A".into()))
        .expect("title A");
    let b = adapter
        .apply_mutation(&base, "dev-b", &CrdtMutation::SetTitle("Title B".into()))
        .expect("title B");
    let merged = merge_docs(&a, &b);
    let conflicts = adapter.conflict_sets(&merged).expect("conflicts");
    let title_c = conflicts
        .iter()
        .find(|c| c.unit == "title")
        .expect("title conflict");
    assert_eq!(title_c.variants.len(), 2);

    // Missing intentId or seenVariantDigests must fail closed
    assert!(adapter
        .apply_mutation(
            &merged,
            "dev-a",
            &CrdtMutation::ResolveConflict {
                conflict_digest: title_c.digest.clone(),
                resolution_id: "res-1".into(),
                intent_id: String::new(),
                seen_variant_digests: vec!["v1".into()],
                choice: "Title A".into(),
                actor: "dev-a".into(),
                at: "2026-01-01T00:02:00Z".into(),
            },
        )
        .is_err());

    let resolved = adapter
        .apply_mutation(
            &merged,
            "dev-a",
            &CrdtMutation::ResolveConflict {
                conflict_digest: title_c.digest.clone(),
                resolution_id: "res-1".into(),
                intent_id: "intent-1".into(),
                seen_variant_digests: vec!["v1".into(), "v2".into()],
                choice: "Title A".into(),
                actor: "dev-a".into(),
                at: "2026-01-01T00:02:00Z".into(),
            },
        )
        .expect("resolve");
    let res_dump = adapter.canonical_dump(&resolved, "tag-td").expect("dump");
    assert_eq!(
        res_dump["service"]["resolution"][&title_c.digest][0]["intentId"],
        "intent-1"
    );

    // TD-4: links round-trip
    let linked = adapter
        .apply_mutation(
            &base,
            "dev-a",
            &CrdtMutation::AddLink {
                rel: "related".into(),
                target: "tag-2".into(),
            },
        )
        .expect("add link");
    assert_eq!(
        adapter.project(&linked, "tag-td").expect("proj").links["related"],
        vec!["tag-2".to_string()]
    );

    // TD-5 / TD-6 / TD-7 / D1 / D5: inner edit inside soft-deleted object preserves deletedAt
    let deleted = adapter
        .apply_mutation(
            &base,
            "dev-a",
            &CrdtMutation::SetDeletionIntent {
                state: "delete_requested".into(),
                deleted_at: Some("2026-01-01T00:03:00Z".into()),
                actor: "dev-a".into(),
                at: "2026-01-01T00:03:00Z".into(),
                reason: "user_delete".into(),
            },
        )
        .expect("soft delete");
    let inner_edited = adapter
        .apply_mutation(
            &deleted,
            "dev-b",
            &CrdtMutation::SetTitle("Edited While Deleted".into()),
        )
        .expect("inner edit");
    let proj_del = adapter.project(&inner_edited, "tag-td").expect("project");
    assert_eq!(proj_del.title, "Edited While Deleted");
    assert_eq!(proj_del.deleted_at.as_deref(), Some("2026-01-01T00:03:00Z"));
    let dump_del = adapter
        .canonical_dump(&inner_edited, "tag-td")
        .expect("dump");
    assert_eq!(dump_del["service"]["deletion"]["state"], "delete_requested");
}
