# Real-network management acceptance: PC ↔ rabisu over tailnet (2026-12-26)

Executed 2026-12-26 by the orchestrator: 27 scenarios against two real
machines over a real tailnet network, all PASS. `results.json` in this
directory is the sanitized record. The raw run log and raw results are
preserved on the PC at `.tmp/net-wave2-run.log` and `.tmp/net-wave2/results.json`
(gitignored, not committed).

This is the real-network evidence behind the "Verified results" section of
[`docs/remote-management.md`](../../remote-management.md).

## Setup

| Side | Machine | Data dir | Device id / name | Notes |
| --- | --- | --- | --- | --- |
| A | Windows PC | `.tmp/net-wave2/a` | `device-pc-wave2` / `pc-wave2` | debug `mundus-server.exe`, `--bind lan --test-ops`, driven locally |
| B | Linux host rabisu (tailnet) | `/home/codync/mundus-checks/net-wave2/b` | `device-rabisu-wave2` / `rabisu-wave2` | debug build from an isolated clone, driven over SSH |

Both sides ran with `MUNDUS_SPACE_ID=net-wave2` (matching space ids — see the
operational note below) and with **no `MUNDUS_AUTH_SECRET` anywhere**: deleted
from A's environment, `env -u MUNDUS_AUTH_SECRET` on B. Isolated data dirs and
test device ids only; real owner profiles were never touched.

## Scenarios (27, all PASS)

| Group | Scenarios |
| --- | --- |
| Setup | isolated dirs cleaned; A healthy; B healthy (3) |
| Pairing | B initiated connect via CLI; A↔B paired over the real network, no secret (2) |
| Replication | A→B object replicated over the real network (1) |
| Status | A→B and B→A via CLI, no secret (2) |
| Pause | remote pause accepted; status still answers on the same session while paused; data plane gated (write during pause not replicated) (3) |
| Resume | remote resume accepted; replication restored with catch-up of the paused-period write (2) |
| Policy | remote get; remote set; get-after-set shows the active profile; deactivate with `expected_revision`; data flow restored after deactivation (5) |
| Peers, diag | remote peer list via CLI; remote diag composite via CLI (2) |
| Refusals | unpaired target refused (exit 4); revoke of a stranger refused (exit 4) (2) |
| Reconnect | B stopped via CLI; A→B status works after B restart with no re-pairing and no secret (2) |
| Devices disable | executed (ack may be lost as documented); revoked peer refused on reconnect (exit 4); no data flow from the disabled peer (3) |

## How to reproduce

The driver logic lived in `.tmp/net-wave2-acceptance.mjs` on the PC
(gitignored, not committed). To re-run an equivalent check:

1. Build debug `mundus-server` binaries on both machines from the same commit.
2. Start both nodes with isolated data dirs, `--bind lan --test-ops`, explicit
   test `--device-id`/`--device-name`, the same `MUNDUS_SPACE_ID` on both
   sides, and `MUNDUS_AUTH_SECRET` unset everywhere.
3. Pair B→A through the shipped CLI: show A's ticket (`/v1/sync/pair/show`),
   copy it to a mode-0600 file on B, run `pair --code-file` on B, accept the
   incoming request on A through `/v1/sync/pair/accept`.
4. Drive the management commands from A against B (and back over SSH), exactly
   as the scenario table above lists them, asserting CLI exit codes and
   replicated objects (the driver checked B's `ark.db` read-only through a
   small sqlite count helper).
5. Record each scenario as `{name, ok, detail}` and fail the run on the first
   `ok: false`.

## Operational fact discovered during the run

**The space id must match on both sides, or the Hello is silently dropped.**
The kernel answers a Hello whose `space_id` differs from the receiving node's
with a bare return — no error frame — so a mismatch looks like a peer that
never connects (`core/crates/kernel/src/sync_session/inbound.rs`:
`if space_id != self.config.space_id { return; }`). The space id resolves from
the `MUNDUS_SPACE_ID` environment variable and defaults to `mundus-default`
(`resolve_space_id` in `runtime/crates/mundus-node/src/device.rs`). This run
set `MUNDUS_SPACE_ID=net-wave2` on both nodes; two nodes that do not set it
share the `mundus-default` default and pair fine.

## Sanitization

`results.json` here is the raw record with the ephemeral iroh endpoint public
key and the policy content digests redacted. It contains test device ids and
test device names only — no auth tokens, no lock-file contents, no real owner
device names, no owner data. The pairing ticket file and the lock files (which
hold loopback auth tokens) were deliberately not committed.
