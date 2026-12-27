use crate::contract::{CanonicalPayload, CrdtMutation, CrdtTypeAdapter, SyncFamily};
use crate::object_adapter::ObjectTypeAdapter;
use crate::usage_adapter::{
    parse_usage_day_doc_id, usage_day_doc_id, UsageDayAdapter, UsageDaySpanOp, UsageEventAdapter,
    UsageProjectionBatcher, UsageSessionAdapter, USAGE_MAX_WIRE_BATCH_BYTES,
    USAGE_PROJECTION_BATCH_SECS,
};
use automerge::AutoCommit;
use domain::r#type::TypeRegistration;
use serde_json::json;
use std::collections::BTreeMap;
use std::time::Instant;

#[test]
fn usage_day_ad2_single_writer_append_only_and_60s_batching() {
    let adapter = UsageDayAdapter::new();
    assert_eq!(adapter.registration().family, SyncFamily::Sequenced);
    let doc_id = usage_day_doc_id("dev-a", "2026-12-26");
    assert_eq!(doc_id, "usage-day:dev-a:2026-12-26");
    assert_eq!(
        parse_usage_day_doc_id(&doc_id),
        Some(("dev-a", "2026-12-26"))
    );

    let seed = CanonicalPayload {
        id: doc_id.clone(),
        type_id: "usage_day".into(),
        type_version: "1.0.0".into(),
        title: "day".into(),
        content_json: json!({}),
        props_json: json!({
            "deviceId": "dev-a",
            "day": "2026-12-26",
            "originDeviceId": "dev-a",
            "originSeq": 1,
            "hlc": "2026-12-26T00:00:00.000Z-0000-dev-a",
            "payload": { "a": [], "t": [], "s": [] }
        }),
        links: BTreeMap::new(),
        created_at: "2026-12-26T00:00:00Z".into(),
        updated_at: "2026-12-26T00:00:00Z".into(),
        deleted_at: None,
    };
    let mut doc_bytes = adapter.seed(&seed, "dev-a").expect("seed");

    let mut batcher = UsageProjectionBatcher::new(USAGE_PROJECTION_BATCH_SECS);
    batcher.record_source_span(
        UsageDaySpanOp {
            start: 100,
            dur: 30,
            app: "app.code".into(),
            title: "main.rs".into(),
            flags: 1,
            hlc: "2026-12-26T00:00:30.000Z-0000-dev-a".into(),
        },
        1000,
    );
    assert!(!batcher.should_flush(1059));
    assert!(batcher.should_flush(1060));
    batcher.record_source_span(
        UsageDaySpanOp {
            start: 130,
            dur: 30,
            app: "app.term".into(),
            title: "zsh".into(),
            flags: 0,
            hlc: "2026-12-26T00:01:00.000Z-0000-dev-a".into(),
        },
        1060,
    );
    let batch = batcher.drain_ready(1060);
    assert_eq!(batch.len(), 2);

    // Wrong writer rejected (single-writer by construction).
    let wrong = adapter.append_spans_batch(
        &doc_bytes,
        "dev-b",
        Some("dev-b"),
        2,
        "2026-12-26T00:01:00.000Z-0000-dev-b",
        "2026-12-26T00:01:00Z",
        &batch,
    );
    assert!(wrong.is_err());

    doc_bytes = adapter
        .append_spans_batch(
            &doc_bytes,
            "dev-a",
            Some("dev-a"),
            2,
            "2026-12-26T00:01:00.000Z-0000-dev-a",
            "2026-12-26T00:01:00Z",
            &batch,
        )
        .expect("append batch");
    let projected = adapter.project(&doc_bytes, &doc_id).expect("project");
    assert_eq!(
        projected.props_json["payload"]["s"]
            .as_array()
            .expect("spans array")
            .len(),
        2
    );
    assert_eq!(projected.props_json["originSeq"], json!(2));

    doc_bytes = adapter
        .set_compacted_through(&doc_bytes, "dev-a", "2026-12-20T00:00:00Z")
        .expect("compacted");
    assert_eq!(
        UsageDayAdapter::read_compacted_through(&doc_bytes).expect("read compacted"),
        Some("2026-12-20T00:00:00Z".to_string())
    );
}

#[test]
fn usage_conflict_resolution_uses_get_all_and_max_hlc_regardless_of_actor_id() {
    let adapter = UsageSessionAdapter::new();
    let event_adapter = UsageEventAdapter::new();
    assert_eq!(adapter.registration().family, SyncFamily::Sequenced);
    assert!(event_adapter
        .references()
        .iter()
        .any(|r| r.props_path.as_deref() == Some("props.usageSessionId")));

    let seed = CanonicalPayload {
        id: "sess-1".into(),
        type_id: "usage_session".into(),
        type_version: "1.0.0".into(),
        title: "sess".into(),
        content_json: json!({}),
        props_json: json!({
            "originDeviceId": "dev-a",
            "originSeq": 1,
            "hlc": "2026-12-26T00:00:00.000Z-0000-dev-a",
            "windowTitle": "initial"
        }),
        links: BTreeMap::new(),
        created_at: "2026-12-26T00:00:00Z".into(),
        updated_at: "2026-12-26T00:00:00Z".into(),
        deleted_at: None,
    };

    // Run twice with swapped actor IDs to prove max HLC wins, not max(counter, actorId).
    for (actor_older, actor_newer) in [("actor-zzz", "actor-aaa"), ("actor-aaa", "actor-zzz")] {
        let base = adapter.seed(&seed, "seed-actor").expect("seed");
        let bytes_older = adapter
            .apply_mutation(
                &base,
                actor_older,
                &CrdtMutation::SetUsageProp {
                    name: "windowTitle".into(),
                    value: json!("older-hlc-title"),
                    hlc: "2026-12-26T00:00:05.000Z-0000-a".into(),
                },
            )
            .expect("older");
        let bytes_newer = adapter
            .apply_mutation(
                &base,
                actor_newer,
                &CrdtMutation::SetUsageProp {
                    name: "windowTitle".into(),
                    value: json!("newer-hlc-title"),
                    hlc: "2026-12-26T00:00:10.000Z-0000-b".into(),
                },
            )
            .expect("newer");

        let mut am_a = AutoCommit::load(&bytes_older).expect("load a");
        let mut am_b = AutoCommit::load(&bytes_newer).expect("load b");
        am_a.merge(&mut am_b).expect("merge");
        let merged = am_a.save();

        let conflicts = adapter.conflict_sets(&merged).expect("conflicts");
        assert!(conflicts.iter().any(|c| c.unit == "props.windowTitle"));
        let projected = adapter.project(&merged, "sess-1").expect("project");
        assert_eq!(
            projected.props_json["windowTitle"],
            json!("newer-hlc-title")
        );
    }
}

#[test]
fn usage_day_slo_2880_ops_per_day_rebuilds_under_2s_and_under_1mib() {
    let adapter = UsageDayAdapter::new();
    let doc_id = usage_day_doc_id("dev-slo", "2026-12-26");
    let seed = CanonicalPayload {
        id: doc_id.clone(),
        type_id: "usage_day".into(),
        type_version: "1.0.0".into(),
        title: "slo".into(),
        content_json: json!({}),
        props_json: json!({
            "deviceId": "dev-slo",
            "day": "2026-12-26",
            "originDeviceId": "dev-slo",
            "originSeq": 1,
            "hlc": "2026-12-26T00:00:00.000Z-0000-dev-slo",
            "payload": { "a": [], "t": [], "s": [] }
        }),
        links: BTreeMap::new(),
        created_at: "2026-12-26T00:00:00Z".into(),
        updated_at: "2026-12-26T00:00:00Z".into(),
        deleted_at: None,
    };
    let mut doc_bytes = adapter.seed(&seed, "dev-slo").expect("seed");

    // 480 spans * 6 ops/span = 2,880 ops/day, batched into 60s projection commits.
    let mut batcher = UsageProjectionBatcher::new(USAGE_PROJECTION_BATCH_SECS);
    for b in 0..20 {
        for s in 0..24 {
            let i = b * 24 + s;
            batcher.record_source_span(
                UsageDaySpanOp {
                    start: 1_766_700_000 + i * 60,
                    dur: 60,
                    app: format!("app.{}", i % 8),
                    title: format!("window-{}", i % 16),
                    flags: 1,
                    hlc: format!("2026-12-26T00:{:02}:00.000Z-0000-dev-slo", i % 60),
                },
                b * 60,
            );
        }
        let batch = batcher.drain_all();
        let hlc = format!("2026-12-26T00:{:02}:00.000Z-0000-dev-slo", b % 60);
        doc_bytes = adapter
            .append_spans_batch(
                &doc_bytes,
                "dev-slo",
                Some("dev-slo"),
                b + 2,
                &hlc,
                "2026-12-26T08:00:00Z",
                &batch,
            )
            .expect("append");
    }

    let start = Instant::now();
    let projected = adapter.project(&doc_bytes, &doc_id).expect("project");
    let elapsed = start.elapsed();
    assert_eq!(
        projected.props_json["payload"]["s"]
            .as_array()
            .expect("spans array")
            .len(),
        480
    );
    assert!(
        elapsed.as_secs_f64() <= 2.0,
        "hot-doc rebuild took {:?} > 2s SLO",
        elapsed
    );

    let mut am = AutoCommit::load(&doc_bytes).expect("load");
    let wire_bytes: usize = am
        .get_changes(&[])
        .iter()
        .map(|c| c.raw_bytes().len())
        .sum();
    assert!(
        wire_bytes <= USAGE_MAX_WIRE_BATCH_BYTES,
        "wire bytes {wire_bytes} exceeded 1 MiB SLO"
    );
}

#[test]
fn blocklist_obj_requires_explicit_verified_sync_policy() {
    let reg = |policy: &str| TypeRegistration {
        type_id: "blocklist_obj".into(),
        name: "Blocklist".into(),
        version: "0.0.0-legacy".into(),
        owner_kind: "legacy".into(),
        owner_id: None,
        base_type_id: None,
        schema_json: r#"{"type":"object","additionalProperties":true}"#.into(),
        ui_schema_json: "{}".into(),
        content_contract_json: "{}".into(),
        relations_json: "[]".into(),
        sync_policy_json: policy.into(),
        schema_hash: "sha256:test".into(),
        aliases: Vec::new(),
        status: "active".into(),
        created_at: "2026-12-26T00:00:00Z".into(),
    };
    let aliases = BTreeMap::new();

    // Unverified shared policy is blocked for blocklist_obj.
    let unverified = ObjectTypeAdapter::from_type_registration(
        &reg(r#"{"scope":"shared","include":["props"]}"#),
        &aliases,
        Vec::new(),
    );
    assert!(matches!(
        unverified,
        Err(crate::ContractError::SyncPolicyBlocked { .. })
    ));

    // Explicit verified policy is allowed.
    let verified = ObjectTypeAdapter::from_type_registration(
        &reg(r#"{"scope":"shared","include":["props"],"verified":true}"#),
        &aliases,
        Vec::new(),
    );
    assert!(verified.is_ok());
}
