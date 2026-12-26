# Remote node management

`mundus-server` can manage a paired peer node over the P2P management
channel: ask it for status, control its sync lifecycle, read and write its
sync policy, revoke devices and run diagnostics. Every command runs on the
local node and relays through its loopback control API to the paired peer
named by `--node`. The wire protocol is the mgmt-ops contract v2
(`mgmt_v1` capability); the implementation lives in `runtime/crates/mundus-server`
(CLI), `runtime/crates/mundus-node` (loopback routes) and
`core/crates/kernel/src/sync_session/mgmt` (wire protocol).

## Commands and routes

Five management families. Each CLI command discovers the running local server
through `<data-dir>/mundus-server.lock.json`, then POSTs to its loopback
control API, which relays to the target peer over the iroh management channel.

| Family | CLI command | Loopback route | Wire operation |
| --- | --- | --- | --- |
| Node state | `mundus-server status --node ID` | `POST /v1/node/status` | `status` |
| Sync lifecycle | `mundus-server sync start --node ID` | `POST /v1/node/sync/start` | `sync.start` |
| Sync lifecycle | `mundus-server sync stop --node ID` | `POST /v1/node/sync/stop` | `sync.stop` |
| Data-plane pause | `mundus-server sync pause --node ID` | `POST /v1/node/sync/pause` | `sync.pause` |
| Data-plane pause | `mundus-server sync resume --node ID` | `POST /v1/node/sync/resume` | `sync.resume` |
| Sync policy | `mundus-server policy get --node ID` | `POST /v1/node/policy/get` | `sync.policy.get` |
| Sync policy | `mundus-server policy set --node ID --policy-file PATH` | `POST /v1/node/policy/set` | `sync.policy.set` |
| Devices | `mundus-server peers --node ID` | `POST /v1/node/peers` | `sync.peers` |
| Revocation | `mundus-server revoke DEVICE --node ID` | `POST /v1/node/revoke` | `sync.pair.decline` |
| Revocation | `mundus-server device disable DEVICE --node ID` | `POST /v1/node/devices/disable` | `devices.disable` |
| Diagnostics | `mundus-server diag --node ID --object-id ID [--unit UNIT]` | `POST /v1/node/diag/summary`, `/v1/node/diag/storage`, `/v1/node/diag/conflicts` | `diag.summary`, `diag.storage`, `diag.conflicts` |

`ID` is the target's device id; run `mundus-server peers` (without `--node`)
to list the nodes known to the local node and copy an id from there. `DEVICE`
is the device id the operation applies to on the target. The policy document
travels in a file (`--policy-file`), not argv, so rule filters with spaces,
quotes or Unicode stay intact and out of shell history.

Exit codes: `0` success, `3` the local server is not running, `4` the remote
peer refused or failed the request, `1` any other error. Everything printed
is redacted; no secret ever appears in argv, env or output.

Remote failures carry a stable wire error code that maps to an HTTP status on
the loopback route and to exit code `4` in the CLI:

| Wire error code | HTTP status | Meaning |
| --- | --- | --- |
| `unauthorized` | 403 | sender is not an authenticated `mgmt_v1` peer of the target |
| `unknown_operation` | 400 | operation not in the allowlist (older peer) |
| `bad_request` | 400 | parameter matrix violation, malformed id or body |
| `target_error` | 502 | the target's handler failed |
| `capability_missing` | 502 | the target did not negotiate `mgmt_v1` |
| `peer_offline` | 504 | target unreachable or sync not running |
| `timeout` | 504 | the 10 s end-to-end deadline expired |

## Auth model

- **Pairing-derived negotiation auth.** At pairing both sides persist a
  `device_id ↔ iroh transport public key` binding under explicit user consent.
  The iroh handshake proves the remote peer holds the private key of the
  connection's transport public key, so a Hello whose connection key matches
  the persisted binding for the claimed device id is mutually authenticated by
  pairing-confirmed trust. No shared secret is required.
- **No manual `MUNDUS_AUTH_SECRET` after pairing.** The capability negotiation
  is authenticated by the pairing binding itself. The environment variable
  remains as a legacy override (the older HMAC shared-secret negotiation
  path); a secret added after pairing — even one mismatched between the
  sides — does not break re-admission or management.
- **Authorization is checked on the target.** The sender must be an
  authenticated peer of an admitted registry session that negotiated the
  `mgmt_v1` capability. Pairing alone grants reachability, not authorization.
  Management frames are only ever sent to a peer that negotiated `mgmt_v1`.
- **Fail closed.** A stranger (never paired), an unknown node id, or a revoked
  peer is refused — before any frame is sent on the origin side, or with
  `unauthorized` on the target — and the CLI exits `4`. There is no
  third-party routing: relays never execute operations, and a target the
  origin is not paired with fails closed.
- **Correlation and idempotency.** The correlation key is
  `(origin_device_id, request_id)`. The origin bounds its pending map by the
  10 s end-to-end deadline; the target keeps a 60 s response cache so a
  duplicate `request_id` is answered from the cache instead of re-executing.

## Semantics

- **Pause gates the data plane only.** `sync pause` flips the session's
  data-plane pause flag inline: the iroh endpoint, the peer session and the
  management channel stay alive, so the command answers after executing.
  While paused, outbound data sends are suppressed and inbound data frames
  are not applied; `status --node` keeps answering and reports
  `"paused": true`. `sync resume` restarts the data plane on the same
  session, and the resume version-vector exchange catches the target up on
  the writes it missed during the pause.
- **Start and stop are the full lifecycle.** They tear down the very
  transport the request arrived on, so the target acknowledges first
  (`{"accepted": true}`) and then executes on a detached task. `sync start`
  restarts the target with its own stored start params (the same derivation a
  boot restore uses); a target whose sync is not running has no stored params
  and the request fails.
- **Policy get returns the target's active local profile.** An inactive
  profile is invisible — the answer is `null`. Policy set mirrors the local
  write path exactly: the same handler validates the rule count bound (256
  rules), parses every filter, and enforces `expected_revision` for optimistic
  concurrency. An active profile with empty rules filters all sync: an entity
  with no matching rule gets mode `none` and is dropped from the outgoing
  feed.
- **Revoke declines a pending pairing only.** `revoke` maps to
  `sync.pair.decline`: the target sends `pairing_rejected`, closes the
  connection and persists nothing. A device with no pending pairing on the
  target is refused.
- **Device disable is the effective revocation.** `device disable` maps to
  `devices.disable` (the device registry Disable): the disabled peer loses
  registry admission and loses access on reconnect.
- **Peers lists the target's connected peers.** `peers --node ID` asks the
  addressed peer for its own connected-peer list, projected onto the same
  operator fields the local `peers` listing prints.
- **Diag is a composite.** `diag` calls three read-only routes and prints one
  document: `summary` (usage summary plus running time entries), `storage`
  (storage breakdown) and `conflicts` (merge conflicts for `--object-id`, for
  one `--unit` or for every merge unit when no unit is given). The first
  remote refusal aborts the composite with exit `4`.

## Verified results

The runs below are the verification results reported for this branch. The
local harnesses are committed in `scripts/` and run against isolated temp
profiles with loopback binds, pairing driven through the shipped CLI; the
real-network run was manual.

| Run | Scope | Result |
| --- | --- | --- |
| Local headless harnesses (`scripts/headless-acceptance.mjs`, `scripts/headless-acceptance-mgmt.mjs`, `scripts/headless-acceptance-mgmt-ops.mjs`) | 13 + 14 + 14 scenarios: lifecycle, pairing, status relay, all five management families, pause/resume data-plane behavior, policy round-trip, revoke and device disable, fail-closed refusals | PASS, no `MUNDUS_AUTH_SECRET` anywhere, isolated profiles |
| Real network, PC ↔ rabisu over a tailnet | 27 scenarios across the same command surface on two real machines | PASS, no `MUNDUS_AUTH_SECRET`, isolated profiles |

The kernel-level behavior is additionally covered by the Rust tests in
`core/crates/kernel/src/sync_session/mgmt_tests.rs`,
`core/crates/kernel/src/sync_session/mgmt_target_tests.rs`,
`core/crates/kernel/src/sync_session/negotiation_auth_tests.rs` and
`core/crates/kernel/src/service/tests/pairing_iroh/mgmt_pause_resume.rs`.
