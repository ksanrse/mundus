//! Fourth KOS-423 merge-engine adapter: the rust-crdt (`crdts` 7.3.2) toolbox.
//!
//! Unlike Automerge/Loro/Yrs, rust-crdt is a library of small CRDT types, not a
//! document store with its own sync. This adapter composes `MVReg` (multi-value
//! register), `Map` (observed-remove map) and `Orswot` (observed-remove set)
//! into a task-shaped state, writes through the op-based `CmRDT` API, and
//! replicates by merging whole states with the state-based `CvRDT::merge`.
//! Rich text is modelled as an atomic `MVReg` over the whole Tiptap doc (two
//! full alternatives on conflict); a character-level `List` probe lives in
//! `probes.rs`.

use crate::{checklist_ids, cortex_fixture, proposal_matches};
use crdts::{CmRDT, CvRDT, MVReg, Map, Orswot};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

mod probes;

/// Device actor id; the seed writer is 0, the two offline devices are 1 and 2.
type Actor = u64;
const SEED: Actor = 0;
const DEVICE_A: Actor = 1;
const DEVICE_B: Actor = 2;

/// Multi-value register over canonical JSON values: keeps every concurrent variant.
type Reg = MVReg<Value, Actor>;
/// Observed-remove map of registers, keyed by flattened fixture paths.
type RegMap = Map<String, Reg, Actor>;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct TaskState {
    title: Reg,
    props: RegMap,
    checklist: Orswot<String, Actor>,
    content: Reg,
    project: RegMap,
}

/// State-based replication: merge whole states field-wise. Field validations are
/// skipped (Infallible): every actor derives its dots from its own read context,
/// so the DoubleSpentDot case the Map validation guards against cannot arise here.
impl CvRDT for TaskState {
    type Validation = std::convert::Infallible;

    fn validate_merge(&self, _other: &Self) -> Result<(), Self::Validation> {
        Ok(())
    }

    fn merge(&mut self, other: Self) {
        self.title.merge(other.title);
        self.props.merge(other.props);
        self.checklist.merge(other.checklist);
        self.content.merge(other.content);
        self.project.merge(other.project);
    }
}

fn put(map: &mut RegMap, actor: Actor, key: &str, val: Value) {
    let ctx = map.read_ctx().derive_add_ctx(actor);
    let op = map.update(key, ctx, |reg, c| reg.write(val, c));
    map.apply(op);
}

fn write_reg(reg: &mut Reg, actor: Actor, val: Value) {
    let ctx = reg.read_ctx().derive_add_ctx(actor);
    let op = reg.write(val, ctx);
    reg.apply(op);
}

fn add_member(set: &mut Orswot<String, Actor>, actor: Actor, member: &str) {
    let ctx = set.read_ctx().derive_add_ctx(actor);
    let op = set.add(member.to_owned(), ctx);
    set.apply(op);
}

/// All concurrent variants of a register, sorted for stable comparison.
fn variants(reg: &Reg) -> Vec<Value> {
    let mut vals = reg.read().val;
    vals.sort_by_key(|v| serde_json::to_string(v).unwrap());
    vals
}

fn reg_map_variants(map: &RegMap, key: &str) -> Vec<Value> {
    match map.get(&key.to_owned()).val {
        Some(reg) => variants(&reg),
        None => Vec::new(),
    }
}

/// Version token for stale-proposal rejection: the register's causal VClock plus
/// a digest of the exact conflict set (sorted variants). Both serde-serializable,
/// so the token fits a digest comparison inside a SQLite transaction.
fn conflict_token(reg: &Reg) -> String {
    let read = reg.read();
    let mut vals = read.val;
    vals.sort_by_key(|v| serde_json::to_string(v).unwrap());
    serde_json::to_string(&(read.add_clock, vals)).unwrap()
}

fn content_with_text(text: &str) -> Value {
    let mut doc = cortex_fixture()["content_json"].clone();
    doc["content"][0]["content"][0]["text"] = json!(text);
    doc
}

/// Initial state for both "databases": the canonical fixture, no data migration.
pub(crate) fn seed() -> TaskState {
    let fixture = cortex_fixture();
    let mut state = TaskState {
        title: Reg::new(),
        props: RegMap::new(),
        checklist: Orswot::new(),
        content: Reg::new(),
        project: RegMap::new(),
    };
    write_reg(
        &mut state.title,
        SEED,
        json!(fixture["title"].as_str().unwrap()),
    );
    put(
        &mut state.props,
        SEED,
        "state.kind",
        json!(fixture["props_json"]["state"]["kind"].as_str().unwrap()),
    );
    put(
        &mut state.props,
        SEED,
        "priority",
        json!(fixture["props_json"]["priority"].as_str().unwrap()),
    );
    put(&mut state.props, SEED, "planning.date", Value::Null);
    put(
        &mut state.props,
        SEED,
        "project_id",
        json!(fixture["legacy_todo"]["project_id"].as_str().unwrap()),
    );
    for id in checklist_ids() {
        add_member(&mut state.checklist, SEED, &id);
    }
    write_reg(&mut state.content, SEED, fixture["content_json"].clone());
    put(&mut state.project, SEED, "id", json!("project-1"));
    put(&mut state.project, SEED, "deleted", json!(false));
    put(&mut state.project, SEED, "name", json!("Current project"));
    state
}

pub(crate) fn run() {
    let base = seed();
    let mut a = base.clone();
    let mut b = base.clone();

    // Device A edits (actor 1).
    put(&mut a.props, DEVICE_A, "state.kind", json!("done"));
    put(&mut a.props, DEVICE_A, "priority", json!("high"));
    write_reg(&mut a.title, DEVICE_A, json!("Canonical task carefully"));
    add_member(&mut a.checklist, DEVICE_A, "c3");
    put(&mut a.project, DEVICE_A, "deleted", json!(true));
    write_reg(
        &mut a.content,
        DEVICE_A,
        content_with_text("hello carefully"),
    );

    // Device B edits (actor 2), concurrent with A.
    put(&mut b.props, DEVICE_B, "planning.date", json!("2026-10-20"));
    put(&mut b.props, DEVICE_B, "priority", json!("urgent"));
    write_reg(&mut b.title, DEVICE_B, json!("Canonical task soon"));
    add_member(&mut b.checklist, DEVICE_B, "c4");
    put(&mut b.project, DEVICE_B, "name", json!("Renamed project"));
    put(&mut b.props, DEVICE_B, "project_id", json!("project-1"));
    write_reg(&mut b.content, DEVICE_B, content_with_text("hello soon"));

    // Reviewer item 1: two already-populated bases converge to one result
    // independent of merge order.
    let mut order_ab = base.clone();
    order_ab.merge(a.clone());
    order_ab.merge(b.clone());
    let mut order_ba = base.clone();
    order_ba.merge(b.clone());
    order_ba.merge(a.clone());
    assert_eq!(order_ab, order_ba, "state merge must be order-independent");
    // Finding: the serialized form is NOT byte-canonical. MVReg keeps variants
    // in insertion order, so raw bytes differ by merge order even though the
    // semantic state is identical. Digests must sort variants first (see
    // conflict_token); the sorted tokens of both orders match.
    assert_eq!(
        conflict_token(&order_ab.props.get(&"priority".to_owned()).val.unwrap()),
        conflict_token(&order_ba.props.get(&"priority".to_owned()).val.unwrap()),
        "sorted conflict-set tokens are stable across merge orders"
    );

    // Duplicate delivery is idempotent.
    let mut merged = order_ab.clone();
    let before_dup = serde_json::to_value(&merged).unwrap();
    merged.merge(b.clone());
    merged.merge(b.clone());
    assert_eq!(before_dup, serde_json::to_value(&merged).unwrap());

    // (a) Conflict-set visibility: MVReg read() returns ALL concurrent variants,
    // the analog of Automerge get_all, not one winner.
    let priority_variants = reg_map_variants(&merged.props, "priority");
    assert_eq!(priority_variants, vec![json!("high"), json!("urgent")]);
    let title_variants = variants(&merged.title);
    assert_eq!(
        title_variants,
        vec![
            json!("Canonical task carefully"),
            json!("Canonical task soon")
        ]
    );
    // Compatible (non-concurrent) fields converge to a single variant.
    assert_eq!(
        reg_map_variants(&merged.props, "state.kind"),
        vec![json!("done")]
    );
    assert_eq!(
        reg_map_variants(&merged.props, "planning.date"),
        vec![json!("2026-10-20")]
    );

    // Checklist: the observed-remove set keeps both concurrent IDs.
    let ids = merged.checklist.read().val;
    assert!(ids.contains("c1") && ids.contains("c3") && ids.contains("c4"));

    // (g) Rich text as an atomic register: two full document alternatives,
    // which is what the October contract requires until an adapter proves
    // character-level merging preserves document semantics.
    let content_variants = variants(&merged.content);
    assert_eq!(content_variants.len(), 2);
    assert!(content_variants
        .iter()
        .any(|v| v["content"][0]["content"][0]["text"] == json!("hello carefully")));
    assert!(content_variants
        .iter()
        .any(|v| v["content"][0]["content"][0]["text"] == json!("hello soon")));

    // (d) Wire/encoding: the state serializes to JSON and lives in a text field
    // next to the canonical object JSON without changing user-facing strings.
    let state_bytes = serde_json::to_vec(&merged).unwrap();
    let mut row = cortex_fixture();
    row["crdt_state"] = Value::String(String::from_utf8(state_bytes.clone()).unwrap());
    let parsed: Value = serde_json::from_str(&serde_json::to_string(&row).unwrap()).unwrap();
    assert_eq!(parsed["title"], cortex_fixture()["title"]);
    assert_eq!(parsed["content_json"], cortex_fixture()["content_json"]);
    assert_eq!(
        parsed["props_json"]["checklist"],
        cortex_fixture()["props_json"]["checklist"]
    );
    let restored: TaskState = serde_json::from_str(parsed["crdt_state"].as_str().unwrap()).unwrap();
    assert_eq!(restored, merged);
    let mut restored_merged = restored.clone();
    restored_merged.merge(b.clone());
    assert_eq!(restored_merged, merged, "restored state still merges");

    // (b) Stale-proposal rejection: a token drafted before the merge is stale
    // after it, and a token drafted before a later write is stale after it.
    let pre_merge_token = conflict_token(&a.props.get(&"priority".to_owned()).val.unwrap());
    let post_merge_token = conflict_token(&merged.props.get(&"priority".to_owned()).val.unwrap());
    assert!(
        !proposal_matches(&pre_merge_token, &post_merge_token),
        "merge changed the conflict set, so the old token must be rejected"
    );
    put(&mut merged.props, DEVICE_A, "priority", json!("low"));
    let after_write = merged.props.get(&"priority".to_owned()).val.unwrap();
    assert_eq!(variants(&after_write), vec![json!("low")]);
    assert!(
        !proposal_matches(&post_merge_token, &conflict_token(&after_write)),
        "later write invalidates the conflict-set token"
    );
    // The map-wide VClock is likewise a serializable version token.
    let map_token = merged.props.read_ctx().add_clock;
    let map_token_json = serde_json::to_string(&map_token).unwrap();
    assert!(!map_token_json.is_empty());

    probes::deletion_probe(&base);
    probes::char_list_text_probe();
    probes::restart_probe(&a, &b);
    probes::roundtrip_stability_probe(&order_ab);
    probes::owner_scenario();

    println!(
        concat!(
            "rust-crdt version=7.3.2 state_json_bytes={} priority_variants={} ",
            "title_variants={} content_alternatives={} checklist={:?} ",
            "conflict_token_rejected=true order_converged=true duplicate_merge=ok ",
            "row_roundtrip=ok restart_keeps_causal_history=true"
        ),
        state_bytes.len(),
        priority_variants.len(),
        title_variants.len(),
        content_variants.len(),
        ids
    );
}
