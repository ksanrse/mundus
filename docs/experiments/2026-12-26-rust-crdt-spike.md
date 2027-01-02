# KOS-423 rust-crdt spike (fourth merge engine)

This is an isolated behavior experiment, not a KOS-423 implementation or a
library decision. It adds a fourth adapter, rust-crdt (`crdts` 7.3.2), to the
standalone harness at [`experiments/kos423-merge-harness`](../../experiments/kos423-merge-harness/)
alongside the October Automerge/Loro/Yrs adapters, and answers the KOS-423
acceptance checklist for it. The harness code landed in commit `927fd144a`.
Reproduce from the repository root:

```sh
cargo test --locked --manifest-path experiments/kos423-merge-harness/Cargo.toml
cargo run --locked --manifest-path experiments/kos423-merge-harness/Cargo.toml
```

Setup notes:

- `crdts` 7.3.2 is the current crates.io release. License is Apache-2.0,
  verified both in the rust-crdt repository `LICENSE` file and in the crates.io
  version metadata, so the Apache-2.0 expectation holds.
- The dependency is pinned as a caret requirement (`version = "7.3.2"`,
  `default-features = false, features = ["num"])` rather than the exact
  `=7.3.2` pin the other three engines use: `scripts/check-dep-pins.mjs`
  rejects new exact pins unless they are listed in its `ALLOWED` map, and that
  script was outside this spike's boundary. The committed `Cargo.lock` plus
  `--locked` CI keeps the build reproducible; adding an `ALLOWED` entry is the
  follow-up if an exact pin is wanted. `serde` (derive) was added for the
  adapter's state serialization. The `num` feature is required for
  `crdts::list::List`.
- The pre-commit hook (`check-fast`) caught over-100-char Rust lines in the
  first commit attempt; they were wrapped and the hook passed on retry.

## Adapter shape

rust-crdt is a toolbox of small CRDT types, not a document store, so the
adapter composes types into a task-shaped state (`src/rust_crdt.rs`):

- `MVReg<serde_json::Value, Actor>` (multi-value register) for `title` and for
  the whole `content_json` Tiptap doc;
- `Map<String, MVReg<...>, Actor>` (observed-remove map) for the flattened
  `props_json` keys (`state.kind`, `priority`, `planning.date`, `project_id`)
  and the `project` object;
- `Orswot<String, Actor>` (observed-remove set) for checklist IDs.

Writes go through the op-based `CmRDT` API with per-device actor ids (seed
writer 0, devices 1 and 2); replication merges whole states through the
state-based `CvRDT::merge` (a composite `impl CvRDT for TaskState` merges field
wise). Both "databases" start from the same fixture-seeded state, so existing
JSON is the initial state with no data migration. `src/rust_crdt/probes.rs`
holds the focused probes (deletion, text granularity, restart, round-trip,
owner scenario).

## Limitations

- The common fixture seed and the serialize/deserialize round-trips do NOT
  prove migration of two independently populated SQLite databases. Every
  replica in this harness starts from the same seeded state; no scenario with
  two divergent pre-existing production databases is exercised, and that
  scenario is not proven here.
- The harness produces no production RAM or traffic numbers. Scale numbers
  for Automerge come from a separate am100m run (100M events); its results
  will be attached separately.

## Reviewer integration constraints (2026-12-26)

Source: independent review of the Automerge 0.12.0 two-replica merge test
(`C:/Users/kirill/AppData/Local/Temp/mundus-am100m-merge/REPORT.md`, local
artifact, not committed). The constraints are Automerge-specific where noted
but partly general; they bind any integration that follows this spike.

1. `save_incremental` must NOT be used as proof of delivery to a specific
   peer: after a restart the save cursor is empty and the first incremental
   sends the whole history.
2. After a restart, select changes from the known ACKNOWLEDGED heads of each
   peer; this requires a check with two peers at different progress and a
   connection break before the ACK.
3. For delete-vs-edit: explicitly store the deletion intent AND both
   alternatives (a concurrent put beats the delete; an edit inside a deleted
   object is preserved), and check references at the application level --
   Automerge has no referential integrity and dangling links are possible.
4. A common `base.fork()` is NOT a check of two independently populated old
   databases; this complements the common-seed limitation in "Limitations".

## Results

All tests pass (`cargo test`: 2 passed). Each engine converges compatible
concurrent status/date changes independent of arrival order, retains both
concurrent checklist IDs, tolerates duplicate delivery, and round-trips its own
serialized state. Measured payload sizes (one representative run; Automerge,
Loro and Yrs vary slightly run to run because they generate random actor/peer
ids, rust-crdt is stable because actor ids are fixed):

| Engine | Concurrent `priority` result | Divergent `title` / text | Payload measured |
| --- | --- | --- | --- |
| Automerge 0.12.0 | Both scalar variants readable (`get_all`) | Both title variants; text includes both inserts | save 688 B; seeded blob 374 B vs canonical fixture JSON 675 B; 2 changes on the wire 284 B |
| Loro 1.16.2 | One map winner (observed winner varies across runs with random peer ids) | One title map winner; text includes both inserts | snapshot ~1.2 KB; both replicas' updates 1175 B |
| Yrs 0.28.0 | One map winner through ordinary map read | One title map winner; text includes both inserts | full update ~540 B; both replicas' updates 818 B; conflict variants not accessible |
| rust-crdt 7.3.2 | **All** concurrent variants readable from `MVReg::read()` | Both title variants; rich text = 2 full doc alternatives (atomic) | merged state as JSON 1380 B |

Payload sizes are artifacts of different types (binary save, snapshot, V1
update, serde JSON) and do not compare storage efficiency directly; the
Automerge blob-vs-JSON pair is the only like-for-like number and it favors the
binary format for this fixture (caveat: the seeded Automerge doc carries the
flattened fixture content, not the full JSON tree).

### Transport over the existing iroh link (reviewer item 4)

| Engine | What rides over iroh | Causal/order handling cost measured in this spike |
| --- | --- | --- |
| Automerge 0.12.0 | `Change` raw bytes (`get_changes`/`apply_changes`) | **0 lines of app buffer**: out-of-order changes wait in the document's internal queue and apply when deps arrive; `save()` persists orphans (`retain_orphans` defaults to true) and they survive load. Remaining app code: dependency negotiation (`have_deps`/heads exchange) |
| Loro 1.16.2 | exported update bytes / `import` | Both delivery orders converged in the harness (order probe); out-of-order tolerance not separately probed |
| Yrs 0.28.0 | V1 update bytes / `apply_update` | Both delivery orders converged in the harness (order probe); duplicate delivery idempotent |
| rust-crdt 7.3.2 | full serialized state (state-based merge) or serde ops (op-based) | State merge is order-independent by construction; op-based replication needs per-actor ordering, which becomes app code. No library sync protocol exists at all |

## KOS-423 acceptance checklist for rust-crdt

**(a) Conflict-set visibility: YES.** `MVReg::read().val` returns every
concurrent variant of a field, the analog of Automerge `get_all`, at
per-register (per map key) granularity. Evidence: `src/rust_crdt.rs:204`
asserts the merged `priority` register reads exactly `["high", "urgent"]` and
the title register reads both divergent titles; compatible fields
(`state.kind`, `planning.date`) converge to a single variant.

**(b) Stale-proposal rejection: YES, with a composition note.**
`conflict_token` (`src/rust_crdt.rs:93`) serializes the register's causal
`VClock` together with a digest of the exact conflict set (sorted variants) into
one string, so a SQLite transaction can reject a stale proposal with a pure
string compare. Evidence: a token drafted before the merge is rejected after
the merge (`src/rust_crdt.rs:260`), and a token drafted before a later write is
rejected after it; the map-wide `VClock` (`read_ctx().add_clock`) is likewise
serializable. Composition note: the KOS-423 contract also wants object ID,
merge unit and ancestor reference; the token supplies only the
version/digest part, the rest stays contract-level metadata.

**(c) Deletion semantics: measured, no sticky tombstone.** The observed-remove
`Map::rm` only wins over causally-prior data: a **concurrent update survives
the remove** and resurrects the key with its fresh dot
(`src/rust_crdt/probes.rs:40`), while a remove that causally follows the update
wins and the key stays deleted (`probes.rs:62`). `MVReg` itself has no delete
primitive. The tombstone-flag shape behaves like the other three engines:
`deleted=true` coexists with a concurrent project-name update and the dangling
`project_id` link is unresolved (`probes.rs:14`) -- cross-object constraints
are not enforced by the library. Conclusion: deletion semantics must stay
application-level, consistent with the existing Mundus sync tombstones; an
update to a deleted object is invisible to the library.

**(d) Rich text: atomic by default; insertion-level merge does not prove
document semantics.** Modeling `content_json` as one `MVReg` over the whole doc
gives two full alternatives on conflict (`src/rust_crdt.rs:231`), which is what
the October contract requires. The toolbox has no rich-text type; the closest
insertion-level structure is the op-based `List` CRDT, probed at two
granularities (`probes.rs:90`): at **character** granularity concurrent
same-position inserts **interleave into garbage** (measured merged text
`"hello  csaoroenfully"` -- both insertions retained but neither word
survives), while at **run** granularity (one list element per inserted run)
both runs stay contiguous and the merge is deterministic (measured
`["hello", " carefully", " soon"]`). The adapter therefore does not prove that
insertion-level merging preserves Tiptap document semantics (marks, blocks),
and the October contract stands: rich text stays atomic.

**(e) Wire/encoding: YES, with two caveats.** The state serde-serializes to
JSON and lives in a text field next to the canonical object JSON without
changing user-facing strings (`src/rust_crdt.rs:242`; row round-trip in
`probes.rs:181`). Caveat 1: the serialized form is **not byte-canonical** --
`MVReg` keeps variants in insertion order, so raw bytes differ by merge order
even though the semantic state is identical (`src/rust_crdt.rs:185`); digests
must sort variants first, which `conflict_token` does. Caveat 2: the JSON
encoding is verbose (1380 B for the merged state vs 688 B Automerge binary for
comparable content); the toolbox ships no compact binary encoding.

## Reviewer addendum items

1. **Two populated bases converge deterministically.** Both replicas start from
   the fixture-seeded state, receive different edits, and merge in both orders:
   `assert_eq!(order_ab, order_ba)` holds (the `MVReg` `PartialEq` is
   set-based), and the sorted conflict-set tokens of both orders match
   (`src/rust_crdt.rs:176`).
2. **Causal metadata survives restart.** `restart_probe` (`probes.rs:156`)
   serializes an edited replica, recreates it from the bytes, and continues
   editing with the same actor: the post-restart write dominates the
   pre-restart value of that actor (if the clock had reset, both would stay
   readable), while the genuinely concurrent actor-2 variant remains visible.
3. **Round-trip does not reset history.** `roundtrip_stability_probe`
   (`probes.rs:181`): serialize -> deserialize -> serialize yields identical
   causal metadata (VClocks, dots), the register token is unchanged, and the
   state survives being stored inside an existing JSON row field and read back.
4. **Transport price row** is in the table above. The Automerge addendum
   measurements (`src/automerge.rs:58`, `src/automerge.rs:182`):
   (a) seeded Automerge blob 374 B vs canonical fixture JSON 675 B;
   (b) the causal-buffering premise was **empirically refuted for the apply
   path in 0.12**: `apply_changes` does not fail with `MissingDeps` on
   out-of-order delivery -- changes queue internally and apply when deps
   arrive, and orphans persist across `save()`/`load()`. `MissingDeps` exists
   only on the load path with `OnPartialLoad::Error`. Measured app-level
   causal-buffer code for Automerge changes over iroh: **0 lines**; the real
   remaining sync code is dependency negotiation, plus operational concerns
   (the in-memory orphan queue is unbounded).

## Owner mini-scenario

`owner_scenario` (`probes.rs:202`): two offline devices edit `state.kind`
differently (`done` vs `in_progress`); after merge both versions are readable
from the `MVReg`, the merge is deterministic across delivery orders, and the
state serializes into the existing row schema next to the canonical JSON
without changing user-facing strings. Printed evidence:
`rust-crdt owner-scenario: variants=2 deterministic=true row_roundtrip=ok user_strings_unchanged=true`.

## Objective minuses of rust-crdt

- Toolbox, not a document: no schema or type registry, no document graph, no
  referential integrity -- all cross-object constraints stay at the
  application level.
- No rich-text type; character-level `List` destroys insertion integrity on
  concurrent same-position inserts (measured above).
- No compact encoding: serde JSON only, and state-based merge ships the full
  state every time (no delta); op-based replication exists but per-actor
  ordering and dedup become app code.
- Serialized form is not byte-canonical; digest discipline (sorting variants)
  is on the caller.
- No sync protocol, no compaction story, actor identity management is ours;
  the composite `CvRDT` impl in the adapter skips field validation
  (`Infallible`), so the `DoubleSpentDot` guard is not wired at composite
  level -- safe under single-writer-per-actor discipline, but a footgun.
- Observed-remove semantics (concurrent update resurrects a removed key)
  differ from the sticky tombstones Mundus sync uses.
- Smaller ecosystem: API docs plus examples, fewer production case studies
  than Automerge/Yrs (observation, not measurement).

## Integration volume estimate (no calendar claims)

- Schema: one nullable column for the CRDT state next to the canonical JSON,
  backfilled by seeding from the canonical JSON -- existing rows are the
  initial state, no user-data migration.
- One new store module (roughly 400-700 lines): merge-unit registry mapping
  `core.task` fields to the CRDT shape, seed/project functions, conflict-set
  read API (variants + tokens), and a resolution commit path that reuses the
  existing `ObjectWriteSnapshot` guard pattern with the digest compare inside
  the bounded SQLite transaction.
- Sync: payload = serialized state or ops over the existing iroh messages;
  version vectors, HLC and tombstones remain the only sync metadata; CRDT
  causal clocks live inside the payload. No transport changes.
- Read path: canonical JSON stays the read projection; conflict sets surface
  through a new read API when a register holds more than one variant. Rich
  text stays atomic; cross-object validation remains contract work.

## Automerge vs rust-crdt: price of entry

- Automerge: measured blob (374 B) is smaller than the canonical JSON (675 B)
  for the fixture object, and carrying its changes over iroh needs no
  app-level causal buffering (measured 0 lines; internal queue plus persisted
  orphans). The price is adoption-shaped: migrating stored objects into
  Automerge docs, replacing canonical JSON as the storage format (the read
  projection must be generated), and accepting its change-graph/actor model.
  In return: `get_all` conflict visibility and a mature text CRDT.
- rust-crdt: zero data migration, sits under the existing sync, canonical JSON
  stays the storage and read format. The price is construction-shaped: schema,
  document graph, text, encoding and compaction are all ours to build, the
  JSON encoding is verbose, and the serialization is not byte-canonical.
- Both leave cross-object constraints and the resolution contract to
  application code; neither changes the KOS-423 contract-first position.

## Recommendation

Do not adopt rust-crdt as a stack replacement, and do not use it for rich
text. It is the lowest-entry-price option for the specific KOS-423 gap --
visible per-field conflict sets -- inside the existing store for `core.task`
scalar merge units, behind a flag, with canonical JSON as the read projection,
if the project wants a library mechanism before the resolution contract lands.
Automerge remains the stronger candidate if the project is willing to pay the
migration price, mainly for rich text and encoding maturity. Either way the
resolution contract (digest-checked proposals inside the SQLite transaction)
must be defined first; both libraries supply mechanism, not the contract.
