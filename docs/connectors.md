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
2. `node --check` on every `.mjs`/`.js` source,
3. `bun build` transpile for `.ts` sources, only when they appear (fails if
   bun is not on PATH),
4. the connector's own tests via `node --test`,
5. the packaging step below.

The output goes to `connectors/dist/` (gitignored: sources are committed, dist
is generated):

| Artifact | Content |
| --- | --- |
| `connectors/dist/<id>/` | the runtime payload, `manifest.json` and `integrity.json` (sha256 per payload file plus a digest) |
| `catalog.json` in the same dist directory | the catalog artifact whose integrity block the runtime install path verifies before installing |

Usage: `node scripts/build-connectors.mjs [--root DIR] [--out DIR]
[--skip-tests] [--connector ID]` (the last is repeatable). Exit codes: `0` the
catalog built, `1` a connector failed, `2` the command line is wrong.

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

Deliberately not in this slice: network/catalog fetching, write operations in
the SDK, asynchronous connector entry points, and wiring into the node's
request loop.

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
