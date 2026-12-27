import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import {
  chmodSync,
  copyFileSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  symlinkSync,
  writeFileSync,
} from "node:fs";
import os from "node:os";
import path from "node:path";
import { test } from "node:test";

// Fixture tests for the headless Linux server installer: they DO execute
// desktop/install-linux.sh, but only on Linux hosts (the ci.yml
// server-packaging job, ubuntu-24.04, and any Linux dev machine). Off Linux
// they are skipped, never silently passed: the installer refuses non-Linux
// hosts by contract, so there is nothing to execute. Every run uses a
// temporary HOME, a stub CLI binary and a PATH without systemctl, so the
// real backend detection selects the direct-run fallback. Nothing here
// touches a real profile, a real service manager or sudo; the static
// contract tests live in desktop/install-linux.test.mjs.

const desktopDir = import.meta.dirname;

const fixtureTest = process.platform === "linux" ? test : test.skip;

const STUB_CLI = `#!/usr/bin/env bash
# Fixture stub for the mundus-server CLI (install-linux fixture tests only).
# run mode (default): sleep forever; stop: kill the pid from the installer's
# own pid file; status: print a line. The pid file is written synchronously
# by the installer's direct_start, so the stop branch never races it.
PID_FILE="$HOME/.local/share/mundus-server/mundus-server.pid"
case " $* " in
  *" stop "*)
    [ -f "$PID_FILE" ] && kill "$(cat "$PID_FILE")" 2>/dev/null
    exit 0
    ;;
  *" status "*)
    echo "stub: running"
    exit 0
    ;;
esac
exec sleep 300
`;

// Every tool the installer (and the stub) resolves through PATH. systemctl is
// deliberately absent: its absence is what selects the direct-run backend.
const FIXTURE_TOOLS = [
  "bash",
  "dirname",
  "uname",
  "mkdir",
  "chmod",
  "install",
  "mv",
  "rm",
  "cp",
  "cat",
  "sleep",
  "nohup",
  "tr",
  "grep",
  "awk",
];

function makeFixture() {
  const root = mkdtempSync(path.join(os.tmpdir(), "mundus-install-linux-"));
  const home = path.join(root, "home");
  const extract = path.join(root, "extract");
  const stubBin = path.join(root, "stub-bin");
  mkdirSync(home);
  mkdirSync(extract);
  mkdirSync(stubBin);
  copyFileSync(path.join(desktopDir, "install-linux.sh"), path.join(extract, "install-linux.sh"));
  const stubCli = path.join(extract, "mundus-server");
  writeFileSync(stubCli, STUB_CLI);
  chmodSync(stubCli, 0o755);
  // The official connector packages bundle the tarball carries next to the
  // binary; the installer must place it under the data dir.
  const bundleSrc = path.join(extract, "connectors-bundle");
  mkdirSync(path.join(bundleSrc, "dist", "demo"), { recursive: true });
  writeFileSync(
    path.join(bundleSrc, "catalog.json"),
    JSON.stringify({
      version: 1,
      connectors: [{ id: "demo", version: "1.2.3", payload: "dist/demo" }],
    }),
  );
  writeFileSync(
    path.join(bundleSrc, "dist", "demo", "connector.json"),
    JSON.stringify({
      id: "demo",
      name: "Demo",
      version: "1.2.3",
      entry: "entry.mjs",
      entrySha256: "0".repeat(64),
      permissions: [],
    }),
  );
  writeFileSync(path.join(bundleSrc, "dist", "demo", "entry.mjs"), "export function main() {}\n");
  writeFileSync(path.join(bundleSrc, "dist", "demo", "integrity.json"), "{}\n");
  for (const tool of FIXTURE_TOOLS) {
    const resolved = spawnSync("bash", ["-c", `command -v ${tool}`], { encoding: "utf8" });
    const target = (resolved.stdout ?? "").trim();
    assert.equal(resolved.status, 0, `fixture tool not found: ${tool}`);
    symlinkSync(target, path.join(stubBin, tool));
  }
  const env = { ...process.env, HOME: home, PATH: stubBin };
  return { root, home, extract, env };
}

function runInstaller(fx, args = []) {
  return spawnSync("/bin/bash", [path.join(fx.extract, "install-linux.sh"), ...args], {
    encoding: "utf8",
    env: fx.env,
  });
}

function alive(pid) {
  try {
    process.kill(pid, 0);
    return true;
  } catch {
    return false;
  }
}

fixtureTest(
  "fixture: direct-run install/start/status/update/stop/uninstall without systemctl",
  () => {
    const fx = makeFixture();
    const bin = path.join(fx.home, ".local", "bin", "mundus-server");
    const dataDir = path.join(fx.home, ".local", "share", "mundus-server");
    const pidFile = path.join(dataDir, "mundus-server.pid");
    const unitFile = path.join(fx.home, ".config", "systemd", "user", "mundus-server.service");
    let sleeperPid = 0;
    try {
      // install: binary lands, the bundle is placed under the data dir, no
      // unit is installed, the output names the direct-run backend.
      let result = runInstaller(fx);
      assert.equal(result.status, 0, result.stderr + result.stdout);
      assert.ok(existsSync(bin), "binary installed to ~/.local/bin");
      const bundleDir = path.join(dataDir, "connectors-bundle");
      assert.ok(existsSync(path.join(bundleDir, "catalog.json")), "bundle catalog placed");
      assert.ok(
        existsSync(path.join(bundleDir, "dist", "demo", "connector.json")),
        "bundle dist tree placed",
      );
      assert.ok(!existsSync(unitFile), "no systemd unit without systemctl");
      assert.match(result.stdout, /direct-run backend/);
      assert.match(result.stdout, /nohup .*--data-dir/);

      // start: background process + pid file.
      result = runInstaller(fx, ["start"]);
      assert.equal(result.status, 0, result.stderr + result.stdout);
      assert.ok(existsSync(pidFile), "pid file written");
      sleeperPid = Number(readFileSync(pidFile, "utf8").trim());
      assert.ok(sleeperPid > 0 && alive(sleeperPid), "server process alive");

      // status: reports the running direct-run server.
      result = runInstaller(fx, ["status"]);
      assert.equal(result.status, 0, result.stderr + result.stdout);
      assert.match(result.stdout, /running/);

      // update while running: stopped for the swap, restarted on the new
      // binary, and the bundle is replaced with the new tarball's copy.
      writeFileSync(
        path.join(fx.extract, "connectors-bundle", "catalog.json"),
        JSON.stringify({ mark: "v2" }),
      );
      result = runInstaller(fx);
      assert.equal(result.status, 0, result.stderr + result.stdout);
      assert.match(result.stdout, /updated and restarted/);
      assert.deepEqual(
        JSON.parse(readFileSync(path.join(bundleDir, "catalog.json"), "utf8")),
        { mark: "v2" },
        "update replaces the bundle with the new tarball's copy",
      );
      const newPid = Number(readFileSync(pidFile, "utf8").trim());
      assert.notEqual(newPid, sleeperPid);
      assert.ok(alive(newPid), "restarted server alive");
      assert.ok(!alive(sleeperPid), "old server stopped for the swap");
      sleeperPid = newPid;

      // stop: graceful via the stub CLI, pid file removed, process gone.
      result = runInstaller(fx, ["stop"]);
      assert.equal(result.status, 0, result.stderr + result.stdout);
      assert.ok(!existsSync(pidFile), "pid file removed");
      assert.ok(!alive(sleeperPid), "server stopped");
      sleeperPid = 0;

      // uninstall keeps the data dir; the bundle payload goes with the binary.
      result = runInstaller(fx, ["--uninstall"]);
      assert.equal(result.status, 0, result.stderr + result.stdout);
      assert.ok(!existsSync(bin), "binary removed");
      assert.ok(!existsSync(bundleDir), "bundle payload removed on uninstall");
      assert.ok(existsSync(dataDir), "data preserved without --purge");
      result = runInstaller(fx, ["--uninstall", "--purge"]);
      assert.equal(result.status, 0, result.stderr + result.stdout);
      assert.ok(!existsSync(dataDir), "data purged with --purge");
    } finally {
      if (sleeperPid > 0 && alive(sleeperPid)) {
        try {
          process.kill(sleeperPid);
        } catch {
          // already gone
        }
      }
      rmSync(fx.root, { recursive: true, force: true });
    }
  },
);
