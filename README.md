<div align="center">

<img src="desktop/build/macos/icon-1024.png" alt="Mundus" width="128" height="128" />

# Mundus · Cortex

**The engine room of Mundus Desktop.**
One native Rust Engine with an embedded data core, a GPUI Manager, and the
pipeline that ships them to Windows and macOS every night.

<p>
  <a href="https://github.com/makekosmos/cortex/releases/latest"><img alt="Release" src="https://img.shields.io/github/v/release/makekosmos/cortex?style=for-the-badge&label=release&color=8b5cf6&logo=github&logoColor=white" /></a>
  <a href="https://github.com/makekosmos/cortex/actions/workflows/ci.yml"><img alt="CI" src="https://img.shields.io/github/actions/workflow/status/makekosmos/cortex/ci.yml?branch=main&style=for-the-badge&label=CI&logo=githubactions&logoColor=white" /></a>
  <a href="https://github.com/makekosmos/cortex/actions/workflows/nightly-release.yml"><img alt="Nightly" src="https://img.shields.io/github/actions/workflow/status/makekosmos/cortex/nightly-release.yml?style=for-the-badge&label=nightly&logo=githubactions&logoColor=white" /></a>
  <a href="https://github.com/makekosmos/cortex/actions/workflows/installer-smoke.yml"><img alt="Installer smoke" src="https://img.shields.io/github/actions/workflow/status/makekosmos/cortex/installer-smoke.yml?style=for-the-badge&label=installer%20smoke&logo=githubactions&logoColor=white" /></a>
</p>

<p>
  <a href="rust-toolchain.toml"><img alt="Rust" src="https://img.shields.io/badge/rust-1.100.1-ce422b?style=for-the-badge&logo=rust&logoColor=white" /></a>
  <a href="justfile"><img alt="just" src="https://img.shields.io/badge/just-1.59.0-6c5cff?style=for-the-badge&logo=just&logoColor=white" /></a>
  <a href="toolchain.json"><img alt="Bun" src="https://img.shields.io/badge/bun-1.4.5-14151a?style=for-the-badge&logo=bun&logoColor=white" /></a>
  <a href="manager/"><img alt="NSH" src="https://img.shields.io/badge/UI-NSH%20%C2%B7%20GPUI-6366f1?style=for-the-badge&logo=zedindustries&logoColor=white" /></a>
  <a href="core/crates/kernel/"><img alt="SQLite" src="https://img.shields.io/badge/storage-SQLite-0f80cc?style=for-the-badge&logo=sqlite&logoColor=white" /></a>
  <a href="#download"><img alt="Windows" src="https://img.shields.io/badge/Windows-primary-0078d4?style=for-the-badge&logo=data:image/svg%2bxml;base64,PHN2ZyB4bWxucz0iaHR0cDovL3d3dy53My5vcmcvMjAwMC9zdmciIHZpZXdCb3g9IjAgMCAyNCAyNCI+PHBhdGggZmlsbD0id2hpdGUiIGQ9Ik0wIDBoMTEuNHYxMS40SDB6TTEyLjYgMEgyNHYxMS40SDEyLjZ6TTAgMTIuNmgxMS40VjI0SDB6TTEyLjYgMTIuNkgyNFYyNEgxMi42eiIvPjwvc3ZnPg==" /></a>
  <a href="#download"><img alt="macOS" src="https://img.shields.io/badge/macOS-DMG-e4e4e7?style=for-the-badge&logo=apple&logoColor=black" /></a>
</p>

<p>
  <a href="#download"><b>Download</b></a> ·
  <a href="#architecture"><b>Architecture</b></a> ·
  <a href="#quick-start"><b>Quick start</b></a> ·
  <a href="#checks"><b>Checks</b></a> ·
  <a href="#release-pipeline"><b>Release pipeline</b></a> ·
  <a href="#docs"><b>Docs</b></a>
</p>

</div>

---

Mundus collects personal data from sources you choose, keeps a local history,
and lets applications such as Atlas use it with your permission.
See [product direction and first milestone](docs/product.md) (in Russian). See the [Hevy workout import guide](docs/hevy.md) for CSV and API imports.

## What lives here

Mundus Desktop is the Engine plus a set of native apps that sit on top of it.
This repository owns the Engine and everything around it.

|                  | Path                  | What it is                                                                                                                                                                          |
| ---------------- | --------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| ⚙️ **Engine**    | `runtime/`            | `mundus-engine`: Engine API (`/v1/rpc`, WebSocket), package host and supervisor, focus, activity tracking, updater, tray, autostart. Privileged ops sit behind a one-time UAC grant |
| 🖥️ **Server**    | `runtime/crates/mundus-server/` | `mundus-server`: autonomous headless Mundus Core host (iroh sync, loopback control API, `status`/`stop`/`pair` CLI) on its own data dir — never the Desktop profile |
| 🗄️ **Mundus Core**  | `core/crates/kernel/` | Rust + SQLite data core, hosted in-process by the Engine. Append-only schema, HLC clocks, p2p sync over iroh, relay, or LAN beacon                                                  |
| 🖥️ **Manager**   | `manager/`            | The Engine's control panel: a Rust/GPUI host (`nsh-platform-gpui`) running TSX pages. A separate Cargo workspace with its own `Cargo.lock`                                          |
| 📦 **Packaging** | `desktop/`            | NSIS installer, macOS DMG, release BOM, manifest, and publishing                                                                                                                    |
| 🧪 **Gate**      | `scripts/`            | Local check planner (`check-*.mjs`), `dev.mjs`, `justfile` and `hk.pkl` contracts                                                                                                   |
| 📚 **Docs**      | `docs/`               | Decisions and measurements (`docs/experiments/` is a measurement log, not rules)                                                                                                    |

Atlas reads activity through the [local API](docs/usage-timeline.md).

## Download

Nightly builds ship from `main` at 21:00 UTC.

| Platform   | Artifact                 | Status                                                                |
| ---------- | ------------------------ | --------------------------------------------------------------------- |
| 🪟 Windows | `Mundus-Setup-<ver>.exe` | Primary platform                                                      |
| 🍎 macOS   | `Mundus-<ver>.dmg`       | Built and checked in CI; the DMG is not yet signed or notarized       |
| 🐧 Linux   | none                     | Engine development only, see [`docs/linux-dev.md`](docs/linux-dev.md) |

**→ [Latest release](https://github.com/makekosmos/cortex/releases/latest)**

The macOS DMG is ad-hoc signed but not notarized. On macOS 26 there is no
"Open Anyway" escape hatch for a quarantined unnotarized app, so the
supported Mac install is the curl path (no quarantine is set on curl
downloads):

```sh
curl -fsSL https://raw.githubusercontent.com/makekosmos/cortex/main/desktop/install-macos.sh | bash
```

The script checks the DMG against the sha512 in `manifest.json`, stops a
running Mundus, replaces `/Applications/Mundus Manager.app` and opens it.
Every release's notes carry the same line.

Downloading `Mundus-<ver>.dmg` in a browser works on macOS 15 and earlier via
Privacy & Security → "Open Anyway"; on macOS 26 it requires
`xattr -dr com.apple.quarantine "/Applications/Mundus Manager.app"` after
copying the app to /Applications.

## Architecture

```mermaid
flowchart LR
    atlas["Atlas"]

    manager["Manager<br/><sub>manager/ui · TSX</sub>"]

    subgraph engine["mundus-engine"]
        api["Engine API<br/><sub>/v1/rpc · WebSocket</sub>"]
        host["Package host<br/>+ supervisor"]
        priv["Privileged ops<br/><sub>focus · activity</sub>"]
        updater["Updater · tray · autostart"]
        mundus_core[("Mundus Core<br/><sub>Rust + SQLite</sub>")]
    end

    peers(["Other devices"])
    feed(["GitHub Releases<br/><sub>manifest.json</sub>"])

    atlas --> api
    manager --> api
    api --> host & priv & mundus_core
    mundus_core <-. "iroh · relay · beacon" .-> peers
    updater -. polls .-> feed
```

**One rule shapes the whole design:** apps never talk to the OS or the database
directly. The microphone, hotkeys, text insertion, focus blocking, API keys,
and every SQLite write belong to the Engine. If an app needs a new capability,
it gets a new Engine operation, never a bypass. See
[`docs/write-boundary.md`](docs/write-boundary.md) and
[`docs/exocortex.md`](docs/exocortex.md).

The shipped package is `mundus-engine` with Mundus Core in-process, plus GPUI
components under `resources/components/<name>/`.

## Quick start

Requirements: Rust, Node, Bun and [`just`](https://github.com/casey/just); all
versions are pinned in `toolchain.json` (Rust is mirrored to `rust-toolchain.toml`).
There is no package manager and nothing to install: the `.mjs` scripts run on
Node, the formatter is Bun's own `bun fmt`, and the icons are committed.

```sh
just hooks                        # install the git hooks (hk), once per clone
just dev                          # build the Engine, run the Manager against it
node scripts/dev.mjs --engine-only    # only the Engine (cargo run -p engine)
node scripts/dev.mjs --data-dir DIR   # default: <tmp>/mundus-dev, shared by both
```

`just --list` shows every command.

<details>
<summary><b>Without the wrapper</b></summary>

```sh
MUNDUS_DATA_DIR=/tmp/mundus-dev cargo run -p engine
MUNDUS_DATA_DIR=/tmp/mundus-dev cargo run --manifest-path manager/Cargo.toml
```

`cargo run -p engine` works because the crate sets
`default-run = "mundus-engine"`. The Manager starts the Engine named by
`MUNDUS_ENGINE_PATH` if none is running.

</details>

> [!TIP]
> If an Engine is already healthy in the data dir, the Manager reuses it as is.
> After you change `runtime/`, stop the stale Engine first. Its `pid` is in
> `<data-dir>/engine.lock.json`.

> [!NOTE]
> The first build compiles several hundred crates and is slow. Later builds are
> incremental; `sccache`/`rtk` proxy settings are a local machine choice.

## Checks

Hosted CI is the source of truth for merges. The local gate is not a copy of
CI: it also runs checks that CI does not.

| Where                   | What runs                                                                                                           |
| ----------------------- | ------------------------------------------------------------------------------------------------------------------- |
| **CI · Ubuntu**         | rustfmt for both workspaces, actionlint, `cargo deny check bans`, dependency pins, toolchain versions               |
| **CI · Windows, macOS** | Clippy with `-D warnings`, build, Engine tests via nextest, Manager Clippy/tests/build, macOS native helpers        |
| **Installer smoke**     | On installer PRs and before every nightly: builds the Windows installer, then installs, upgrades, and uninstalls it |
| **Local only**          | brand, source size, test skips, layout, `bun fmt`, core pin, static tests, runtime staging                          |

```sh
just check                 # full local gate (scripts/check-plan-commands.mjs)
just check-affected        # only checks selected by the diff
node scripts/check-plan.mjs --mode worktree   # print the plan: JSON on stdout, reasons on stderr
node scripts/quick-check.mjs   # tight edit → check loop for the crates you touched
just check-manager             # Manager fmt + Clippy + tests
```

The hooks install with `just hooks` (`hk`, configured in `hk.pkl`).
Pre-commit runs only the fast checks; pre-push runs what the pushed commits
affect. Passing
runs are cached by tree hash, so a push right after `just check` skips what
already ran. Do not bypass the hooks with `--no-verify`.

<details>
<summary><b>How the affected-check planner decides</b></summary>

The planner fails closed. Every mode diffs the revision under test against
`merge-base(HEAD, origin/main)`:

- **pre-commit** plans staged changes;
- **worktree** plans tracked and untracked changes on disk;
- **pre-push** plans the union of every pushed commit's diff against its own
  merge base, whether or not the remote ref exists.

A missing merge base, a shallow clone, a non-commit pushed object, or an empty
or malformed push record selects the full check. Checks always run on the
on-disk tree. If a pushed commit's tree differs from it, the hook says that it
certified the working tree, not those commits. The push is not blocked, and CI
covers the pushed commits.

Docs and isolated assets are a no-op, except documents that tests read as
contracts (`DOC_CONTRACTS` in `scripts/check-plan.mjs`), which select the
checks that read them. An edit to a gate definition — `justfile`, `hk.pkl`,
`.oxfmtrc.json`, a workflow — selects the full check, as do shared, lockfile,
build, hook, and unknown changes.
Read the planner's `reasons` field to learn why it chose a full run.

Rust tests cover only the changed crates and their reverse dependencies
(nextest `rdeps`, `scripts/check-plan-rust.mjs`), both in a pre-push and on a
pull request. A push to `main`, a manual CI run, and any change that selects the
full check test the whole workspace.

Pre-commit runs only checks that finish in seconds. It defers Clippy, Rust
tests, runtime staging, and the Manager gate. A change that selects the full
check runs `just check-fast` instead (`scripts/check-plan-commit.mjs`).

Cheap local baseline: layout 0.108 s, source-size test 0.680 s, naming test
0.154 s.

</details>

<details>
<summary><b>Rust tests</b></summary>

The Rust gate runs every workspace library, integration, and Cortex binary test
through [cargo-nextest](https://nexte.st), one process per test
(`cargo install cargo-nextest --locked`; the version is pinned in
`.config/nextest.toml`). Doc-tests are off on library targets
(`doctest = false`) because the workspace has none. Clippy compiles the
elevated Windows service entrypoints, but unprivileged hooks do not run them;
library tests cover their logic.

</details>

## Release pipeline

```mermaid
flowchart LR
    main["main @ HEAD"] --> pre["Preflight<br/><sub>clean main · newer version ·<br/>Engine from same commit</sub>"]
    pre --> bom["BOM<br/><sub>derived, never hand-written</sub>"]
    bom --> build["Build + package<br/><sub>NSIS · DMG</sub>"]
    build --> receipt["release-receipt.v2.json<br/><sub>exact inputs + artifact hashes</sub>"]
    receipt --> publish["publish-release.mjs<br/><sub>rehashes, rejects stale input</sub>"]
    publish --> gh(["GitHub Release<br/><sub>installers + manifest.json</sub>"])
```

A green CI run publishes nothing. The release workflow has two channels, and
they differ in who the build is for:

| Channel   | Trigger  | Version           | Latest badge | Pin on `main`        |
| --------- | -------- | ----------------- | ------------ | -------------------- |
| `nightly` | schedule | `X.Y.Z-nightly.N` | never        | untouched            |
| `stable`  | manual   | `X.Y.Z`           | yes          | bumped and committed |

A nightly is a trial build: it marks the commit it was built from with a tag,
publishes the installers as a GitHub prerelease, and leaves
`desktop/release-versions.json` alone. A nightly that finds nothing new since
the last stable release publishes nothing. The stable release is the one a
person downloads on purpose, and only a manual dispatch cuts it.

Release notes group these commits by Conventional Commit type; see
[the commit and PR title convention](docs/conventional-commits.md).

Never change the version, create tags, or publish by hand unless someone
explicitly asks you to.

```sh
just test-release-bom                                         # BOM, receipt, preflight contracts
node desktop/scripts/release-preflight.mjs --platform win     # preflight only, before any compilation
node desktop/scripts/build-package-components.mjs             # stage GPUI components (Windows)
node desktop/scripts/build-desktop.mjs --platform win         # build + package + verify, writes a receipt
node desktop/scripts/build-desktop.mjs --platform win --dry-run
node desktop/scripts/publish-release.mjs --platform win \
  --receipt desktop/release/release-receipt.v2.json --dry-run # validate publish, no GitHub changes
```

<details>
<summary><b>BOM, manifest, and the updater feed</b></summary>

The release BOM (`desktop/scripts/release-bom.mjs`) is derived from the checkout
at HEAD: commit, release version, Node/Rust pins, target, and Engine API.

Each release carries one release document next to the installers:
`manifest.json` (`desktop/scripts/release-manifest.mjs`, schema
`mundus-release-manifest` v1). It holds the product version, the source
commit, toolchain, and Engine API, and a `platforms` map (`win`, `mac`; `linux`
reserved) with each installer's `file`, `url`, `size`, and `sha512`. The
Windows job creates it; the macOS publish merges its entry in.

The Engine updater (`runtime/src/updater/`) reads
`…/releases/download/nightly/manifest.json` — a rolling pointer release with a
fixed tag (`DEFAULT_FEED_BASE`). It is never `…/releases/latest/…`: that
address follows whichever release GitHub marks as latest, and a component
release (`dictation-v*`) once took the badge and left the product with no
document to read. Every publish — nightly or stable — refreshes the pointer
with that release's `manifest.json`; the pointer holds the document only, and
each `platforms` entry carries the installer's absolute `url` into the versioned
release, so nothing is stored twice.

A release publishes only the installers and `manifest.json`; the BOM and the
receipt stay local build inputs. The nightly planner takes its baseline from
`source.commit`.

The Windows installer is a standalone NSIS script
(`desktop/build/installer.nsi`) compiled by `makensis`. The build downloads the
pinned NSIS bundle when `MUNDUS_NSIS_DIR` is unset. It writes the
provenance JSON and, atomically, the v2 release receipt into the build's
`release/` output directory. `publish-release.mjs` consumes only that receipt. It never builds or packages, and it re-derives the BOM from HEAD, so it
rejects a receipt from any other commit. Signing secrets are never read by the
BOM validator or the provenance emitter.

`just build` runs the whole release build in one go.

</details>

## House rules

- **Dead code goes immediately**, along with tests that only cover it. No
  `#[allow(dead_code)]`. `unwrap_used` and `unreachable` are `deny` in
  `[workspace.lints]`.
- **Files stay small:** more than 300 lines warns, more than 500 fails
  (`scripts/check-source-size.mjs`).
- **No silent skips:** no `#[ignore]` without a reason, and no test that
  "passes" through an early `return`.
- **The Mundus Core schema only grows.** No destructive migrations. Every write to
  synced data bumps the sync version vector.
- **The product is Mundus.** `just check-fast` guards legacy names
  ([`docs/brand-legacy-identifiers.md`](docs/brand-legacy-identifiers.md)).
- **One gpui version.** The Manager pins the same `gpui` as Atlas. Bump them together.

The full rule set for contributors and agents is in [`AGENTS.md`](AGENTS.md).

## Docs

| Topic                     | Doc                                                |
| ------------------------- | -------------------------------------------------- |
| Mundus Core architecture     | [`docs/exocortex.md`](docs/exocortex.md)           |
| Sync: iroh, relay, beacon | [`docs/sync.md`](docs/sync.md)                     |
| Remote node management    | [`docs/remote-management.md`](docs/remote-management.md) |
| Connectors                | [`docs/connectors.md`](docs/connectors.md)         |
| Write boundary            | [`docs/write-boundary.md`](docs/write-boundary.md) |
| Linux development         | [`docs/linux-dev.md`](docs/linux-dev.md)           |
| Packaging and releases    | [`desktop/DEV.md`](desktop/DEV.md)                 |
| Commit and PR titles      | [`docs/conventional-commits.md`](docs/conventional-commits.md) |
| Manager                   | [`manager/README.md`](manager/README.md)           |
