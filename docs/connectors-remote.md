# Remote connector run (node selection)

This document describes the remote connector execution contract — running a
connector on a CHOSEN paired node ("выбор ноды") — and its data-input
contract v2. The local connector contract (manifest, build, sandbox, install)
lives in `connectors.md`; this file only covers what changes when the run
happens on a remote node.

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
- Shape gate (both sides of the channel): `input` must be an object with a
  non-empty string `fileName` and a string `text`; extra data fields pass
  through verbatim.

## Enforcement points

| Layer | Role |
| --- | --- |
| Origin loopback route (`node_ops`) | closed body contract, fail-fast shape/limit 400 before any relay |
| Kernel parameter matrix (`core/crates/kernel/src/sync_session/mgmt/ops.rs`) | authoritative accept/require list + input shape/limit validation, enforced on origin (fail fast) and target (authoritative gate) |
| Kernel executor | delegates to the host-wired `ConnectorRuntimeHost` seam — the kernel stays free of the JS runtime |
| Host seam (`mundus-node::remote_connector_run`) | re-validates input (defense in depth), resolves the package from the target's own install dir, re-verifies sha256, exact version match, permission-checked VM run |

## Remainders (out of scope for this slice)

- Remote INSTALL of new packages stays local-only on each node. A safe
  remote install (e.g. catalog-signed packages verified against a
  target-local trusted reference) is a future design, not built here.
- Catalog-scale package shipping over P2P (only small data inputs cross the
  channel today).
- UI labeling of the no-input remote run as «проверка доступности»
  (manager-ui owner); CLI input flag if a remote-run CLI command is ever
  exposed (none today — the file would be read locally on the operator
  machine, only its text crossing P2P).
