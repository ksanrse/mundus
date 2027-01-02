//! Focused probes for the rust-crdt adapter, called from `super::run()`:
//! deletion semantics (checklist item v), character-level text (item g),
//! causal-history survival across restart (reviewer item 2) and across a
//! serialize/deserialize round-trip (reviewer item 3), and the two-offline-
//! devices owner scenario.

use super::{conflict_token, put, reg_map_variants, seed, TaskState, DEVICE_A, DEVICE_B, SEED};
use crate::cortex_fixture;
use crdts::{CmRDT, CvRDT, List};
use serde_json::{json, Value};

/// (v) Deletion semantics. The tombstone-flag shape matches the other three
/// adapters; the observed-remove `Map::rm` semantics are probed separately.
pub(crate) fn deletion_probe(base: &TaskState) {
    // A concurrent project-name update survives next to deleted=true, and the
    // library does not resolve the dangling task->project link: cross-object
    // constraints stay at the application level, as in October.
    let mut a = base.clone();
    let mut b = base.clone();
    put(&mut a.project, DEVICE_A, "deleted", json!(true));
    put(&mut b.project, DEVICE_B, "name", json!("Renamed project"));
    a.merge(b.clone());
    assert_eq!(reg_map_variants(&a.project, "deleted"), vec![json!(true)]);
    assert_eq!(
        reg_map_variants(&a.project, "name"),
        vec![json!("Renamed project")]
    );
    assert_eq!(
        reg_map_variants(&a.props, "project_id"),
        vec![json!("project-2")]
    );

    // Observed-remove: `rm` only wins over causally-prior data. A concurrent
    // update survives the remove and resurrects the key with its fresh dot.
    let mut remover = base.clone();
    let rm_ctx = remover
        .props
        .get(&"planning.date".to_owned())
        .derive_rm_ctx();
    let op = remover.props.rm("planning.date", rm_ctx);
    remover.props.apply(op);
    assert!(remover.props.get(&"planning.date".to_owned()).val.is_none());
    let mut updater = base.clone();
    put(
        &mut updater.props,
        DEVICE_B,
        "planning.date",
        json!("2026-10-20"),
    );
    let mut order_ru = remover.clone();
    order_ru.merge(updater.clone());
    let mut order_ur = updater.clone();
    order_ur.merge(remover.clone());
    assert_eq!(order_ru, order_ur, "remove/update merge must converge");
    assert_eq!(
        reg_map_variants(&order_ru.props, "planning.date"),
        vec![json!("2026-10-20")],
        "concurrent update survives an observed-remove"
    );

    // A remove that causally follows the update wins; the key stays deleted.
    let mut writer = base.clone();
    put(
        &mut writer.props,
        DEVICE_A,
        "planning.date",
        json!("2026-10-21"),
    );
    let mut later_remover = writer.clone();
    let rm_ctx = later_remover
        .props
        .get(&"planning.date".to_owned())
        .derive_rm_ctx();
    let op = later_remover.props.rm("planning.date", rm_ctx);
    later_remover.props.apply(op);
    writer.merge(later_remover.clone());
    assert!(
        writer.props.get(&"planning.date".to_owned()).val.is_none(),
        "causally-later remove wins"
    );
    // MVReg itself has no delete primitive; object-level deletion (a tombstoned
    // row) is invisible to the library and stays application-level.
}

/// (g) Character-level alternative: rust-crdt has no rich-text type; the closest
/// insertion-level structure is the op-based `List` CRDT over chars. Both
/// concurrent insertions are retained and the merge is deterministic, but the
/// granularity is characters with no marks/blocks, so it does not by itself
/// prove Tiptap document semantics (the October contract stays atomic).
pub(crate) fn char_list_text_probe() {
    let mut base: List<char, u64> = List::new();
    for ch in "hello".chars() {
        let op = base.append(ch, SEED);
        base.apply(op);
    }
    let mut a = base.clone();
    let mut b = base.clone();
    let mut ops_a = Vec::new();
    for (i, ch) in " carefully".chars().enumerate() {
        let op = a.insert_index(5 + i, ch, DEVICE_A);
        a.apply(op.clone());
        ops_a.push(op);
    }
    let mut ops_b = Vec::new();
    for (i, ch) in " soon".chars().enumerate() {
        let op = b.insert_index(5 + i, ch, DEVICE_B);
        b.apply(op.clone());
        ops_b.push(op);
    }
    let mut order_ab = base.clone();
    for op in ops_a.iter().chain(ops_b.iter()) {
        order_ab.apply(op.clone());
    }
    let mut order_ba = base.clone();
    for op in ops_b.iter().chain(ops_a.iter()) {
        order_ba.apply(op.clone());
    }
    assert_eq!(order_ab, order_ba, "op-based list merge must converge");
    let merged: String = order_ab.read();
    assert_eq!(merged.chars().count(), 20, "both insertions are retained");
    assert!(merged.starts_with("hello"));
    println!("rust-crdt char-list probe: merged={:?}", merged);

    // Run-level granularity: one List element per inserted run. Concurrent runs
    // stay contiguous (no char interleaving) and the order is still deterministic.
    let mut base_runs: List<String, u64> = List::new();
    let op = base_runs.append("hello".to_owned(), SEED);
    base_runs.apply(op);
    let mut ra = base_runs.clone();
    let mut rb = base_runs.clone();
    let op = ra.insert_index(1, " carefully".to_owned(), DEVICE_A);
    ra.apply(op.clone());
    let ops_a = [op];
    let op = rb.insert_index(1, " soon".to_owned(), DEVICE_B);
    rb.apply(op.clone());
    let ops_b = [op];
    let mut runs_ab = base_runs.clone();
    for op in ops_a.iter().chain(ops_b.iter()) {
        runs_ab.apply(op.clone());
    }
    let mut runs_ba = base_runs.clone();
    for op in ops_b.iter().chain(ops_a.iter()) {
        runs_ba.apply(op.clone());
    }
    assert_eq!(runs_ab, runs_ba, "run-level merge must converge");
    let runs: Vec<String> = runs_ab.iter().cloned().collect();
    assert_eq!(runs.len(), 3);
    assert!(runs.contains(&" carefully".to_owned()));
    assert!(runs.contains(&" soon".to_owned()));
    println!("rust-crdt run-list probe: runs={:?}", runs);
}

/// Reviewer item 2: causal metadata survives a restart. The state is serialized,
/// dropped, recreated from the bytes, and edited again with the same actor; the
/// post-restart write must dominate the pre-restart values of that actor.
pub(crate) fn restart_probe(a: &TaskState, b: &TaskState) {
    let bytes = serde_json::to_vec(a).unwrap();
    let mut restarted: TaskState = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(restarted, *a);
    put(&mut restarted.props, DEVICE_A, "priority", json!("low"));
    // `a` still holds the pre-restart "high" (actor 1). If the VClock had reset,
    // "low" would be concurrent with "high" and both would stay readable.
    let mut check = restarted.clone();
    check.merge(a.clone());
    assert_eq!(
        reg_map_variants(&check.props, "priority"),
        vec![json!("low")],
        "post-restart write must dominate pre-restart values"
    );
    // The genuinely concurrent actor-2 edit stays visible next to it.
    restarted.merge(b.clone());
    assert_eq!(
        reg_map_variants(&restarted.props, "priority"),
        vec![json!("low"), json!("urgent")]
    );
}

/// Reviewer item 3: serialize -> deserialize -> serialize keeps the causal
/// metadata (VClocks, dots) identical, including when the state lives inside an
/// existing JSON row field and is read back from it.
pub(crate) fn roundtrip_stability_probe(state: &TaskState) {
    let s1 = serde_json::to_value(state).unwrap();
    let restored: TaskState = serde_json::from_value(s1.clone()).unwrap();
    let s2 = serde_json::to_value(&restored).unwrap();
    assert_eq!(s1, s2, "causal metadata must survive a JSON round-trip");
    assert_eq!(*state, restored);
    let reg_before = state.props.get(&"priority".to_owned()).val.unwrap();
    let reg_after = restored.props.get(&"priority".to_owned()).val.unwrap();
    assert_eq!(conflict_token(&reg_before), conflict_token(&reg_after));

    let mut row = cortex_fixture();
    row["crdt_state"] = Value::String(serde_json::to_string(state).unwrap());
    let parsed: Value = serde_json::from_str(&serde_json::to_string(&row).unwrap()).unwrap();
    let from_row: TaskState = serde_json::from_str(parsed["crdt_state"].as_str().unwrap()).unwrap();
    assert_eq!(from_row, *state, "row round-trip loses no causal history");
}

/// Owner mini-scenario: two offline devices edit the same field differently,
/// merge, and both versions stay readable from the MVReg; the merge is
/// deterministic and the state serializes into the existing row schema without
/// changing user-facing strings.
pub(crate) fn owner_scenario() {
    let base = seed();
    let mut device_a = base.clone();
    let mut device_b = base.clone();
    put(&mut device_a.props, DEVICE_A, "state.kind", json!("done"));
    put(
        &mut device_b.props,
        DEVICE_B,
        "state.kind",
        json!("in_progress"),
    );

    let mut ab = device_a.clone();
    ab.merge(device_b.clone());
    let mut ba = device_b.clone();
    ba.merge(device_a.clone());
    assert_eq!(ab, ba, "merge must be deterministic");

    assert_eq!(
        reg_map_variants(&ab.props, "state.kind"),
        vec![json!("done"), json!("in_progress")],
        "both versions readable from the MVReg"
    );

    let mut row = cortex_fixture();
    row["crdt_state"] = Value::String(serde_json::to_string(&ab).unwrap());
    let parsed: Value = serde_json::from_str(&serde_json::to_string(&row).unwrap()).unwrap();
    assert_eq!(parsed["title"], cortex_fixture()["title"]);
    assert_eq!(parsed["props_json"], cortex_fixture()["props_json"]);
    assert_eq!(parsed["content_json"], cortex_fixture()["content_json"]);
    let restored: TaskState = serde_json::from_str(parsed["crdt_state"].as_str().unwrap()).unwrap();
    assert_eq!(restored, ab);
    println!(concat!(
        "rust-crdt owner-scenario: variants=2 deterministic=true ",
        "row_roundtrip=ok user_strings_unchanged=true"
    ));
}
