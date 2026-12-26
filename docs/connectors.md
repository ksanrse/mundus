# Connectors

A connector is a small JavaScript program that runs inside the Mundus node in
its own isolated QuickJS VM and reaches the Engine only through an allowlisted
read-only SDK. The catalog of connectors lives in `connectors/registry.json`;
the independent build packages them into `connectors/dist/`; the in-node
runtime crate is `runtime/crates/mundus-connectors`. This document describes
the manifest contract, the build, the runtime sandbox and the install path.

## The registry manifest contract

`connectors/registry.json` holds one entry per connector. The Manager reads it
to render the connection options; the build reads it to know what to package.

| Field | Meaning |
| --- | --- |
| `id` | stable connector id, also the package directory name |
| `name`, `description` | human-readable label and summary shown in the Manager |
| `icon`, `logo` | icon name and logo path (`connectors/<id>/icon.png`) |
| `sync` | direction list, today `["in"]` (import into Mundus Core) |
| `verify` | optional live-verification request: `url` plus `headers`; the API key arrives as the `{key}` placeholder, never embedded |
| `homepage` | link to the service's own site |
| `connection[]` | one option per way to connect: `type` (`api`, `csv`, `file`), `label`, `hint`, and for `api` the `keyEnv`/`keyFile` pair that names where the key is stored, plus `keyHelp` (where the key comes from) and `run` (the command that performs the import) |

The structural rule the build enforces: an `api` connection must name a
`keyFile`/`keyEnv` pair, so secrets live in the data dir or the environment,
never in the manifest. The lint also scans sources for high-confidence secret
shapes (token prefixes, private-key blocks); that scan is a lint, not a proof —
the structural rule is the real gate.

## The independent build

`scripts/build-connectors.mjs` builds the whole catalog with no Rust, no
native rebuild and no package manager — only node and bun from
`toolchain.json`. Per connector of `connectors/registry.json` it runs:

1. manifest lint (shape plus the no-embedded-secrets rules above),
2. the source package manifest read (below) — fail-closed,
3. `node --check` on every `.mjs`/`.js` source,
4. `bun build` transpile for `.ts` sources, only when they appear (fails if
   bun is not on PATH),
5. the connector's own tests via `node --test`,
6. the packaging step below.

**Two manifests, two jobs.** `connectors/registry.json` is the *store*
catalog (description/icon/connection for the Manager store UI). The *package
manifest of record* is `connectors/<id>/connector.json`, carrying `{id, name,
version (semver), entry, permissions[]}` — the shape the Rust
`ConnectorManifest` (`runtime/crates/mundus-connectors/src/manifest.rs`)
parses, minus `entrySha256`, which the build computes. A connector without a
valid source `connector.json` fails the build closed, with a message naming
the missing file.

The output goes to `connectors/dist/` (gitignored: sources are committed, dist
is generated):

| Artifact | Content |
| --- | --- |
| `connectors/dist/<id>/` | the runtime payload, `connector.json` (exactly the six Rust fields: `id`, `name`, `version`, `entry`, `entrySha256` of the **built** entry file, `permissions[]`) and `integrity.json` (sha256 per payload file plus a digest) |
| `catalog.json` in the same dist directory | the catalog artifact: per package the store fields plus `version`, `entry`, `entrySha256`, `permissions[]`, the sha256 `integrity` block (algorithm, per-file digests, digest) and a bundle-root-relative `payload` path (`dist/<id>`) |

The built `connector.json` is validated against the Rust shape before it is
written — a package the Rust installer would refuse is a build bug and fails
the build. `SOURCE_DATE_EPOCH` (non-negative integer seconds) pins the
`builtAt` timestamps so shipment bytes stay reproducible.

Usage: `node scripts/build-connectors.mjs [--root DIR] [--out DIR]
[--skip-tests] [--connector ID]` (the last is repeatable). Exit codes: `0` the
catalog built, `1` a connector failed, `2` the command line is wrong.

## Bundled official packages (shipments)

Every shipment carries the official packages so a node receives them with zero
manual file copying. The layout contract (fixed with the node-side pre-install
worker):

```text
<bundle_root>/connectors-bundle/catalog.json     per-package id, version, sha256 digests
<bundle_root>/connectors-bundle/dist/<id>/...    payload + connector.json + integrity.json
```

**Resolution at bring-up (node side):** the environment variable
`MUNDUS_CONNECTORS_BUNDLE_DIR` overrides the bundle root; the default is
`<exe_dir>/connectors-bundle`. Installers may set the env explicitly — the
Linux user unit and the Windows server task action pin it.

| Shipment | Bundle placement | Env pin |
| --- | --- | --- |
| Linux server tarball (`build-server-tarball.mjs`) | `connectors-bundle/` next to the binary in the tarball; `install-linux.sh` installs it to `~/.local/share/mundus-server/connectors-bundle` | `Environment=MUNDUS_CONNECTORS_BUNDLE_DIR=...` in the installed user unit; the direct-run start command exports it too |
| Windows server zip (`build-server-zip-windows.mjs`) | `connectors-bundle/` in the zip; `install-windows-server.ps1` installs it to `%LOCALAPPDATA%\Programs\mundus-server\connectors-bundle` next to the exe | pinned in the ONLOGON task action (`$env:MUNDUS_CONNECTORS_BUNDLE_DIR = ...`) |
| Windows desktop NSIS (`build-desktop.mjs`) | `resources\connectors-bundle\` in the installer payload, sibling of `resources\engine\` and `resources\cli\` (`installer.nsi` packs `resources\*` wholesale) | resolution default / node-side |

All three packagers run the independent connector build themselves
(`desktop/scripts/connectors-bundle.mjs`) and fail closed when it fails — a
shipment without the trusted packages is a build bug, never a silent skip.
At bring-up the node verifies the bundle against the catalog digests and each
`connector.json` `entrySha256` before installing, exactly like the local
install path below.

**Recorded remainder:** the macOS server shipment (`desktop/install-macos-server.sh`,
packed by `desktop/scripts/build-server-tarball-macos.mjs`) does not carry the
bundle yet — it was outside the packaging slice that added the Linux and
Windows shipments above. A macOS node therefore resolves no bundled packages
until that shipment is wired the same way.

## The in-node runtime

`runtime/crates/mundus-connectors` is the connector runtime inside the node
(vertical slice). It runs on QuickJS through the `rquickjs` binding
(`quickjs-jit` 0.15.0) — the same QuickJS binding release the Manager's NSH
host runs on (`nsh-js`, see `manager/Cargo.lock`). `quickjs-jit-stdlib` is
deliberately not a dependency: connectors get no broad-rights stdlib.

**Sandbox.** One isolated VM per connector: its own QuickJS `Runtime` +
`Context`, a memory limit (default 16 MiB), an execution-timeout interrupt
handler (default 5 s per evaluation), and no state shared with any other VM.
The VM keeps QuickJS core globals only — no `fetch`, `process`, `require`,
`std`, `os`, `Deno`, `Bun` or `WebSocket` (asserted by
`runtime/crates/mundus-connectors/tests/sandbox.rs`). A VM is confined to the
thread that runs the connector.

**SDK.** The only host capability inside the VM is the `mundus` global. It is
an allowlist, not an RPC bridge:

| SDK call | Kernel operation | Access |
| --- | --- | --- |
| `mundus.objects.list` | `objects.list` | read-only |
| `mundus.kv.get` | `kv.get` | read-only |
| `mundus.time.running` | `time.running` | read-only |
| `mundus.objects.upsert` | `objects.upsert` | write — host-validated against the domain schema before dispatch |

Every call is checked twice: against the allowlist table, and against the
connector manifest's declared `permissions[]`. The raw dispatch function is
removed from the global scope once the prelude has built the `mundus` global,
so connector code cannot call it directly. There is no path from JS to an
arbitrary kernel operation, and no filesystem, network or OS access.

**Install.** `ConnectorInstaller` copies a package from a local source
directory into `<node data dir>/connectors/<id>/` after verifying the entry
file's sha256 against the manifest's `entrySha256`. A hash mismatch refuses
the install, and the loader re-verifies the installed entry before every run,
so tampering after install is refused too. Installing over an existing
connector is the update path: the candidate version must be strictly newer
(semver). No network fetching in this slice.

**Package manifest** (`connector.json` in every package):

| Field | Meaning |
| --- | --- |
| `id` | stable connector id; a single safe path component |
| `name` | human-readable name |
| `version` | semver; updates must be strictly newer |
| `entry` | entry JS file name inside the package directory |
| `entrySha256` | lowercase hex sha256 of the entry file |
| `permissions[]` | SDK operations the connector declares it needs |

Deliberately not in this slice: network/catalog fetching, asynchronous
connector entry points, and wiring into the node's request loop.

## In-node entries (`connectors/<id>/entry.js`)

Each shipped connector also carries an `entry.js` — the variant that runs
inside the node's QuickJS VM. This section describes the entry-side contract
(run input contract v2, plus the streaming extension v3 below).

- **Local run input.** `main(input)` receives `{fileName, text}` — the raw
  file text (CSV for `hevy`, export JSON for `huawei-health`). There is NO
  `id` field: entries do not read it. Entries parse minimally in-entry (a
  quote-aware CSV split / `JSON.parse`); the full canonicalization pipeline
  stays in the Node CLI path. `fileName` is metadata only: it rides in
  `content.<connector>.fileName`, so a different file name refreshes it via
  update — never a new object.
- **Remote activation.** A remote run carries no input: `main(undefined)` —
  or any input without a string `text` — answers
  `{status: "ready", connector, version}` without importing and without
  calling the SDK. Activation is a health check, not an import; real imports
  run locally where the data file is.
- **Writes.** `mundus.objects.upsert({id, typeId, title?, props, content?})`
  with `props` satisfying the closed `core.workout` schema
  (`core/crates/domain/src/type/definitions/workout.json`); the host owns
  the write envelope (type version, timestamps) and validates before
  dispatch — a validating host with limited rights, not a raw passthrough.
- **Convergence.** Repeat import of the same file writes nothing (skip),
  changed data updates in place under the same ids, foreign objects are
  conflicts and are never taken over. Object ids derive ONLY from the
  record's own identity digest — `hevy-workout-<digest>` /
  `huawei-health-workout-<digest>` — so the same records converge no matter
  which file name they arrive under.

**Known divergences of the in-node slice** (accepted for this slice; the
Node CLI path keeps the full pipeline):

- **Id derivation.** In-node object ids derive from a compact built-in
  53-bit hash of the record identity, not from the sha256 the Node CLI
  path uses — the single-file size gate cannot fit a sha256 mirror
  alongside the in-entry parser. The identity uses only stable record
  fields: Hevy hashes the workout start instant (normalized ISO) — title,
  notes and set data are editable in Hevy and deliberately excluded, so a
  re-export with edited metadata updates the same object instead of
  duplicating it (two workouts sharing a start instant are refused with a
  clear problem); Huawei Health hashes `startTimeMs` + `sportType`, both
  factual record fields. Ids therefore differ between the two paths: do not
  mix them for the same file. Convergence within the in-node path is
  preserved, which is what no-duplicates requires; a future slice can unify
  id derivation host-side.
- **Parsing.** Hevy: metric columns only (an imperial file is refused with
  a clear problem, not converted) and the named-month date form is not
  parsed. Huawei Health: the `partTimeMap` quoting repair and the summary
  inside the `attribute` simplify marker are Node-path only and are refused
  honestly in-node.
- **Content.** In-node writes carry the raw export rows/entries in
  `content`, not the canonical content shape the Node path builds.

The per-entry headers (`connectors/hevy/entry.js`,
`connectors/huawei-health/entry.js`) and `connectors/README.md` carry the
same list next to the code.

### Streaming import (contract v3)

Large files import as a stream of windows instead of one whole-file run.
The wire ops (`connectors.import.begin/chunk/finish/cancel/status`) and the
Manager side are owned by other slices; this section is the entry-side
contract both shipped entries implement.

- **One VM per import.** The host loads the entry once (`load_entry`) and
  calls `main({stream: {seq, text, done, fileName, totalBytes}})` once per
  window on that same persisted VM. Parse state lives in VM globals; a
  re-sent `seq` is an idempotent no-op, and calls after `done` replay the
  cached result without touching the SDK.
- **Window rules.** The host guarantees UTF-8-safe splits (a window never
  starts or ends inside a multibyte character) and sends ≤256 KiB windows.
  Record/element boundaries are the entry's job: `hevy` treats a newline
  outside quotes as the CSV row boundary (quote flag and resume offset
  persist, so a quoted cell, an escaped `""` pair or a CRLF split across
  windows still parses); `huawei-health` extracts one complete top-level
  array element at a time with nesting- and string-escape-awareness and
  `JSON.parse`s just that element, refusing malformed separators (trailing,
  leading or doubled commas, a missing comma) exactly like `JSON.parse`
  refuses the whole file.
- **Bounded carry, honest memory.** The raw carry is bounded by the largest
  single record/entry, never by the file size, and per-window work is
  O(window + carry). Parsed rows still accumulate in the session until
  `done` — convergence compares existing content wholesale at finish — so
  session memory grows with the record count, not with the byte size of the
  carry. This is stated deliberately: the streaming slice bounds the parse
  buffer, not the import's total working set.
- **Result shape.** `done: true` returns the same result as a one-shot run
  (`{ok, connector, error, problems, counts, items}`), and the one-shot
  `main({fileName, text})` path and the remote-activation ready answer are
  unchanged. Chunked equivalence with one-shot is pinned by tests at every
  split position of the fixture files, including multibyte characters,
  CRLF, quoted cells and JSON string escapes split across windows.

## Shipped connectors

| Connector | Import path | Notes |
| --- | --- | --- |
| `hevy` | API key (`just hevy-import --live`) or CSV export (`just hevy-import --csv <file>`) into `core.workout` | see [docs/hevy.md](hevy.md); the API key is stored locally in the data dir and never leaves the machine |
| `huawei-health` | JSON export file (`node connectors/huawei-health/cli.mjs --export <file>`) into `core.workout` | see [docs/huawei-health.md](huawei-health.md); clean-room import of the «motion path detail data.json» file from the ZIP data export — no live API and no auth, because Huawei Health has no public API |

## Runtime choice measurements

The QuickJS vs Luau comparison that informed the runtime choice — VM memory,
throughput, peak RAM, JSON round-trip cost and binary size, with methodology
and limitations — is recorded in
[docs/experiments/2026-12-26-connector-vm/README.md](experiments/2026-12-26-connector-vm/README.md).

## Remote execution (node selection slice)

A paired node can run a connector **on another paired node** — the «выбор
ноды» piece of the connectors path. The vertical slice is deliberately
narrow:

- **Activation path for bundled-official packages.** Official packages
  ship bundled with the catalog and are pre-installed at node bring-up;
  `connectors.run {connector_id, connector_version}` is exactly the
  «activate trusted local package on chosen node» mechanism over that
  pre-install — the origin names the id+version, the target resolves and
  runs what its own bring-up already installed. Covered by
  `remote_activate_of_preinstalled_official_package_on_fresh_target` in
  `runtime/crates/mundus-node/tests/remote_connector_run.rs`.
- **Run by id + version of an already-installed package.** The wire
  operation is `connectors.run` on the existing management channel
  (`sync.node.op`); its parameters carry only `connector_id` and
  `connector_version` — two short strings. **No code bytes, no filesystem
  paths ever cross the P2P channel**, so the management frame limits are
  not a factor for this operation (an earlier inline-payload design was
  dropped for exactly this reason).
- **Install stays local-only.** Installing a package is the human approval
  act on each node (`POST /v1/connectors/install {path}` on that node's
  loopback control API). Remote install over P2P is not offered in this
  slice.
- **Local routes** (the loopback control API contract, path-addressed only
  like the `/v1/node/*` routes — no `/v1/rpc` aliases): `GET
  /v1/connectors` lists what is installed on this node
  (`{connectors: [{id, version, name}]}`), `POST /v1/connectors/install
  {path}` installs from a local package directory (a repeat import of the
  same version is a no-op, a newer version updates in place, an older one
  is refused), `POST /v1/connectors/run {id, input?}` runs an installed
  connector locally with `input` passed to its `main(input)` (`undefined`
  when absent) and answers `{result}`; a load-phase refusal (unknown id,
  tampered install) is a 400, an undeclared-permission refusal is a 403.
- **Relay route**: `POST /v1/node/connectors/run {node, id, version}`
  forwards the run to the addressed paired node over the management
  channel, same pattern as the other `/v1/node/*` routes.

**Trust model.** A sha256 that arrives inside a package verifies
*integrity*, never *authorization*. The target therefore runs only what its
own local install dir (`<data dir>/connectors/<id>/`) already holds: it
resolves the package locally, re-verifies the entry sha256 against the
installed manifest on every run, requires the installed version to match
the requested version exactly, and gates every SDK call against the
manifest's declared `permissions[]` before the call reaches the host. The
fail-closed matrix, all covered by tests
(`runtime/crates/mundus-node/tests/remote_connector_run.rs`):

| Situation | Result |
| --- | --- |
| stranger / unknown / revoked target | refused at the origin precheck (`peer_offline` / `unauthorized`), no frame sent |
| id not installed on the target (even with a valid self-consistent hash on the origin) | refused (`target_error`, detail «not installed»), installs untouched |
| requested version ≠ installed version | refused (detail «version mismatch») |
| tampered installed package | refused at run time (detail «integrity mismatch») |
| SDK call without a declared permission | refused before the host (detail «has not declared permission») |
| repeat run | re-executes in a fresh VM and answers again |

The target's refusal detail rides back next to the stable error code (an
additive `message` field on the management result), so the origin and the
control routes can say *why* instead of a bare `target_error`.

**The seam.** The kernel stays free of the JavaScript runtime:
`kernel::service::ConnectorRuntimeHost` is a host-provided callback trait
the management executor delegates `connectors.run` to; `mundus-node`
implements it over `mundus-connectors` (`NodeConnectorsRuntime` in
`runtime/crates/mundus-node/src/connectors.rs`) and wires it into the
service at node bring-up. The
same runtime serves the local control routes, and one `NodeConnectorHost`
bridge carries SDK calls from the VM thread back to the async host. A node
with no runtime wired refuses the operation. The VM runs on a blocking
thread (QuickJS VMs are `!Send`).

**Remainders (catalog scale, out of this slice):** remote install of new
packages (e.g. catalog-signed packages verified against a target-local
trust allowlist or a signed catalog reference — never self-declared
hashes), shipping whole packages over P2P, `input` parameters on remote
runs, a remote connector list operation, asynchronous connector entry
points, and write operations in the SDK.
