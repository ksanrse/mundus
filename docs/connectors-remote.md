# Remote connector run (node selection)

This document describes the remote connector execution contract — running a
connector on a CHOSEN paired node ("выбор ноды") — and its data-input
contracts: v2 (single-message input) and v3 (streaming import). The local
connector contract (manifest, build, sandbox, install) lives in
`connectors.md`; this file only covers what changes when the run happens on
a remote node.

## Trust model (unchanged, fail-closed)

- Remote execution is **run-by-id-and-version of a package ALREADY INSTALLED
  on the target node**. The install is the local, human-approved act on each
  node; a self-declared sha256 is integrity, never authorization.
- The wire params carry `{connector_id, connector_version}` plus an optional
  data `input` — **no code bytes and no filesystem paths ever cross P2P**.
  The target resolves the package from its own local install dir, re-verifies
  the entry sha256 on every run, and requires an exact semver match.
- Stranger / unknown / revoked targets are refused at the origin precheck;
  an unknown id or version mismatch is refused on the target; a tampered
  local package is refused at run time. A package with a correct
  self-consistent hash that the target never installed is refused and leaves
  the target's installs untouched.

## Request shape (contract v2)

`POST /v1/node/connectors/run` (origin loopback route, relayed over the
management channel as the `connectors.run` op):

```json
{
  "node": "<target device id>",
  "id": "<connector id>",
  "version": "<exact installed semver>",
  "input": { "fileName": "workouts.csv", "text": "<file content>" }
}
```

`id`/`version` are also accepted as `connector_id`/`connector_version`.
`input` is optional.

### Without `input` — activation / availability check

`main` receives `undefined` and the entry answers a ready/status response
(e.g. `{"status":"ready",...}`). This is a health/permission check of the
installed package on the chosen node — **it must never be presented as a
completed import**. UI label: «проверка доступности» (owner: manager-ui).

### With `input` — a real run on the selected node

- `input` is relayed **verbatim** to the entry's `main(input)`, exactly like
  a local `POST /v1/connectors/run` — data text only, entries parse in-entry.
- The run executes on the **target**: SDK calls round-trip through the
  target's kernel host, and writes (e.g. `mundus.objects.upsert`) land in the
  target's own store. Paired nodes may subsequently replicate those writes
  over the normal data-plane sync — that is replication, not execution on
  the origin.
- **Permissions are checked on the target pre-host**, exactly like a local
  run: the VM gates every SDK call against the installed manifest's
  `permissions[]` before it reaches the host; an undeclared permission is
  refused with the stable "has not declared permission" detail.
- **Size limit**: `input.text` is limited to **1 MiB (1,048,576 UTF-8
  bytes)** — `CONNECTOR_RUN_INPUT_TEXT_LIMIT_BYTES` in
  `domain::sync_contracts::wire`. Larger input is refused with a clear error
  naming the limit: fail-fast `bad_request` at the origin (no frame is sent)
  and authoritatively again on the target; the host runtime seam re-checks
  it as defense in depth. The limit stays inside the management channel's
  frame budget while still carrying a real import file.
- **HTTP body cap (the tighter bound in practice)**: the node's control
  plane caps the whole encoded HTTP body at **1 MiB** (`MAX_BODY_BYTES` in
  `runtime/crates/mundus-node/src/control.rs`), JSON wrapper and string
  escaping included. The Manager validates the encoded body client-side
  (`MAX_HTTP_BODY_BYTES` in `manager/src/connectors/remote.rs`) and refuses
  locally with a clear error before any discovery or frame. The effective
  one-shot text limit is therefore content-dependent and slightly below
  1 MiB raw: text of exactly 1 MiB can never fit (the wrapper alone pushes
  it over) and escaping can inflate a smaller text over the cap. Larger
  files go through the v3 streaming import below.
- Shape gate (both sides of the channel): `input` must be an object with a
  non-empty string `fileName` and a string `text`; extra data fields pass
  through verbatim.

## Streaming import (contract v3)

For files beyond the v2 single-message 1 MiB limit, the import streams in
windows. Target: the release AFTER 0.12.0 — 0.12.0 ships unchanged with the
v2 1 MiB limit; v3 is purely additive (the v2 ops and limits are untouched).

### Wire ops (additive, data only — no paths/code via P2P)

| Op | Params (route body) | Answer |
| --- | --- | --- |
| `connectors.import.begin` | `{node, id, version, fileName, totalBytes}` | `{importId, windowBytes: 262144}` |
| `connectors.import.chunk` | `{node, importId, seq, text}` | `{ack: seq, receivedBytes}` |
| `connectors.import.finish` | `{node, importId}` | the entry's own result `{ok, counts, items}` |
| `connectors.import.cancel` | `{node, importId}` | `{cancelled: true}` |
| `connectors.import.status` | `{node, importId}` | `{state, receivedBytes, nextSeq}` |

Routes: `POST /v1/node/connectors/import/{begin,chunk,finish,cancel,status}`
(origin loopback, relayed over the management channel). `id`/`version` are
also accepted as `connector_id`/`connector_version`; `importId`, `fileName`,
`totalBytes` normalize onto `import_id`, `file_name`, `total_bytes`.

### Host→VM call shape (FIXED — coordinate with conn-catalog)

ONE QuickJS VM per `importId`, persisted across windows on its own thread.
The entry is evaluated once; per window the host calls:

```js
main({stream: {seq, text, done, fileName, totalBytes}})
```

- The entry keeps parse state in VM globals between calls (a carry buffer
  bounded by the largest single record, NOT the file size); CSV/JSON
  record-boundary handling lives in the entry.
- The final `finish` triggers the `done: true` call (empty text, current
  seq); its `main` result is the finish answer.
- UTF-8-safe window splits are guaranteed host-side (the manager slices at
  character boundaries); each chunk arrives as a whole valid UTF-8 string.
- Each window call arms the VM execution timeout anew — the same per-op
  time budget a one-shot run gets.

### Limits (preserved and additive)

- **Window**: 256 KiB (262,144 UTF-8 bytes) per chunk message
  (`CONNECTOR_IMPORT_WINDOW_BYTES`); over-window text is refused with a
  clear error — fail-fast `bad_request` at the origin (no frame sent) and
  authoritatively on the target.
- **HTTP body cap per chunk**: each chunk is a separate HTTP POST whose
  encoded body must fit the same 1 MiB control-plane cap; the Manager
  validates it client-side. Windows are sliced at ≤ 256 KiB raw, so
  ordinary content always fits; content whose JSON escaping inflates a
  window over the cap (pathological control-character data) is refused
  with a clear local error instead of a bare 413.
- **Total**: `totalBytes` capped at 512 MiB
  (`CONNECTOR_IMPORT_TOTAL_BYTES_CAP`) — the target's disk spool cap;
  over-cap is refused at begin. Chunks that would exceed the declared
  total are refused.
- **Session TTL**: 1 h (`CONNECTOR_IMPORT_SESSION_TTL_SECS`); idle sessions
  are swept lazily on every op — VM thread dropped, spool deleted.
- **Concurrent receiving sessions**: bounded at 8 per node (host-side
  safety bound so a paired origin cannot spawn unbounded VM threads; each
  VM also carries its 16 MiB memory ceiling).
- Per-op time limits unchanged; the global HTTP limit is NOT removed —
  each chunk is a SEPARATE `POST /v1/node/connectors/import/chunk` request.
- Manifest permissions are armed at **begin** on the target pre-host
  (exactly like a run) and gate every SDK call in every window.

### Idempotency, resume, cancel, spool

- **Acks are idempotent per seq**: re-sending an applied seq is a no-op ack
  (receivedBytes unchanged, nothing re-fed, nothing double-written to the
  spool). A seq ahead of `nextSeq` is refused with a clear error.
- **Resume**: after a disconnect, `import.status` returns `nextSeq`; the
  manager re-sends from there — safe because of the idempotent acks.
- **Cancel**: drops the session VM and deletes the temp spool; the record
  stays (state `cancelled`) until the TTL so `status` still answers.
- **Finish is all-or-nothing**: `finish` refuses unless the session's
  `receivedBytes` equals the declared `totalBytes` — a truncated transfer
  is failed closed like a failed window feed (VM dropped, spool deleted,
  record removed), so a partial file is never published as complete.
  `chunk` already refuses anything beyond the declared total, so only a
  shortfall can reach this gate.
- **Spool**: each accepted window is appended to
  `<data dir>/import-spool/<importId>.part` (the 512 MiB cap bounds the
  spool on disk, not memory); cleaned on finish, cancel, TTL sweep and VM
  failure. `state` is `receiving` / `finished` / `cancelled`.
- **Memory**: bounded per session by one window (256 KiB) plus the VM heap
  (16 MiB ceiling) plus the entry's carry buffer; the file itself lives on
  disk in the spool, not in memory. Progress for the UI:
  `receivedBytes / totalBytes` from the chunk acks.

### Manager side (owner: conn-bridge2)

The manager reads the file with `File.slice` per chunk — never
`file.text()` whole-file — and sends one HTTP request per window. Decoding
is strict on both manager sides: invalid UTF-8 is an explicit error (never
a silent U+FFFD) and a BOM is preserved as U+FEFF, matching the target's
strict string handling. A manager-run session also re-checks its own sent
byte count against the declared `totalBytes` before `finish` (defense in
depth behind the target's gate), and the UI bounds its resume attempts
instead of looping forever on a dead link.

## Enforcement points

| Layer | Role |
| --- | --- |
| Origin loopback route (`node_ops`) | closed body contract, fail-fast shape/limit 400 before any relay |
| Kernel parameter matrix (`core/crates/kernel/src/sync_session/mgmt/ops.rs`) | authoritative accept/require list + input shape/limit validation, enforced on origin (fail fast) and target (authoritative gate) |
| Kernel executor | delegates to the host-wired `ConnectorRuntimeHost` seam — the kernel stays free of the JS runtime |
| Host seam (`mundus-node::remote_connector_run`) | re-validates input (defense in depth), resolves the package from the target's own install dir, re-verifies sha256, exact version match, permission-checked VM run |
| Import session manager (`mundus-node::connector_import` + `connector_import_vm`) | spool files, seq idempotency, gap refusal, TTL sweep, cancel/status, concurrent bound, one persisted VM per importId feeding the fixed `main({stream:{...}})` shape |

## Remainders (out of scope for this slice)

- Remote INSTALL of new packages stays local-only on each node. A safe
  remote install (e.g. catalog-signed packages verified against a
  target-local trusted reference) is a future design, not built here.
- Catalog-scale package shipping over P2P (data inputs stream in windows
  since v3; the packages themselves still install locally only).
- UI labeling of the no-input remote run as «проверка доступности»
  (manager-ui owner); CLI input flag if a remote-run CLI command is ever
  exposed (none today — the file would be read locally on the operator
  machine, only its text crossing P2P).
