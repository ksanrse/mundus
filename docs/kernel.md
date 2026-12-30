# kernel — the Mundus Core runtime crate

`core/crates/kernel` is the shared Rust + SQLite runtime for Mundus Core, vendored
into cortex (subtree merge, KOS-129). The Engine hosts it **in-process** via
`kernel::service::MundusCoreService` — the old `kernel-rpc` sidecar binary no
longer exists (`runtime/src/mundus_core_host.rs` is the host wrapper).

## Request/response contract

- Engine calls `MundusCoreService::call(op, params)` and receives the same wire
  shape the sidecar returned: `{"ok","data","error"}`. The op surface is kept
  stable for the ~36 runtime callers and the package worker protocol —
  evolve it additively.
- Dispatch is sequential FIFO on a **dedicated worker thread** with a private
  multi-thread tokio runtime (4 workers). SQLite never runs on Engine
  threads; ordering equals the sidecar's serial stdin loop.
- Handlers run under `catch_unwind`. A handler panic makes the current request
  outcome unknown, cancels queued requests, stops sync, and terminates the
  service worker. The service does not reopen the database in place. A new
  service instance must pass normal startup and recovery before accepting
  requests. Workspace lints deny `unwrap_used` and warn on `panic`; handlers
  should return errors instead.
- Events flow through the process-wide `crate::events` broadcast bus
  (`MundusCoreService::subscribe`); the Engine re-publishes them via `events_tx` and
  its own `emit_event`s. Exactly one `MundusCoreService` per process.

## Data model and storage

`store` owns SQLite opening, the single writer connection, transaction
execution, snapshots and restore, compatibility migrations, and the extracted
query and persistence adapters. `kernel` has no SQLite dependency or SQL
source; it composes Store operations with application policy and the stable
Engine request contract.

- Typed objects: `object_types` + `objects` (+ `object_links`), registered
  through `type_registry` / `TypeRegistration`.
- Usage tracking: `tracked_apps`, `usage_sessions`, `usage_events`,
  `usage_days` — sequenced entities with their own sync machinery
  (`usage_sync_versions/heads/log`).
- KV + sync metadata: `sync_kv`, `sync_tombstones`, version vectors.
- Schema evolution is **additive by default**: `CREATE TABLE IF NOT EXISTS`,
  additive columns/indexes. No `DROP TABLE`, no incompatible `ALTER`. A one-off
  object rewrite needs an explicit approval per issue, a transaction and a
  `ark.db` backup taken before it runs (see `core/crates/kernel/AGENTS.md`).

## Durability and recovery

`store::open_db` configures SQLite WAL mode with `synchronous=FULL`, foreign
keys enabled, and a 5-second busy timeout on every open. This is the configured
SQLite durability contract; the project has not measured sudden power loss on
every supported filesystem or device, so a successful commit is not a claim
about hardware that lies about flush completion.

Backups use SQLite's online backup API and are published only after the
snapshot is validated. Restore stages and validates the source, compares its
schema and committed-feed watermark with the live database, preserves the
current device identity, and writes a durable recovery capsule and intent before
applying. A snapshot older than committed sync history is refused before the
live database changes. That refusal is the current recovery boundary: there is
no recovery-epoch/resnapshot protocol yet. After apply, integrity and schema
checks must pass; failures attempt rollback from the capsule. If rollback or
journal completion cannot be proven, the database actor fails closed and
startup recovery must complete before the service accepts requests again.

The current SQLite failure evidence is in
`core/crates/kernel/src/db/command/tests/production_actor/failures.rs` and
[`runtime/src/engine_api/lifecycle.rs`](../runtime/src/engine_api/lifecycle.rs): `SQLITE_FULL`, commit failure, restore failure, and
recovery-required restore all fail closed; panic rolls back and requires
reopen. `core/crates/kernel/src/service/tests/pairing_iroh/recovery_tests/`
proves a stale restore is refused when an existing peer has observed a change,
pending local usage and origin sequence remain intact, and later changes
resynchronize after reconnect. These tests exercise SQLite failure paths and
peer behavior; they do not simulate physical power loss.

## Crate ownership

- `domain` contains shared domain values and protocol-independent types.
- `ark-application` defines capabilities used by runtime, sync, and storage.
- `store` owns SQLite opening, the writer actor, snapshots, compatibility
  migrations, and query and persistence adapters. Core supplies orchestration
  and policy through typed application and storage capabilities.
- `sync` owns direct client and server session admission, readiness,
  protocol message handling, snapshot/feed/task-merge/live coordination, ACK
  validation, retry state, and session progress. Core supplies storage,
  Engine callbacks, peer-map projection, and service lifecycle.
- `net` owns concrete WebSocket, relay, Iroh, and discovery transports.
- `kernel` exposes `MundusCoreService`, adapts the Engine JSON contract, and
  composes these crates. It still owns request handlers and coordinates
  canonical migrations through Store capabilities.

## Tests

From the Cortex repository root, run `mbx nextest run -p kernel`. The crate builds through the root workspace.
`cargo shear`, clippy, and deny run repo-wide.

## Content files in backups

A backup is the database plus the content files it refers to. The files are
kept once each in `backups/files/<aa>/<sha256>`, and `<backup id>.files.json`
next to the database names the ones that backup needs. The set is read from
the copied database, not from the live one, with the same code the cleanup of
unneeded files uses. It covers every way a backup is made: the daily one,
`db_backups.create` and the copy before a migration.

- A file reaches the pool as a temporary file, is checked against its sha256
  and renamed. It is a copy, not a hard link, so damage to one does not reach
  the other. On APFS the copy is a clone and takes no space; on NTFS and ext4
  each backed-up file takes its size once more, however many backups name it.
- While a backup runs, the cleanup of unneeded files removes nothing. It skips
  the removal and does not wait.
- A file that is not in the data dir, for example not yet received from
  another device, does not stop the backup. It is logged, listed under
  `missing` and reported in `missing_files` of `db_backup_result`.
- Rotation then removes pooled files that no remaining list names. If one list
  cannot be read, nothing is removed.
- Restore returns the files first and the database second, and reports in
  `missing_files` what neither the data dir nor the pool has intact. The
  cleanup starts its 30 days again afterwards.
- A backup without a list, made by an older Engine, restores its database as
  before. A backup made before `content_file_unneeded` existed passes the
  schema check: the table is added to the staged copy.

Restore still refuses a backup older than the committed sync history, which
any object write moves forward.

Copying a backup database alone to another computer does not take its files:
take `backups/files/` and the `.files.json` with it.
