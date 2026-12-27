import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import path from "node:path";
import { test } from "node:test";

// Static contract tests for the headless Linux server delivery: the installer
// shell script and the systemd user unit. Pure file reads — no installer,
// systemctl, or sudo is ever executed here (docs/linux-server.md). The
// fixture tests that DO execute the installer live in
// desktop/install-linux.fixture.test.mjs (Linux hosts only).

const desktopDir = import.meta.dirname;
const script = readFileSync(path.join(desktopDir, "install-linux.sh"), "utf8");
const unit = readFileSync(path.join(desktopDir, "server", "mundus-server.service"), "utf8");

test("the installer is strict-mode bash and never escalates", () => {
  assert.match(script, /^#!\/usr\/bin\/env bash$/m);
  assert.match(script, /^set -euo pipefail$/m);
  // Comments may say "no sudo"; code may not contain it.
  const code = script
    .split("\n")
    .filter((line) => !line.trimStart().startsWith("#"))
    .join("\n");
  assert.doesNotMatch(code, /\bsudo\b/);
  assert.doesNotMatch(code, /^\s*su\b/m);
  // Root is refused, not used: the script must run as the owning user.
  assert.match(script, /\[ "\$\{EUID\}" -ne 0 \]/);
  assert.match(script, /Linux-only/);
});

test("every systemctl invocation is a --user invocation", () => {
  // Command positions only: line start or after a shell separator. Quoted
  // mentions (die/say messages) and `command -v` probes are not invocations.
  const calls = [...script.matchAll(/(?:^\s*|[|&;{]\s*)systemctl\b[^|;&\n]*/gm)].map((m) =>
    m[0].replace(/^\s*[|&;{]?\s*/, ""),
  );
  assert.ok(calls.length >= 5, "expected the installer to manage the user service");
  for (const call of calls) assert.match(call, /^systemctl --user\b/, call);
  assert.doesNotMatch(unit, /^\s*User=/m);
});

test("the install layout is the per-user server layout", () => {
  for (const expected of [
    'BIN_DEST="$HOME/.local/bin/mundus-server"',
    'BUNDLE_DEST="$DATA_DIR/connectors-bundle"',
    'CONFIG_DIR="$HOME/.config/mundus"',
    'UNIT_DEST="$HOME/.config/systemd/user/$UNIT_NAME"',
    'DATA_DIR="$HOME/.local/share/mundus-server"',
    'LOCK_NAME="mundus-server.lock.json"',
    'UNIT_NAME="mundus-server.service"',
  ])
    assert.ok(script.includes(expected), `missing ${expected}`);
  // Config and data dirs are owner-only.
  assert.match(script, /chmod 700 "\$CONFIG_DIR" "\$DATA_DIR"/);
});

test("the installer refuses to share a Desktop Engine data dir", () => {
  // Exactly one SQLite writer per data dir: a Desktop lock name in the
  // server data dir is a hard stop, not a warning.
  assert.match(script, /DESKTOP_LOCK_NAME="engine\.lock\.json"/);
  assert.match(script, /\[ ! -e "\$DATA_DIR\/\$DESKTOP_LOCK_NAME" \]/);
  assert.match(script, /refusing to share a data dir/);
});

test("the binary swap is atomic and the update preserves data", () => {
  // Stage beside the destination, then rename on the same volume.
  assert.match(script, /install -m 0755 "\$SCRIPT_DIR\/mundus-server" "\$tmp_bin"/);
  assert.match(script, /mv -f -- "\$tmp_bin" "\$BIN_DEST"/);
  // A running service is stopped for the swap and started again after it.
  assert.match(script, /systemctl --user stop "\$UNIT_NAME"/);
  assert.match(script, /systemctl --user start "\$UNIT_NAME"/);
  // The install path creates the data dir but never deletes anything in it:
  // the only rm -rf in the script sits in the uninstall --purge branch
  // (asserted by the uninstall test below).
  assert.match(script, /mkdir -p "\$CONFIG_DIR" "\$DATA_DIR"/);
});

test("uninstall preserves data unless --purge is passed explicitly", () => {
  assert.match(script, /--uninstall/);
  assert.match(script, /--purge/);
  // rm -rf appears only on exact, named paths: the purge branch (the two
  // server dirs) and the connector-bundle payload swap/removal (never user
  // data — the bundle is shipment payload like the binary).
  const rmRfLines = script.split("\n").filter((line) => line.includes("rm -rf"));
  assert.ok(rmRfLines.length >= 1);
  const purgeLines = rmRfLines.filter((line) => line.includes('rm -rf "$DATA_DIR" "$CONFIG_DIR"'));
  assert.equal(purgeLines.length, 1, "exactly one purge rm -rf, on the two server dirs");
  const purgeAt = script.indexOf('if [ "$PURGE" = 1 ]');
  assert.ok(purgeAt >= 0 && script.indexOf('rm -rf "$DATA_DIR" "$CONFIG_DIR"') > purgeAt);
  for (const line of rmRfLines) {
    if (line === purgeLines[0]) continue;
    assert.match(
      line,
      /rm -rf "\$(tmp_bundle|BUNDLE_DEST)"/,
      `rm -rf outside the purge branch must target only the bundle payload: ${line}`,
    );
  }
  // The preserved-data message names both dirs.
  assert.match(script, /data preserved at \$DATA_DIR and config at \$CONFIG_DIR/);
});

test("the installer places the official connector bundle and pins its env var", () => {
  // Fail closed when the extracted tarball carries no bundle.
  assert.match(script, /\[ -f "\$BUNDLE_SRC\/catalog\.json" \]/);
  assert.match(script, /no connectors-bundle\/catalog\.json next to this script/);
  // Placed under the data dir with a stage-then-swap replace.
  assert.match(script, /BUNDLE_SRC="\$SCRIPT_DIR\/connectors-bundle"/);
  assert.match(script, /cp -R "\$BUNDLE_SRC" "\$tmp_bundle"/);
  assert.match(script, /mv -f -- "\$tmp_bundle" "\$BUNDLE_DEST"/);
  // Removed on uninstall (payload, like the binary), never on plain update.
  const uninstallFn = script.slice(script.indexOf("uninstall() {"));
  assert.match(uninstallFn, /rm -rf "\$BUNDLE_DEST"/);
  // The env pin reaches both backends: the shipped unit and the direct-run
  // start (installer path and the printed raw command).
  assert.match(
    unit,
    /^Environment=MUNDUS_CONNECTORS_BUNDLE_DIR=%h\/\.local\/share\/mundus-server\/connectors-bundle$/m,
  );
  assert.match(script, /MUNDUS_CONNECTORS_BUNDLE_DIR="\$BUNDLE_DEST" \\/);
  assert.match(script, /start:  MUNDUS_CONNECTORS_BUNDLE_DIR="\$BUNDLE_DEST" nohup "\$BIN_DEST"/);
  // The printed layout names the bundle.
  assert.match(script, /bundle  \$BUNDLE_DEST  \(official connector packages/);
});

test("the installer prints the exact enable/start/status/logs commands", () => {
  assert.match(script, /systemctl --user enable --now \$UNIT_NAME/);
  assert.match(script, /systemctl --user status \$UNIT_NAME/);
  assert.match(script, /\$BIN_DEST status/);
  assert.match(script, /journalctl --user -u \$UNIT_NAME -f/);
  assert.match(script, /systemctl --user stop \$UNIT_NAME/);
  assert.match(script, /systemctl --user daemon-reload/);
});

test("the printed commands never expose auth tokens or pairing codes", () => {
  // The lock file carries the loopback auth token: the installer must warn
  // about it and never read it out (no cat of the lock, no token echo).
  assert.match(script, /holds the auth token — do not share/);
  assert.doesNotMatch(script, /cat\s+[^\n]*lock/i);
  assert.doesNotMatch(script, /auth_token/);
});

test("the installer prints the Manager-code pairing flow with --code-file", () => {
  // The pairing block is the printed heredoc tail: from its marker line to
  // the heredoc terminator (not into the uninstall function below it).
  const start = script.indexOf("First-connection pairing");
  const end = script.indexOf("\nEOF\n", start);
  assert.ok(start >= 0 && end > start);
  const pairing = script.slice(start, end);
  assert.match(pairing, /Devices \(Девайсы\) page/);
  assert.match(pairing, /\$BIN_DEST pair --code-file \$CONFIG_DIR\/pairing-code\.txt/);
  // The code file is owner-only and removed after pairing.
  assert.match(pairing, /install -m 600 \/dev\/stdin \$CONFIG_DIR\/pairing-code\.txt/);
  assert.match(pairing, /rm -f \$CONFIG_DIR\/pairing-code\.txt/);
  // pair is a control client of the RUNNING service: it discovers the lock
  // in the default server data dir itself, so the flow needs no data-dir
  // override and no stop/start around pair — a second manual server process
  // on the same data dir would violate the one-writer rule.
  assert.doesNotMatch(pairing, /MUNDUS_DATA_DIR/);
  assert.doesNotMatch(pairing, /systemctl/);
  assert.match(pairing, /With the service running, pair/);
  assert.match(pairing, /discovers \$LOCK_NAME in the default server data dir/);
  // The Manager accepts the incoming request before the code file is deleted.
  assert.match(pairing, /Accept the incoming request in the Manager/);
  // The whole installer never needs a data-dir override for pairing.
  assert.doesNotMatch(script, /MUNDUS_DATA_DIR/);
});

test("the unit runs the server binary on the distinct server data dir", () => {
  assert.match(unit, /^\[Unit\]$/m);
  assert.match(unit, /^\[Service\]$/m);
  assert.match(unit, /^\[Install\]$/m);
  assert.match(unit, /^ExecStart=%h\/\.local\/bin\/mundus-server$/m);
  assert.match(unit, /^Environment=MUNDUS_DATA_DIR=%h\/\.local\/share\/mundus-server$/m);
  assert.match(unit, /^Environment=MUNDUS_HEADLESS=1$/m);
  assert.match(unit, /^WantedBy=default\.target$/m);
  assert.match(unit, /^Restart=on-failure$/m);
  assert.match(unit, /^UMask=0077$/m);
});

test("the unit never points at the Desktop Engine profile", () => {
  // Comments may name the Desktop lock to warn about it; directives may not.
  const directives = unit
    .split("\n")
    .filter((line) => !line.startsWith("#"))
    .join("\n");
  assert.doesNotMatch(directives, /engine\.lock\.json/);
  assert.doesNotMatch(directives, /\.config\/Mundus/);
  assert.doesNotMatch(directives, /mundus-engine/);
  assert.doesNotMatch(directives, /\bsudo\b/);
});

test("the installer falls back to direct-run when systemctl is absent", () => {
  // systemd stays the default, but a missing systemctl is no longer fatal:
  // NAS boxes without systemd get the direct-run backend instead.
  assert.doesNotMatch(script, /systemd is required/);
  assert.match(script, /command -v systemctl/);
  assert.match(script, /USE_SYSTEMD=1/);
  // The direct-run layout lives under the same per-user data dir.
  for (const expected of [
    'PID_FILE="$DATA_DIR/mundus-server.pid"',
    'LOG_DIR="$DATA_DIR/logs"',
    'CONSOLE_LOG="$LOG_DIR/mundus-server.console.log"',
  ])
    assert.ok(script.includes(expected), `missing ${expected}`);
});

test("the direct-run backend starts a pinned background process with a pid file", () => {
  // --data-dir pins the server to its own data dir (the Windows task pins
  // the same flag; the systemd unit pins the env var), so a stray
  // environment cannot drift it onto the Desktop profile.
  assert.match(
    script,
    /nohup "\$BIN_DEST" --data-dir "\$DATA_DIR" >>"\$CONSOLE_LOG" 2>&1 <\/dev\/null &/,
  );
  assert.match(script, /echo \$! >"\$PID_FILE"/);
  // The pid file is what update/uninstall use to manage the server.
  assert.match(script, /direct_running\(\)/);
  assert.match(script, /kill -0 "\$pid"/);
});

test("the direct-run stop is graceful first and never kills a stranger", () => {
  // Graceful stop through the server's own control API, never kill -9: the
  // single SQLite writer and the lock file need a clean shutdown.
  assert.match(script, /"\$BIN_DEST" stop --data-dir "\$DATA_DIR"/);
  assert.doesNotMatch(script, /kill -9/);
  // SIGTERM only as a bounded fallback, and only when /proc confirms the pid
  // is really our binary — a stale pid file must never kill a stranger.
  assert.match(script, /\/proc\/\$pid\/cmdline/);
  assert.match(script, /grep -qx "\$BIN_DEST"/);
  assert.match(script, /refusing to kill it/);
});

test("start, stop and status subcommands dispatch on the backend", () => {
  assert.match(script, /start\|stop\|status\) MODE="\$1"/);
  for (const expected of [
    "start) start_server ;;",
    "stop) stop_server ;;",
    "status) status_server ;;",
    "uninstall) uninstall ;;",
  ])
    assert.ok(script.includes(expected), `missing dispatch: ${expected}`);
  // Both backends keep working through the same subcommands.
  assert.match(script, /systemctl --user start "\$UNIT_NAME"/);
  assert.match(script, /direct_start/);
  assert.match(script, /direct_stop/);
});

test("the update path manages a direct-run server through the pid file", () => {
  // A running direct-run server is stopped for the swap and restarted after
  // it, exactly like an active systemd service.
  assert.match(script, /elif direct_running; then/);
  const installFn = script.slice(script.indexOf("do_install() {"), script.indexOf("uninstall() {"));
  assert.match(installFn, /direct_stop/);
  assert.match(installFn, /direct_start/);
  assert.match(installFn, /updated and restarted/);
});

test("no function shadows a command the script invokes (recursion bug)", () => {
  // bash resolves functions before PATH: the installer once had a function
  // named `install` that also called the coreutils `install` binary for the
  // atomic swap — every real run recursed into itself infinitely (caught by
  // the fixture test executing the installer). Guard the whole function
  // list against the commands the script invokes.
  const functions = [...script.matchAll(/^([a-z_]+)\(\) \{/gm)].map((m) => m[1]);
  for (const shadowed of [
    "install",
    "uname",
    "mkdir",
    "chmod",
    "mv",
    "rm",
    "cat",
    "kill",
    "sleep",
    "nohup",
    "tr",
    "grep",
    "awk",
    "dirname",
    "systemctl",
    "journalctl",
  ])
    assert.ok(
      !functions.includes(shadowed),
      `function ${shadowed}() shadows the ${shadowed} command`,
    );
  assert.ok(functions.includes("do_install"), "the install flow function is named do_install");
  // The atomic swap still goes through the coreutils binary.
  assert.match(script, /^  install -m 0755 "\$SCRIPT_DIR\/mundus-server" "\$tmp_bin"$/m);
});

test("the printed direct-run commands work from any directory", () => {
  // The fallback heredoc prints raw commands (not installer subcommands), so
  // they keep working after the extracted tarball directory is gone.
  assert.match(
    script,
    /start:  MUNDUS_CONNECTORS_BUNDLE_DIR="\$BUNDLE_DEST" nohup "\$BIN_DEST" --data-dir "\$DATA_DIR" >>"\$CONSOLE_LOG" 2>&1 <\/dev\/null & echo \\\$! >"\$PID_FILE"/,
  );
  assert.match(script, /stop:   "\$BIN_DEST" stop --data-dir "\$DATA_DIR" && rm -f "\$PID_FILE"/);
  assert.match(script, /status: "\$BIN_DEST" status/);
  assert.match(script, /logs:   tail -f "\$CONSOLE_LOG"/);
});
