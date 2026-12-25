# AGENTS.md — `core/` subtree

`core/` is the vendored subtree of the old `makekosmos/core` repo, merged into
cortex intentionally (KOS-129) so the Engine and its data runtime ship as one
application. It now contains only:

- `crates/kernel/` — the shared Rust + SQLite runtime ("Mundus Core"), hosted
  in-process by the Engine via `kernel::service::MundusCoreService`
  (`../runtime/src/mundus_core_host.rs`) and by the autonomous `mundus-server`
  (`../runtime/crates/mundus-server/`) on its own data dir — never both on
  the same dir. Local rules and invariants:
  [`crates/kernel/AGENTS.md`](crates/kernel/AGENTS.md).
- `integrations/fatsecret/` — Mundus Core type registration data
  (`type-registration.json`).

The retired `makekosmos/docs` repository is no longer the doc source.
Cross-cutting Mundus Core topics are documented in-tree at the repo root:
`docs/sync.md`, `docs/write-boundary.md`.

All root rules apply (`/AGENTS.md`): the never-rules, the `just` gate
(`just check-affected` / `just check`), the brand gate, one logical change per
commit.
