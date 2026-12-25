# Linux server: standalone headless delivery

`mundus-server` is the headless Linux delivery of the Mundus server: the same
Engine/ARK stack the Desktop runs, packaged as a single binary plus a per-user
systemd service. No root, no sudo, no desktop shell. This document is the
delivery contract; the packaging lives in `desktop/`.

Status: the packaging, installer, BOM target and CI/nightly plumbing are in
place. The `mundus-server` bin target itself is assumed — produced by
`cargo build --release` — and lands separately; until then the build script
reports NOT_BUILT (see [Build](#build)).

## Layout (all per-user)

| What | Path | Notes |
| --- | --- | --- |
| Binary | `~/.local/bin/mundus-server` | installed atomically (stage + rename) |
| Config | `~/.config/mundus/` | mode 0700; pairing code files live here |
| Unit | `~/.config/systemd/user/mundus-server.service` | `systemd --user`, no root |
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
binary with `desktop/install-linux.sh` and
`desktop/server/mundus-server.service`, and writes to `desktop/release/`:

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

Until the `mundus-server` bin target exists in the workspace, pass
`--skip-if-no-bin-target` (what `just build-server` and the nightly job do):
the script prints NOT_BUILT and exits 0. Drop the flag once the target lands.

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

The installer is strict-mode bash, refuses to run as root, uses only
`systemctl --user`, and prints the exact commands below when it finishes.
It creates the config and data dirs (0700), installs the binary to
`~/.local/bin` atomically, installs the unit, and runs
`systemctl --user daemon-reload`.

## Enable, start, status, logs

```text
systemctl --user enable --now mundus-server.service   # start now + at every login
systemctl --user status mundus-server.service         # service status
~/.local/bin/mundus-server status                     # CLI status (prints no tokens)
journalctl --user -u mundus-server.service -f         # logs (follow)
systemctl --user stop mundus-server.service           # stop the service
```

Once running, `<data>/mundus-server.lock.json` holds `{ pid, http_port,
auth_token }` — the same shape as the Desktop `engine.lock.json`, under the
server's own name and dir. The lock file carries the loopback auth token:
never paste or share it, and never share pairing codes. Prefer
`mundus-server status` over reading the lock file directly — it discovers
the lock in the default server data dir itself and prints status without
tokens. Stop the service through the service manager
(`systemctl --user stop mundus-server.service`), not by killing the process:
the single SQLite writer and the lock file need a clean shutdown.

## Update (preserves data)

Download (or build) a newer tarball, extract it, and re-run the installer
(`install-linux.sh`) from the new directory. The installer stops a running
service, replaces the binary and unit atomically, and starts the service
again if it was active. The data dir is never touched: `ark.db`,
`mundus-device-id.txt` and the lock file stay in place.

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

1. In the Manager: **Server** page → «Код этого компьютера» → **Показать**
   (`pairing.code`). The Manager shows this computer's pairing code.
2. On the server machine, write that code to an owner-only file:

   ```text
   install -m 600 /dev/stdin ~/.config/mundus/pairing-code.txt
   # paste the code, then Ctrl-D
   ```

3. With `mundus-server.service` running, pair:

   ```text
   ~/.local/bin/mundus-server pair --code-file ~/.config/mundus/pairing-code.txt
   ```

4. The Manager lists the incoming request — **Accept** it there, then delete
   the code file:

   ```text
   shred -u ~/.config/mundus/pairing-code.txt 2>/dev/null || rm -f ~/.config/mundus/pairing-code.txt
   ```

## CI and nightly plumbing

- `ci.yml` job `server-packaging` (ubuntu-24.04): `bash -n` on the installer
  plus the static and fixture-driven packaging tests
  (`desktop/install-linux.test.mjs`,
  `desktop/scripts/build-server-tarball.test.mjs`).
- `nightly-release.yml` job `release-linux-server` (`needs: [plan]`, like
  `release-mac`): builds the tarball with `MUNDUS_BUILD_VERSION` and uploads
  it as the workflow artifact `release-linux-server`. It never gates the
  Windows/mac publish and never publishes: no release asset upload, no
  manifest merge. Until the bin target lands it reports NOT_BUILT and
  uploads nothing (`if-no-files-found: warn`).
- The release BOM gains the `linux` target
  (`desktop/scripts/release-bom.mjs`); the manifest schema already reserves
  the `linux` platform key (`desktop/scripts/release-manifest.mjs`), so a
  future publish channel can merge a `platforms.linux` entry without a
  schema change.

## Tests

```text
node --test desktop/install-linux.test.mjs              # static: installer + unit contracts
node --test desktop/scripts/build-server-tarball.test.mjs  # fixture tarball, reproducibility (Linux)
bash -n desktop/install-linux.sh                        # shell syntax
```

Both test files also run in the local gate via `just test-desktop-contracts`
(part of `just test-static`). Nothing in the tests executes the installer,
`systemctl`, or `sudo`.
