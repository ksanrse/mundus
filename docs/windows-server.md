# Windows server: standalone headless delivery

`mundus-server` is the headless Windows delivery of the Mundus server: the
same Mundus Core stack the Desktop runs, packaged as a single binary plus a
per-user Task Scheduler task. No admin, no service install, no desktop shell.
This document is the delivery contract; the packaging lives in `desktop/`.

Status: the `mundus-server` bin target, zip packaging, installer, BOM target
and CI/nightly plumbing are integrated. Release builds fail closed if the
binary target is absent.

## The CLI inside the Desktop installer

The same `mundus-server.exe` also ships inside the Windows Desktop
installer: `build-backend.mjs` compiles it with the release identity env
alongside the Engine, and `build-desktop.mjs` stages it at
`resources\cli\mundus-server.exe` in the NSIS payload (installed to
`%LOCALAPPDATA%\Programs\Mundus\resources\cli\mundus-server.exe`). The
KOS-306 gates (VERSIONINFO + RT_MANIFEST, asserted in `build-desktop.mjs`)
cover it like every other shipped exe. This is payload shipment only — no
PATH shim, no Task Scheduler registration, no data dir: the standalone zip
above remains the supported headless install path, and the desktop payload
copy exists so Desktop users have the product CLI on disk. The desktop BOM
is unchanged — the CLI rides inside the existing `mundus-desktop` win
artifact under the existing `win` key, like the macOS bundle.

## Layout (all per-user, no admin)

| What | Path | Notes |
| --- | --- | --- |
| Binary | `%LOCALAPPDATA%\Programs\mundus-server\mundus-server.exe` | installed atomically (stage + rename) |
| Config | `%APPDATA%\mundus-server` | pairing code files live here |
| Data | `%LOCALAPPDATA%\mundus-server` | **distinct from the Desktop profile** |
| Lock | `<data>\mundus-server.lock.json` | `{ pid, http_port, auth_token }` once running; never share the token |
| Logs | `<data>\logs\mundus-server.<DATE>` | daily JSON, written by the binary itself |
| Task | Task Scheduler `MundusServer` | per-user ONLOGON, `/RL LIMITED`, no admin |

The config dir is deliberately `%APPDATA%\mundus-server`, not
`%APPDATA%\mundus`: Windows paths are case-insensitive, and `mundus` would
collide with the Desktop profile `%APPDATA%\Mundus`. The data dir is
deliberately not the Desktop Engine's either. Exactly one SQLite writer per
data dir: the server must never open a Desktop Engine data dir, and the
Desktop Engine must never open the server's. `install-windows-server.ps1`
refuses to install when a Desktop lock (`engine.lock.json`) is found in the
server data dir, and refuses to run elevated. The server's own lock file is
`mundus-server.lock.json` — never the Desktop `engine.lock.json`.

## Build

```text
just build-server-windows        # Windows only; or:
node desktop/scripts/build-server-zip-windows.mjs
```

The script runs `cargo build --release --locked --bin mundus-server`, stages
the binary with `desktop/install-windows-server.ps1`, and writes to
`desktop/release/`:

- `mundus-server-<version>-win-x86_64.zip` — the deliverable
- `mundus-server-<version>-win-x86_64.zip.sha512` — sha512 sidecar
- `mundus-server-bom-<version>-win-server.json` — the BOM derived from the checkout

The pack is reproducible: zip entries sorted by name, deflate level 9, DOS
timestamps pinned (`SOURCE_DATE_EPOCH`, clamped to the 1980..2107 DOS range,
default 1980-01-01), no extra fields — the same inputs produce byte-identical
zips on any machine (verified by
`desktop/scripts/build-server-zip-windows.test.mjs`).

The version is the product version: the server BOM reads the `win` pin
(KOS-233, one product one version) under the `win-server` platform key, so
`desktop/release-versions.json` grows no `win-server` key and no version or
tag changes. `MUNDUS_BUILD_VERSION` overrides it for a nightly exactly like
the desktop builds. The BOM target is `x86_64-pc-windows-msvc`
(`desktop/scripts/release-bom.mjs`).

Verify a downloaded zip before extracting:

```text
Get-FileHash -Algorithm SHA512 .\mundus-server-<version>-win-x86_64.zip
# compare with the .sha512 sidecar
```

## Install

Extract the zip and run the installer from the extracted directory (the
execution policy may require an explicit bypass for the installer file
itself; the registered task does not run script files, see below):

```text
powershell -ExecutionPolicy Bypass -File .\install-windows-server.ps1 install .\mundus-server-<version>-win-x86_64.zip
```

The installer refuses to run elevated (a real install is per-user and must
not land in another account's profile), verifies the `.sha512` sidecar when
present, creates the config/data/log dirs, and installs the binary
atomically (same-volume stage + rename, with rollback on failure). It
registers nothing yet. In isolated mode — all three `MUNDUS_SERVER_*_DIR`
test overrides set, so every path is explicit — the elevated refusal is
skipped; that is what lets the fixture tests run on CI runners, which
execute elevated.

## Enable, start, status, logs

```text
powershell -File .\install-windows-server.ps1 enable    # register the per-user ONLOGON task
powershell -File .\install-windows-server.ps1 start     # run it now
powershell -File .\install-windows-server.ps1 status    # task state + lock file
powershell -File .\install-windows-server.ps1 logs      # tail the newest server log
powershell -File .\install-windows-server.ps1 stop      # graceful stop via the server CLI
```

The task action runs the binary through an inbox hidden PowerShell
(`-WindowStyle Hidden -EncodedCommand ...`): a console-subsystem binary
started directly by an ONLOGON task would show a console window at every
logon, and the hidden host keeps the server headless. The encoded command
pins `--data-dir <data>` — the Windows analog of the systemd unit's
`Environment=MUNDUS_DATA_DIR` pin — so the task cannot drift onto the
Desktop profile. Registration goes through `schtasks.exe` (inbox, no admin,
`/RL LIMITED`); no credentials are stored. Stop goes through the server's
own `stop` CLI (graceful loopback control API shutdown), never
`schtasks /End`, which would TerminateProcess the single SQLite writer.

Once running, `<data>\mundus-server.lock.json` holds `{ pid, http_port,
auth_token }`. Prefer `mundus-server status` over reading the lock file
directly — it discovers the lock in the default server data dir itself and
prints status without tokens.

## Update (preserves data)

Download (or build) a newer zip, extract it, and re-run the installer
(`update <zip>`) from the new directory. The installer stops a running
server gracefully first (a running server holds its exe file open), replaces
the binary atomically, re-registers the task on the current paths and
restarts it if it was running. The data dir is never touched: `ark.db`,
`mundus-device-id.txt` and the lock file stay in place.

## Uninstall (preserves data)

```text
powershell -File .\install-windows-server.ps1 uninstall            # remove task + binary, KEEP data and config
powershell -File .\install-windows-server.ps1 uninstall -Purge     # also delete the server config and data dirs
```

Without `-Purge`, the data dir and config dir are left intact (the installer
says where they are). `-Purge` is the only path that deletes anything, and
only those two exact per-user directories — it refuses filesystem roots, the
Desktop profiles and reparse points, and never touches a Desktop Engine
profile.

## First-connection pairing

The server is headless, so the pairing code is shown by the Manager on your
desktop and consumed from a file (never from the command line, so the code
stays out of shell history). `pair` is a **control client of the
already-running task**: it discovers `mundus-server.lock.json` in the default
server data dir and authenticates to the loopback control API. It needs no
`MUNDUS_DATA_DIR` override and no stop/start around it — and it must stay
that way: a second manual server process on the same data dir would violate
the one-SQLite-writer rule.

1. In the Manager: **Девайсы** page → «Код этого компьютера» → **Показать**
   (`pairing.code`). The Manager shows this computer's pairing code.
2. On the server machine, write that code to an owner-only file under the
   server config dir, e.g. `%APPDATA%\mundus-server\pairing-code.txt`
   (create it with a restrictive ACL; the code must not be readable by other
   users).
3. With the task running, pair:

   ```text
   & "$env:LOCALAPPDATA\Programs\mundus-server\mundus-server.exe" pair --code-file "$env:APPDATA\mundus-server\pairing-code.txt"
   ```

4. The Manager lists the incoming request — **Accept** it there, then delete
   the code file.

## Remote management of paired nodes

Once paired, the CLI manages a peer node over the P2P management channel —
no `MUNDUS_AUTH_SECRET` needed after pairing. The full command and route
tables, the auth model and the operation semantics are in
[docs/remote-management.md](remote-management.md). The commands, all run
against the local server and relayed to the peer named by `--node`:

```text
mundus-server.exe status --node DEVICE-ID
mundus-server.exe sync start|stop|pause|resume --node DEVICE-ID
mundus-server.exe policy get --node DEVICE-ID
mundus-server.exe policy set --node DEVICE-ID --policy-file PATH
mundus-server.exe peers --node DEVICE-ID
mundus-server.exe revoke DEVICE-ID --node DEVICE-ID
mundus-server.exe device disable DEVICE-ID --node DEVICE-ID
mundus-server.exe diag --node DEVICE-ID --object-id OBJECT-ID [--unit UNIT]
```

Exit codes: `0` success, `3` the local server is not running, `4` the remote
peer refused or failed the request, `1` any other error.

## CI and nightly plumbing

- `ci.yml` job `server-packaging-windows` (windows-latest): parses the
  installer with the PowerShell language parser and runs the static and
  fixture-driven packaging tests (`desktop/install-windows-server.test.mjs`,
  `desktop/install-windows-server.fixture.test.mjs`,
  `desktop/scripts/build-server-zip-windows.test.mjs`). The fixture tests
  run the installer only against temporary directories with a stub
  `schtasks.exe` and a stub CLI — they never register a real task, never
  execute a real server binary and never touch real profiles.
- `nightly-release.yml` job `release-windows-server` (`needs: [plan]`, like
  `release-linux-server`): builds the zip with `MUNDUS_BUILD_VERSION` and
  uploads it as the workflow artifact `release-windows-server`. It never
  gates the desktop publish and never publishes: no release asset upload, no
  manifest merge. A missing binary or artifact fails the job closed
  (`if-no-files-found: error`). Unlike the Linux tarball — which
  `publish-linux-server` publishes to the GitHub release today — the Windows
  server zip has no publish job yet; that asymmetry is real, not an
  oversight in this document.
- The release BOM gains the `win-server` platform key
  (`desktop/scripts/release-bom.mjs`), reading the `win` version pin like
  the `linux` server key does.

## Tests

```text
node --test desktop/install-windows-server.test.mjs           # static contracts + PowerShell parse check
node --test desktop/install-windows-server.fixture.test.mjs    # fixture-driven installer runs (stubbed)
node --test desktop/scripts/build-server-zip-windows.test.mjs  # zip reproducibility, sidecar, BOM
```

These test files also run in the local gate via `just test-desktop-contracts`
(part of `just test-static`). Nothing in the tests executes the real
`schtasks.exe`, registers a real task, runs a real server binary or touches
real user profiles; the PowerShell parse check only parses, never executes
the installer.

## Open choices (plan §7 resolutions)

- **Archive format: `.zip`.** Inbox extraction on Windows
  (`System.IO.Compression.ZipFile`, no extra tools), deterministic writer
  mirroring the reproducible tar.gz of the Linux/macOS packs.
- **BOM key: `win-server` platform key reading the `win` pin.** Same rule as
  the `linux` server key (KOS-233): no new version pin, no tag changes; the
  desktop `win` BOM is untouched.
- **Registration: `schtasks.exe`, not the ScheduledTasks module.** One inbox
  binary, no module version dependency, and trivially stubbable in tests
  (`MUNDUS_SERVER_SCHTASKS_BIN`, mirroring the macOS `launchctl` seam).
- **Log subdir: `<data>\logs`.** Already the binary's own behavior on every
  platform (`logging.rs` writes `<data-dir>/logs/mundus-server.<DATE>`); the
  installer creates the dir and this document points at it. No separate
  config-dir logs.
