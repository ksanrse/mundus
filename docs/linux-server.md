# Linux server: standalone headless delivery

`mundus-server` is the headless Linux delivery of the Mundus server: the same
Mundus Core stack the Desktop runs, packaged as a single binary plus a per-user
service (systemd `--user` when available, a direct-run background process
otherwise). No root, no sudo, no desktop shell. This document is the
delivery contract; the packaging lives in `desktop/`.

Status: the `mundus-server` bin target, packaging, installer, BOM target and
CI/nightly plumbing are integrated. Release builds fail closed if the binary
target is absent.

## Layout (all per-user)

| What | Path | Notes |
| --- | --- | --- |
| Binary | `~/.local/bin/mundus-server` | installed atomically (stage + rename) |
| Bundle | `~/.local/share/mundus-server/connectors-bundle/` | official connector packages (`catalog.json` + `dist/<id>/`); `MUNDUS_CONNECTORS_BUNDLE_DIR` pins it |
| Config | `~/.config/mundus/` | mode 0700; pairing code files live here |
| Unit | `~/.config/systemd/user/mundus-server.service` | `systemd --user`, no root; systemd backend only |
| Pid file | `~/.local/share/mundus-server/mundus-server.pid` | direct-run backend only (no systemd) |
| Logs | `~/.local/share/mundus-server/logs/` | daily JSON from the binary; direct-run console log inside |
| Data | `~/.local/share/mundus-server/` | mode 0700; **distinct from the Desktop profile** |
| Lock | `<data>/mundus-server.lock.json` | `{ pid, http_port, auth_token }` once running; the auth token must never be shared |

The data dir is deliberately not the Desktop Engine's (`~/.config/Mundus` /
`%APPDATA%\Mundus`). Exactly one SQLite writer per data dir: the server must
never open a Desktop Engine data dir, and the Desktop Engine must never open
the server's. The unit pins `MUNDUS_DATA_DIR=%h/.local/share/mundus-server`
so the service cannot drift onto the Desktop profile, and
`desktop/install-linux.sh` refuses to install when a Desktop lock
(`engine.lock.json`) is found in the server data dir. The server's own lock
file is `mundus-server.lock.json` — never the Desktop `engine.lock.json` —
so the two profiles exclude each other by name as well as by directory.

## Build

```text
just build-server        # Linux only; or:
node desktop/scripts/build-server-tarball.mjs
```

The script runs `cargo build --release --locked --bin mundus-server` (the
focused form of `cargo build --release` for the one binary), stages the
binary with `desktop/install-linux.sh`, `desktop/server/mundus-server.service`
and the official connector packages bundle (`connectors-bundle/`, produced by
the independent connector build `scripts/build-connectors.mjs` — node/bun
only, fail-closed when a connector lacks a valid source `connector.json`),
and writes to `desktop/release/`:

- `mundus-server-<version>-linux-x86_64.tar.gz` — the deliverable
- `mundus-server-<version>-linux-x86_64.tar.gz.sha512` — `sha512sum -c` compatible
- `mundus-server-bom-<version>-linux.json` — the BOM derived from the checkout

The pack is reproducible: tar entries sorted by name, uid/gid 0, mtimes
pinned to the HEAD commit time, and the gzip stream written by Node's zlib
(header mtime 0) — the same inputs produce byte-identical tarballs on any
machine (verified by `desktop/scripts/build-server-tarball.test.mjs`).

The version is the product version: the server BOM reads the `win` pin
(KOS-233, one product one version), so `desktop/release-versions.json` grows
no `linux` key and no version or tag changes. `MUNDUS_BUILD_VERSION`
overrides it for a nightly exactly like the desktop builds. The BOM target
is `x86_64-unknown-linux-gnu` (`desktop/scripts/release-bom.mjs`).

Verify a downloaded tarball before extracting:

```text
sha512sum -c mundus-server-<version>-linux-x86_64.tar.gz.sha512
```

## Install

Extract the tarball and run the installer from the extracted directory:

```text
tar -xzf mundus-server-<version>-linux-x86_64.tar.gz
cd mundus-server-<version>-linux-x86_64
./install-linux.sh          # the installer sits in the extracted directory
```

The installer is strict-mode bash, refuses to run as root, and prints the
exact commands below when it finishes. It creates the config and data dirs
(0700) and installs the binary to `~/.local/bin` atomically. It also places
the bundled official connector packages at
`~/.local/share/mundus-server/connectors-bundle` (fail-closed when the
extracted tarball carries no bundle catalog) — see the next section. The
service backend is chosen automatically:

- **systemd (default)** — when `systemctl` exists: installs the unit to
  `~/.config/systemd/user/` and runs `systemctl --user daemon-reload`.
- **direct-run (fallback)** — when `systemctl` is absent (NAS boxes, minimal
  images): no unit is installed; the server runs as a plain background
  process managed through a pid file (see the next section).

## Bundled official connector packages

The tarball carries `connectors-bundle/` — `catalog.json` plus `dist/<id>/`
with each package's `connector.json` (the Rust `ConnectorManifest` shape:
`id`, `name`, `version`, `entry`, `entrySha256`, `permissions[]`) and
`integrity.json` — next to the binary. The installer places the tree at
`~/.local/share/mundus-server/connectors-bundle` (stage-then-swap, replaced on
every install/update) and pins `MUNDUS_CONNECTORS_BUNDLE_DIR` to it in the
installed user unit; the direct-run start command (installer path and the
printed raw command) exports the same variable. The node resolves the env var
first, then `<exe_dir>/connectors-bundle`, verifies the catalog digests and
each `entrySha256` at bring-up, and installs with no manual file copying.
Uninstall removes the bundle with the binary (shipment payload, not user
data); `--purge` still only deletes the two exact per-user dirs. The full
layout contract and the per-shipment placement table are in
[docs/connectors.md](connectors.md).

## Enable, start, status, logs (systemd backend)

```text
systemctl --user enable --now mundus-server.service   # start now + at every login
systemctl --user status mundus-server.service         # service status
~/.local/bin/mundus-server status                     # CLI status (prints no tokens)
journalctl --user -u mundus-server.service -f         # logs (follow)
systemctl --user stop mundus-server.service           # stop the service
```

The installer also accepts `start`, `stop` and `status` subcommands that
dispatch to the active backend (`./install-linux.sh status` works on both).

## Devices without systemd (direct-run fallback)

On devices where `systemctl` does not exist (NAS appliances, minimal
images), the installer falls back to a **direct-run** backend: the server
runs as a plain background process, no unit file is installed, and the
layout, update and uninstall contract stay exactly the same. Additional
files, all under the data dir:

| What | Path | Notes |
| --- | --- | --- |
| Pid file | `<data>/mundus-server.pid` | written by the launcher; update/uninstall manage the server through it |
| Console log | `<data>/logs/mundus-server.console.log` | stdout/stderr of the background process |
| Daily logs | `<data>/logs/mundus-server.<DATE>` | written by the binary itself, same as the systemd path |

Exact commands (printed by the installer; they work from any directory):

```text
start:  nohup ~/.local/bin/mundus-server --data-dir ~/.local/share/mundus-server \
          >>~/.local/share/mundus-server/logs/mundus-server.console.log 2>&1 </dev/null &
        echo $! > ~/.local/share/mundus-server/mundus-server.pid
stop:   ~/.local/bin/mundus-server stop --data-dir ~/.local/share/mundus-server \
          && rm -f ~/.local/share/mundus-server/mundus-server.pid
status: ~/.local/bin/mundus-server status
logs:   tail -f ~/.local/share/mundus-server/logs/mundus-server.console.log
```

Or through the installer while the extracted directory exists:
`./install-linux.sh start | stop | status`.

Behavior notes:

- `--data-dir` pins the server to its own data dir (the systemd unit pins
  the equivalent env var; the Windows task pins the same flag), so a stray
  environment cannot drift it onto the Desktop profile.
- Always start through the printed command or the installer subcommand: the
  pid file is what update and uninstall use to find the running server. A
  server started some other way is invisible to them.
- Stop is graceful first (`mundus-server stop`, the loopback control API —
  the single SQLite writer and the lock file need a clean shutdown), with a
  bounded SIGTERM fallback that only fires when `/proc/<pid>/cmdline`
  confirms the pid is really the installed binary. A stale pid file never
  kills a stranger process; `kill -9` is never used.
- Update re-run from a newer tarball stops a running direct-run server,
  swaps the binary atomically and restarts it; uninstall stops it and
  removes the binary and pid file (`--purge` still only deletes the two
  exact per-user dirs).
- There is no login hook without systemd: `nohup` survives the installing
  shell exiting, but an SSH session teardown can still take the process
  group down on some appliances. For survive-reboot/survive-session operation
  start it under `setsid`/`tmux`, or from the device's own init (cron
  `@reboot`, rc.local) — that choice belongs to the device owner.

Once running, `<data>/mundus-server.lock.json` holds `{ pid, http_port,
auth_token }` — the same shape as the Desktop `engine.lock.json`, under the
server's own name and dir. The lock file carries the loopback auth token:
never paste or share it, and never share pairing codes. Prefer
`mundus-server status` over reading the lock file directly — it discovers
the lock in the default server data dir itself and prints status without
tokens. Stop it gracefully, never by killing the process: the single SQLite
writer and the lock file need a clean shutdown. On the systemd backend stop
through the service manager (`systemctl --user stop mundus-server.service`);
on the direct-run backend use `mundus-server stop` (or
`./install-linux.sh stop`), never `kill -9`.

## Update (preserves data)

Download (or build) a newer tarball, extract it, and re-run the installer
(`install-linux.sh`) from the new directory. The installer stops a running
service, replaces the binary, unit and connector bundle atomically, and starts
the service again if it was active. The data dir is never touched: `ark.db`,
`mundus-device-id.txt` and the lock file stay in place. On the direct-run
backend the same holds: a running server (found through the pid file) is
stopped gracefully, the binary is swapped, and it is started again.

## Uninstall (preserves data)

```text
./install-linux.sh --uninstall          # remove unit + binary + service, KEEP data and config
./install-linux.sh --uninstall --purge  # also delete ~/.local/share/mundus-server and ~/.config/mundus
```

Without `--purge`, the data dir and config dir are left intact (the installer
says where they are). `--purge` is the only path that deletes anything, and
only those two exact per-user directories — never a Desktop Engine profile.

## First-connection pairing

The server is headless, so the pairing code is shown by the Manager on your
desktop and consumed from a file (never from the command line, so the code
stays out of shell history). `pair` is a **control client of the
already-running service**: it discovers `mundus-server.lock.json` in the
default server data dir and authenticates to the loopback control API. It
needs no `MUNDUS_DATA_DIR` override and no stop/start around it — and it
must stay that way: a second manual server process on the same data dir
would violate the one-SQLite-writer rule.

1. In the Manager: **Девайсы** page → «Код этого компьютера» → **Показать**
   (`pairing.code`). The Manager shows this computer's pairing code.
2. On the server machine, write that code to an owner-only file:

   ```text
   install -m 600 /dev/stdin ~/.config/mundus/pairing-code.txt
   # paste the code, then Ctrl-D
   ```

3. With the server running (`mundus-server.service` on the systemd backend,
   the direct-run process otherwise), pair:

   ```text
   ~/.local/bin/mundus-server pair --code-file ~/.config/mundus/pairing-code.txt
   ```

4. The Manager lists the incoming request — **Accept** it there, then delete
   the code file:

   ```text
   shred -u ~/.config/mundus/pairing-code.txt 2>/dev/null || rm -f ~/.config/mundus/pairing-code.txt
   ```

## Remote management of paired nodes

Once paired, the CLI manages a peer node over the P2P management channel —
no `MUNDUS_AUTH_SECRET` needed after pairing. The full command and route
tables, the auth model and the operation semantics are in
[docs/remote-management.md](remote-management.md). The commands, all run
against the local server and relayed to the peer named by `--node`:

```text
~/.local/bin/mundus-server status --node DEVICE-ID
~/.local/bin/mundus-server sync start|stop|pause|resume --node DEVICE-ID
~/.local/bin/mundus-server policy get --node DEVICE-ID
~/.local/bin/mundus-server policy set --node DEVICE-ID --policy-file PATH
~/.local/bin/mundus-server peers --node DEVICE-ID
~/.local/bin/mundus-server revoke DEVICE-ID --node DEVICE-ID
~/.local/bin/mundus-server device disable DEVICE-ID --node DEVICE-ID
~/.local/bin/mundus-server diag --node DEVICE-ID --object-id OBJECT-ID [--unit UNIT]
```

Exit codes: `0` success, `3` the local server is not running, `4` the remote
peer refused or failed the request, `1` any other error.

## CI and nightly plumbing

- `ci.yml` job `server-packaging` (ubuntu-24.04): `bash -n` on the installer,
  the static packaging tests (`desktop/install-linux.test.mjs`,
  `desktop/scripts/build-server-tarball.test.mjs`) and the fixture tests
  (`desktop/install-linux.fixture.test.mjs`), which execute the installer on
  the Linux runner against a temporary `HOME`, a stub CLI and a `PATH`
  without `systemctl` — the direct-run fallback is exercised for real. No
  real profile, service manager or sudo is touched.
- `nightly-release.yml` job `release-linux-server` (`needs: [plan]`, like
  `release-mac`): builds the tarball with `MUNDUS_BUILD_VERSION` and uploads
  it as the workflow artifact `release-linux-server`. It never gates the
  Windows/mac publish. A missing binary or artifact fails the job closed
  (`if-no-files-found: error`).
- `nightly-release.yml` job `publish-linux-server` (`needs: [plan, release,
  release-linux-server]`, the KOS-349 ordering pattern): downloads the
  artifact and publishes it — `publish-release.mjs --platform linux` uploads
  the tarball to the GitHub release and merges `platforms.linux` into
  `manifest.json`, then `just verify-channel-linux` checks the feed. The
  Linux server tarball IS published today; the Windows server zip is not
  (see `docs/windows-server.md`).
- The release BOM gains the `linux` target
  (`desktop/scripts/release-bom.mjs`); the manifest schema already reserves
  the `linux` platform key (`desktop/scripts/release-manifest.mjs`).

## aarch64 (ARM64) assessment — owner decision pending

`desktop/scripts/build-server-tarball.mjs` is x86_64-only today
(`SERVER_ARCH = "x86_64"`, artifact stem `...-linux-x86_64`, BOM target
`x86_64-unknown-linux-gnu`). ARM64 Linux (Raspberry Pi, ARM VPS) is **not**
supported, and this is deliberately not half-implemented. Exactly what is
missing:
1. **Packaging script**: `build-server-tarball.mjs` hardcodes the arch; it
   needs an arch parameter (the macOS sibling
   `build-server-tarball-macos.mjs` already has `appleArch()`), an
   `aarch64-unknown-linux-gnu` entry in `release-bom.mjs` `TARGETS`, and the
   artifact naming `...-linux-aarch64`.
2. **CI runner**: `release-linux-server` runs on `ubuntu-24.04` (x86_64).
   Two options, both owner decisions: (a) cross-compile on the x86_64 runner
   — needs `rustup target add aarch64-unknown-linux-gnu` plus the
   `gcc-aarch64-linux-gnu` linker (apt) because `ring` (iroh `tls-ring`)
   and bundled `rusqlite` compile C/asm; (b) a native ARM runner
   (`ubuntu-24.04-arm` hosted runners) — availability/billing for this repo
   is an owner call.
3. **Verification gap**: an aarch64 binary cannot be smoke-run on an x86_64
   runner without qemu-user; no Linux server smoke story exists on any arch
   today (the job only packs). A cross-built tarball would ship unexercised.
4. **Not missing**: `install-linux.sh` and the direct-run fallback are
   arch-agnostic (no change needed); the dependency tree cross-compiles in
   principle (pure-Rust stack plus ring/bundled SQLite, both handled by
   `gcc-aarch64-linux-gnu`), but that is unproven until a real cross build
   runs in CI.

Recommended next step for the owner: pick runner strategy (2), then implement
(1) behind it; do not advertise ARM64 tarballs before (3) has an answer.

## Tests

```text
node --test desktop/install-linux.test.mjs               # static: installer + unit contracts
node --test desktop/install-linux.fixture.test.mjs        # executes the installer (Linux hosts only)
node --test desktop/scripts/build-server-tarball.test.mjs # fixture tarball, reproducibility (Linux)
bash -n desktop/install-linux.sh                         # shell syntax
```

The static tests also run in the local gate via `just test-desktop-contracts`
(part of `just test-static`); the fixture file is wired into the ci.yml
`server-packaging` job (the justfile recipe list is maintained separately).
The fixture tests execute the installer only against a temporary `HOME` with
a stub CLI and a `PATH` without `systemctl`; on non-Linux hosts they skip
explicitly. Nothing in the tests executes the real `systemctl`, `sudo`, or a
real server binary.
