# Pairing-derived negotiation authentication (design note)

- Status: Draft (implemented on `feat/pairing-auth`)
- Scope: capability-negotiation authentication for addressed (iroh) peer
  sessions; removes the manual `MUNDUS_AUTH_SECRET` requirement for management

## Problem

Every capability except `registry_history_v1` — including `mgmt_v1` — was
selected only when the Hello capability negotiation carried an HMAC proof
keyed by the shared `config.auth_secret` (env `MUNDUS_AUTH_SECRET`). Without
the env var, `mgmt_v1` was never negotiated and `status --node` failed closed
with `capability_missing`. Adding the env var after pairing broke
re-admission: the side holding the secret rejected the other side's unsigned
Hello, and vice versa (asymmetric secret → `invalid_protocol_selection_proof`
loop).

## Trust material reused (nothing new invented)

Pairing already establishes strong, persisted, mutual trust:

- The iroh handshake proves the remote peer holds the private key of the
  connection's transport public key.
- Pairing persists a `device_id ↔ transport public key` binding on both sides
  (`enroll_paired_device` → device-registry authorized key;
  `sync.peer_transport_keys` in `sync_kv`), gated by explicit user consent
  («Принять») or by entering the peer's pairing code.
- `transport_events.rs` already refuses Hellos whose connection key does not
  match the persisted binding; `admit_transport_hello` — the only iroh path
  into the Hello arm — runs only after that match or explicit consent
  (both in `core/crates/kernel/src/sync_session/`).

## Decision

1. **Signal capability `pairing_negotiation_auth_v1`** (domain
   `protocol_negotiation`). Advertised in the offer only on iroh peer-session
   Hellos. It is not a `ProtocolCapability`, so it is never selected and never
   changes a negotiated set. A receiver treats the negotiation as
   pairing-authenticated only when the peer's offer carries the signal too —
   this guarantees both sides compute the same authenticated flag and never
   disagree about the negotiated capability set. Builds without the signal
   (older peers, relay/WS transports) negotiate exactly like before.
2. **`SyncSession::pairing_negotiation_authenticated`** (kernel
   `core/crates/kernel/src/sync_session/negotiation_auth.rs`): true iff the transport is an addressed
   peer session, the connection key is present, the peer's offer carries the
   signal, and the connection key matches the pairing binding for the claimed
   device id (in-memory binding installed by `admit_transport_hello`, or the
   persisted authorized key / `sync.peer_transport_keys`). Fails closed on
   every storage error.
3. **Hello arm** (`core/crates/kernel/src/sync_session/inbound.rs`): when pairing-authenticated, the
   shared-secret Hello check is skipped (pairing trust is authoritative on
   iroh sessions) and `offer_authenticated = pairing_authenticated ||
   secret-HMAC verification`. The rejection rule for a presented-but-invalid
   proof is unchanged, so strangers and old peers still fail closed.
   `admit_transport_hello` now passes the connection key into `handle_message`
   (previously `None`).

## Why this is sound

- Mutual and cryptographic: each side verifies the peer's connection key
  against its own persisted pairing binding; iroh proves key possession. No
  shared static secret is introduced.
- Strangers: their Hello is parked for explicit consent and never reaches
  negotiation; data and mgmt frames are dropped at the
  `requires_registry_admission` gate (and by the iroh layer's pre-admission
  filter). Declined peers: `pairing_rejected`, nothing persisted.
- Revocation unchanged: the «Отключить» blacklist drops the Hello before any
  authentication; registry `Disable` closes admission; mgmt frames additionally
  require a ready registry session. No check was disabled; the target still
  requires authenticated peer + negotiated `mgmt_v1` + admitted session.
- Symmetry: because the signal gates pairing auth on both sides, the two sides
  always compute identical selections — the property the old shared-secret
  scheme only had when both sides held the same secret.

## Pre-existing pairs

- Pair created on the base build, one side upgraded: the old offer lacks the
  signal, so the new side computes an unauthenticated selection — identical to
  the old side's — and sync re-admission works unchanged. mgmt fails closed
  (`capability_missing`) while one side is old.
- Both sides upgraded in place (same data dirs, same keys): the persisted
  base-era bindings authenticate the negotiation; mgmt works in both
  directions with no secret and no re-pairing. Verified end-to-end by
  `scripts/headless-acceptance-pairing-compat.mjs` against a real base binary.
- No case requires re-pairing; the only limitation is that mgmt between a new
  and an old build stays fail-closed until both run the new build.

## The env var's new role

`MUNDUS_AUTH_SECRET` becomes an **optional legacy override**: still honored on
relay/WS transports and towards peers without the signal (old builds); ignored
on iroh sessions between builds that advertise the signal. Adding, removing,
or changing it after pairing no longer breaks re-admission — pairing trust
overrides it (verified by harness scenario 22 and compat scenario 4, including
mismatched secrets on the two sides). Recommendation: keep the wiring
untouched for one release for old-peer interoperability, then remove.

## Known limits

- Mixed new/old pairs with *mismatched* secrets behave exactly like base
  (the old build enforces its own secret rules); this cannot be fixed from the
  new side and is unchanged from before.
- A surviving node holds its in-memory peer selection until the peer's
  disconnect event evicts it; a peer that re-connects before the eviction is
  processed keeps the stale selection for that connection (self-heals on the
  next reconnect). This race pre-dates this change.
