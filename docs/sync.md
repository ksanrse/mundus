# Sync

Mundus Core replicates user data peer-to-peer; session policy lives in
`core/crates/sync/src/`, concrete transport and transport identity in
`core/crates/net/src/`, and persistence rules in
`core/crates/store/src/{sync_versions.rs,usage_sync_log.rs}`.

## Transports

`transport_select::select_transport(use_iroh, relay_url)` picks one:

- **iroh** — p2p QUIC; wins when `use_iroh` is set even if a relay URL is
  also present.
- **relay** — WebSocket relay fallback (`relay_url`).
- **beacon** — LAN broadcast discovery for peer finding (`beacon_*` modules).

Iroh key generation and validation belong to `net`. Core supplies the
storage adapter, and Store's insert-if-absent KV operation preserves one
identity across concurrent callers and restarts.

Wire messages are `snake_case` JSON. Do not weaken self-peer rejection or
routable-address filtering (`sync_server_peers.rs`, `net.rs`).

## Content files

Objects carry only a reference to a large file, `mundus://image/<sha256>`; the
bytes live in `<data>/files/<first 2 characters>/<sha256>`.

- `PUT /v1/files` takes the raw bytes (up to 64 MiB) and answers
  `{"ok":true,"data":{"sha256":"…","sizeBytes":n}}`. `GET /v1/files/<sha256>`
  returns them. Both require the Engine token.
- A peer that announces `content_files_v1` fetches the files referenced by the
  objects its sync policy allows. When one arrives, clients get the event
  `{"event":"content_file_available","sha256":"<64 hex>"}`.
- Only the addressed peer session carries files. The old cloud relay without
  iroh does not transfer images.
- A daily pass (`files.cleanup`, not at startup) removes a file once nothing but
  its `core.image` description has referred to it for 30 days. Objects in the
  trash and values a merge conflict can still bring back count as references.
  Uploading the same bytes again starts the 30 days over. A pass counts at most
  one day, so a jumping clock removes nothing early, and a host that is often
  off keeps files longer. A database read error removes nothing. The
  `core.image` description stays.
- `backups/` snapshots hold the database only, not `files/`.

## Versioning

- **HLC** (`hlc.rs`): hybrid logical clocks stamp mutations and order
  revisions. They do not detect every concurrent edit or merge conflicting
  values; merge behavior needs causal context and a type-specific contract.
- **Version vectors** (`store::sync_versions`): per-entity revisions. Every write to
  syncable data must call `store::sync_versions::bump_sync_version_vector` — the
  write-boundary rule in `docs/write-boundary.md`.
- **Usage entities** (`tracked_apps`, `usage_sessions`, `usage_events`,
  `usage_days`) are *sequenced*: Store routes them to
  `store::usage_sync_log::ensure_usage_sequence_migrated` → `next_usage_sequence` →
  `record_usage_sequence`, storing per-device sequences in
  `usage_sync_versions` / `usage_sync_heads` / `usage_sync_log`.
- **Objects** keep revisions in `sync_kv` (`VERSION_VECTOR_KEY`) plus
  `sync_tombstones` for deletes; `get_object_revision` prefers the stored
  object revision when present.

## Rules for changes

- Additive only: new message fields must be optional; old peers must not
  break.
- Never bypass `record_local_*` / `store::sync_versions::bump_sync_version_vector` with a bare
  `conn.execute(INSERT/UPDATE/DELETE)` on syncable tables.
