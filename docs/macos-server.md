# macOS server: per-user headless Mundus Server

The Mundus Server (`mundus-server`) is the autonomous headless sync node: the
same Rust kernel/store/domain/sync/net stack as the Desktop Engine, sharing
`kernel::service::MundusCoreService`, packaged per-user for macOS and kept alive by a
launchd user agent. It is a separate product surface from the Desktop app:
the server and the Desktop Engine must never open the same SQLite data dir
concurrently.

Status of this document: the packaging (tarball, installer, launchd unit,
tests) is implemented and tested on macOS, and the `mundus-server` cargo bin
target is in the workspace, so the tarball build produces a real binary. The
pairing flow below describes the `mundus-server` CLI contract
(`pair --code-file`, `status`, `stop`); it has not been exercised end-to-end
against a real binary on a real device yet.

## Layout (per-user, no root)

```text
binary   ~/.local/bin/mundus-server
config   ~/.config/mundus                  (mode 0700)
data     ~/.local/share/mundus-server      (mode 0700; distinct from Desktop)
lock     ~/.local/share/mundus-server/mundus-server.lock.json
logs     ~/.local/share/mundus-server/logs/
launchd  ~/Library/LaunchAgents/mundus-server.plist   (label computer.mundus.server)
```

The Desktop Engine on macOS lives in `~/Library/Application Support/Mundus`
with its own `engine.lock.json`. The installer refuses to install into a data
dir that contains a Desktop `engine.lock.json` or that equals the Desktop data
dir, and it refuses to run as root.

The launchd unit runs the binary directly (no shell wrapper), pins
`MUNDUS_DATA_DIR` to the server data dir, uses umask 0077, and restarts the
server on failure only (`KeepAlive` with `SuccessfulExit=false`): a clean stop
stays down, a crash is restarted.

## Build the tarball

```sh
node desktop/scripts/build-server-tarball-macos.mjs --out-dir desktop/release/server
```

The script derives the version from `desktop/release-versions.json` (mac
channel) and the commit from HEAD, and writes three files next to each other:

```text
mundus-server-<version>-macos-<arch>.tar.gz        binary + installer + plist template
mundus-server-<version>-macos-<arch>.tar.gz.sha512 shasum -a 512 sidecar
mundus-server-<version>-macos-<arch>.bom.json      BOM: commit, version, target, entry hashes
```

The tarball is reproducible: entries sorted by name, fixed modes (0755 binary
and installer, 0644 plist), fixed mtimes (`SOURCE_DATE_EPOCH` or 0), uid/gid 0,
and a fixed gzip header (mtime 0). Identical inputs give byte-identical output.
There is no publish channel for the macOS server tarball yet (unlike the
Linux tarball, which `nightly-release.yml` publishes); the operator installs
from the local tarball. `--skip-if-no-bin-target` still exits 0 with a
`NOT_BUILT` notice for isolated fixtures where the bin target is absent; in
this checkout the target exists, so a missing binary fails the build loudly.

## Install and run

```sh
bash desktop/install-macos-server.sh install desktop/release/server/mundus-server-<version>-macos-arm64.tar.gz
bash desktop/install-macos-server.sh enable     # load the launchd agent (starts the server)
bash desktop/install-macos-server.sh start      # kickstart a loaded agent
bash desktop/install-macos-server.sh status     # launchd state + lock file pid
bash desktop/install-macos-server.sh logs       # tail the newest server log
bash desktop/install-macos-server.sh stop       # unload the agent; stays down
```

`install` verifies the `.sha512` sidecar when present, stages on the same
volume and swaps the binary and plist atomically (rename, with rollback on
failure). `update <tarball>` does the same and preserves `ark.db` and
`mundus-device-id.txt` in the data dir; if the service is loaded it is
restarted on the new binary. `uninstall` removes the binary and the launchd
plist but preserves config and data; `uninstall --purge` additionally deletes
exactly `~/.config/mundus` and `~/.local/share/mundus-server` (it refuses
symlinked or unexpected paths).

The server binary itself also answers `mundus-server status` (control-lock
state) and `mundus-server stop` (graceful shutdown through the loopback
authenticated control lock; with `SuccessfulExit=false` launchd does not
restart it).

## First connection (pairing with Manager)

1. Manager shows a pairing code.
2. The operator writes the code to a mode-0600 file, for example:

   ```sh
   umask 077
   cat > ~/.config/mundus/pairing-code.txt    # paste the code, save
   ```

3. With the launchd service already running (`enable`/`start` above — never a
   second manual server process), the operator runs:

   ```sh
   ~/.local/bin/mundus-server pair --code-file ~/.config/mundus/pairing-code.txt
   ```

   The code travels in the file, not in argv, so it never appears in process
   listings or launchd logs. The command talks to the already-running server
   through the loopback authenticated control lock
   (`~/.local/share/mundus-server/mundus-server.lock.json`, owner-only).
4. Manager explicitly Accepts the pairing request.
5. Delete the code file: `rm ~/.config/mundus/pairing-code.txt`.

## Tests

```sh
node --test desktop/scripts/build-server-tarball-macos.test.mjs
node --test desktop/install-macos-server.test.mjs
bash -n desktop/install-macos-server.sh
plutil -lint desktop/server/mundus-server.plist
```

The tests use temporary `HOME` directories and a stub `launchctl`
(`MUNDUS_SERVER_LAUNCHCTL_BIN`); they never execute the real `launchctl`,
never open UI and never touch real profiles.

## Limitations

- Real pairing, WAN sync and reconnect behavior are untested end-to-end
  against a real binary on a real device; the tests use stubs.
- The launchd unit writes stdout/stderr into `<data>/logs/`; that directory is
  created at install time, so deleting the data dir while the agent is loaded
  breaks logging until reinstall.
- No codesigning/notarization story for the server binary yet; the tarball is
  a local operator artifact, not a distributed release.

## The CLI inside Mundus.app

The same `mundus-server` binary also ships inside the desktop app bundle:
`package-macos-dmg.mjs` stages it at
`Mundus.app/Contents/MacOS/mundus-server` next to `mundus-engine`, and the
inside-out codesign pass (`macos-codesign.mjs` walks every Mach-O in the
bundle) signs it with the app. `just build-mac` compiles it together with the
Engine (`desktop/scripts/build-macos-native.mjs`), so the nightly DMG carries
the CLI with no extra release job. Desktop users reach it at
`/Applications/Mundus.app/Contents/MacOS/mundus-server`; the headless install
paths above stay the way to run it as a service.

## Homebrew (prepared, not published)

A tap formula for the macOS Server+CLI is prepared at
`desktop/homebrew/Formula/mundus-server.rb` with exact publish steps in
`desktop/homebrew/README.md`. It is **not published**: no tap repository
exists and no CI job publishes the macOS server tarball yet — both need an
owner decision. Do not copy the formula into a tap or install from it as-is;
its `version`/`url`/`sha256` are placeholders.
