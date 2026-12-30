# Manager

The Engine's control panel: an NSH app with native rendering (AppKit, WinUI). The
pages are TSX; the Rust beside them is a native module NSH links into the app.
The pages own no truth — the Engine is the only source of facts, and
every page either shows what a call answered or says it has nothing to show.

```
manager/
  src/            the native module: discovery, lifetime, RPC, the bridge to the pages
    boot.rs       start/stop the Engine the way its supervisor expects
    engine.rs     engine.lock.json → /v1/health, /v1/info, /v1/rpc; the poller
    data.rs       which calls a page costs, and how an answer lands in the state
    activity.rs   the Activity page's read: `usage.timeline` per UTC day, paged,
                  clipped to the local range the page asked for
    bridge.rs     `manager.bridge`: commands in, state and navigate out
    identity.rs   the crate's names: product name, bundle id, client class
  ui/             the pages (TSX) and the app's `nsh.json`
```

## Working on it

```sh
just check-manager                     # fmt + clippy + tests, at the repo root
cargo test --manifest-path manager/Cargo.toml
cargo test --manifest-path manager/Cargo.toml -- --ignored   # needs a running Engine

cd manager/ui
nsh check .                            # type check the pages
nsh test --headless                    # page tests, no window
node ../../desktop/scripts/nsh-cli.mjs package    # Mundus.app / Mundus.exe in .nsh/out
```

The CLI is the release `nsh-core` is pinned to in `Cargo.toml`.

The pages' icons are the Kubai icons set (`ui/assets/icons/`, MIT) — the same
set and the same variant Atlas draws, so the two apps read alike. Add a line to
`ui/icons.json`, then run `pwsh ui/fetch-icons.ps1` (downloads the pinned
package) and `pwsh ui/prepare-assets.ps1` (writes `ui/nsh-ui/icons.ts`, the data
URIs `Icon` paints); the generated file is never edited by hand.

## Running it against a dev Engine

```sh
cd manager/ui
MUNDUS_DATA_DIR=<dir with engine.lock.json> CARGO_SHARED_DEPS=0 nsh dev .
MUNDUS_SKIP_ENGINE_BOOT=1   # leave the Engine's lifetime to whoever started it
```

## The Activity page

Activity is the one page whose read depends on what the person picked, so it is
not in `data.rs`'s route table: the page turns «Сегодня / 7 дней / 30 дней» into
a local range (`new Date(...)` midnight to now, DST included), sends it as
`activity.load`, and `src/activity.rs` reads every UTC day that range touches,
a page at a time, from the read-only `usage.timeline` operation
(`docs/usage-timeline.md`). Spans are clipped to the exact range there — never
counted in full because their day was touched — idle is kept apart from active,
and titles are never requested. Application names come from one
`usage.analytics` call (`topApps[].id` / `displayName`, 500 rows), not one call
per app; a span whose app the answer does not name reads as unnamed rather than
made up. The read and the drilldown both run on the loader's thread, and the
spans of the last read stay there, so opening an app is a slice of memory.

A read that fails says so on the page with the Engine's words, and a read that
partly fails keeps its numbers with the caveat next to them.

## What it is not

- It does not talk to the OS, the database, the microphone or the network on its
  own. Every one of those is an Engine operation.
- It carries no Run-at-login of its own, no browser of its own, and no update
  download without a press.
- It hosts no plugins: plugins were the Engine's catalog and the Dictation app,
  and neither is the Manager's to draw.
