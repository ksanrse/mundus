import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { existsSync, statSync } from "node:fs";
import { chmod, mkdir, mkdtemp, readFile, rm, symlink, writeFile } from "node:fs/promises";
import os from "node:os";
import path from "node:path";
import { before, test } from "node:test";
import { buildServerTarball, SERVER_BINARY_NAME } from "./scripts/build-server-tarball-macos.mjs";

const REPO_ROOT = path.resolve(import.meta.dirname, "..");
const INSTALLER = path.join(REPO_ROOT, "desktop", "install-macos-server.sh");
const PLIST_TEMPLATE = path.join(REPO_ROOT, "desktop", "server", "mundus-server.plist");
const DARWIN = process.platform === "darwin";
const SKIP_DARWIN = { skip: "installer fixture tests run on macOS only" };
const FAKE_COMMIT = "b".repeat(40);

const mode = (p) => statSync(p).mode & 0o777;
const tempDir = (prefix) => mkdtemp(path.join(os.tmpdir(), prefix));

let fixture; // { dir, tarball, tarballV2, stub, stubLog }

before(async () => {
  const dir = await tempDir("mundus-srv-inst-");
  const bin = path.join(dir, "bin-v1");
  await writeFile(bin, "fake server binary v1\n");
  const binV2 = path.join(dir, "bin-v2");
  await writeFile(binV2, "fake server binary v2\n");
  const common = { root: REPO_ROOT, version: "1.2.3", commit: FAKE_COMMIT };
  const first = await buildServerTarball({ ...common, binary: bin, outDir: dir });
  const second = await buildServerTarball({
    ...common,
    binary: binV2,
    outDir: path.join(dir, "v2"),
  });
  const stub = path.join(dir, "fake-launchctl.sh");
  await writeFile(
    stub,
    '#!/usr/bin/env bash\necho "$*" >> "$MUNDUS_SERVER_STUB_LOG"\nif [ "$1" = "print" ]; then exit "${MUNDUS_SERVER_STUB_PRINT_EXIT:-1}"; fi\nexit 0\n',
  );
  await chmod(stub, 0o755);
  fixture = {
    dir,
    tarball: first.tarballPath,
    tarballV2: second.tarballPath,
    stub,
    stubLog: path.join(dir, "launchctl.log"),
  };
});

async function freshHome() {
  const home = await tempDir("mundus-srv-home-");
  await writeFile(fixture.stubLog, "");
  return home;
}

function runInstaller(home, args, extraEnv = {}) {
  return spawnSync("bash", [INSTALLER, ...args], {
    encoding: "utf8",
    env: {
      ...process.env,
      HOME: home,
      MUNDUS_SERVER_LAUNCHCTL_BIN: fixture.stub,
      MUNDUS_SERVER_STUB_LOG: fixture.stubLog,
      ...extraEnv,
    },
  });
}

const stubLog = () => readFile(fixture.stubLog, "utf8");

test("plist template pins the server contract", async () => {
  const plist = await readFile(PLIST_TEMPLATE, "utf8");
  assert.match(plist, /<key>Label<\/key>\s*<string>computer\.mundus\.server<\/string>/);
  assert.match(
    plist,
    /<key>ProgramArguments<\/key>\s*<array>\s*<string>@MUNDUS_SERVER_BIN@<\/string>/,
  );
  assert.match(plist, /<key>MUNDUS_DATA_DIR<\/key>\s*<string>@MUNDUS_SERVER_DATA_DIR@<\/string>/);
  assert.match(plist, /<key>Umask<\/key>\s*<integer>63<\/integer>/);
  assert.match(plist, /<key>KeepAlive<\/key>\s*<dict>\s*<key>SuccessfulExit<\/key>\s*<false\/>/);
  assert.match(plist, /@MUNDUS_SERVER_LOG_DIR@\/mundus-server\.err\.log/);
});

test(
  "plutil -lint accepts the plist template",
  { skip: DARWIN ? false : "plutil is macOS-only" },
  () => {
    const lint = spawnSync("plutil", ["-lint", PLIST_TEMPLATE], { encoding: "utf8" });
    assert.equal(lint.status, 0, lint.stderr);
  },
);

test(
  "bash -n accepts the installer",
  { skip: process.platform === "win32" ? "no bash on Windows" : false },
  () => {
    const check = spawnSync("bash", ["-n", INSTALLER], { encoding: "utf8" });
    assert.equal(check.status, 0, check.stderr);
  },
);

test("refuses to run as root", DARWIN ? {} : SKIP_DARWIN, async () => {
  const home = await freshHome();
  const fakeBin = await tempDir("mundus-srv-fakeid-");
  const fakeId = path.join(fakeBin, "id");
  await writeFile(fakeId, '#!/usr/bin/env bash\n[ "$1" = "-u" ] && echo 0 || echo fake\n');
  await chmod(fakeId, 0o755);
  const run = runInstaller(home, ["status"], { PATH: `${fakeBin}:${process.env.PATH}` });
  assert.notEqual(run.status, 0);
  assert.match(run.stderr, /root/);
});

test(
  "refuses a data dir containing the Desktop engine.lock.json",
  DARWIN ? {} : SKIP_DARWIN,
  async () => {
    const home = await freshHome();
    const dataDir = path.join(home, ".local", "share", "mundus-server");
    await mkdir(dataDir, { recursive: true });
    await writeFile(path.join(dataDir, "engine.lock.json"), "{}");
    const run = runInstaller(home, ["install", fixture.tarball]);
    assert.notEqual(run.status, 0);
    assert.match(run.stderr, /engine\.lock\.json/);
    assert.equal(existsSync(path.join(home, ".local", "bin", SERVER_BINARY_NAME)), false);
  },
);

test(
  "install lays out the per-user tree, renders the plist, preserves data",
  DARWIN ? {} : SKIP_DARWIN,
  async () => {
    const home = await freshHome();
    const dataDir = path.join(home, ".local", "share", "mundus-server");
    await mkdir(dataDir, { recursive: true });
    await writeFile(path.join(dataDir, "ark.db"), "db-bytes");
    await writeFile(path.join(dataDir, "mundus-device-id.txt"), "device-1");
    const run = runInstaller(home, ["install", fixture.tarball]);
    assert.equal(run.status, 0, run.stderr);
    const binPath = path.join(home, ".local", "bin", SERVER_BINARY_NAME);
    assert.equal(await readFile(binPath, "utf8"), "fake server binary v1\n");
    assert.equal(mode(binPath), 0o755);
    assert.equal(mode(path.join(home, ".config", "mundus")), 0o700);
    assert.equal(mode(dataDir), 0o700);
    assert.equal(mode(path.join(dataDir, "logs")), 0o700);
    // Data survives the install untouched.
    assert.equal(await readFile(path.join(dataDir, "ark.db"), "utf8"), "db-bytes");
    assert.equal(await readFile(path.join(dataDir, "mundus-device-id.txt"), "utf8"), "device-1");
    // The plist is rendered with this user's absolute paths, no tokens left.
    const plistPath = path.join(home, "Library", "LaunchAgents", "mundus-server.plist");
    const plist = await readFile(plistPath, "utf8");
    assert.ok(plist.includes(binPath), "plist pins the binary path");
    assert.ok(plist.includes(dataDir), "plist pins MUNDUS_DATA_DIR");
    assert.doesNotMatch(plist, /@MUNDUS_SERVER_/);
    const lint = spawnSync("plutil", ["-lint", plistPath], { encoding: "utf8" });
    assert.equal(lint.status, 0, lint.stderr);
  },
);

test(
  "update swaps the binary atomically and preserves ark.db/mundus-device-id.txt",
  DARWIN ? {} : SKIP_DARWIN,
  async () => {
    const home = await freshHome();
    assert.equal(runInstaller(home, ["install", fixture.tarball]).status, 0);
    const dataDir = path.join(home, ".local", "share", "mundus-server");
    await writeFile(path.join(dataDir, "ark.db"), "db-bytes");
    await writeFile(path.join(dataDir, "mundus-device-id.txt"), "device-1");
    const run = runInstaller(home, ["update", fixture.tarballV2]);
    assert.equal(run.status, 0, run.stderr);
    assert.equal(
      await readFile(path.join(home, ".local", "bin", SERVER_BINARY_NAME), "utf8"),
      "fake server binary v2\n",
    );
    assert.equal(await readFile(path.join(dataDir, "ark.db"), "utf8"), "db-bytes");
    assert.equal(await readFile(path.join(dataDir, "mundus-device-id.txt"), "utf8"), "device-1");
  },
);

test(
  "update while the service is loaded restarts it via bootout + bootstrap",
  DARWIN ? {} : SKIP_DARWIN,
  async () => {
    const home = await freshHome();
    assert.equal(runInstaller(home, ["install", fixture.tarball]).status, 0);
    const run = runInstaller(home, ["update", fixture.tarballV2], {
      MUNDUS_SERVER_STUB_PRINT_EXIT: "0",
    });
    assert.equal(run.status, 0, run.stderr);
    const log = await stubLog();
    assert.match(log, /bootout gui\/\d+\/computer\.mundus\.server/);
    assert.match(log, /bootstrap gui\/\d+ .*mundus-server\.plist/);
  },
);

test(
  "enable/start/stop/status drive launchctl through the stub",
  DARWIN ? {} : SKIP_DARWIN,
  async () => {
    const home = await freshHome();
    assert.equal(runInstaller(home, ["install", fixture.tarball]).status, 0);
    const enable = runInstaller(home, ["enable"]);
    assert.equal(enable.status, 0, enable.stderr);
    assert.match(await stubLog(), /bootstrap gui\/\d+ .*LaunchAgents\/mundus-server\.plist/);
    const start = runInstaller(home, ["start"], { MUNDUS_SERVER_STUB_PRINT_EXIT: "0" });
    assert.equal(start.status, 0, start.stderr);
    assert.match(await stubLog(), /kickstart -k gui\/\d+\/computer\.mundus\.server/);
    const status = runInstaller(home, ["status"], { MUNDUS_SERVER_STUB_PRINT_EXIT: "0" });
    assert.equal(status.status, 0, status.stderr);
    const stop = runInstaller(home, ["stop"], { MUNDUS_SERVER_STUB_PRINT_EXIT: "0" });
    assert.equal(stop.status, 0, stop.stderr);
    assert.match(await stubLog(), /bootout gui\/\d+\/computer\.mundus\.server/);
    const notLoaded = runInstaller(home, ["status"]);
    assert.equal(notLoaded.status, 0);
    assert.match(notLoaded.stdout, /not loaded/);
  },
);

test("logs tails the newest file in the data log dir", DARWIN ? {} : SKIP_DARWIN, async () => {
  const home = await freshHome();
  assert.equal(runInstaller(home, ["install", fixture.tarball]).status, 0);
  const logDir = path.join(home, ".local", "share", "mundus-server", "logs");
  await writeFile(path.join(logDir, "mundus-server.2026-12-25.log"), "hello from the server\n");
  const run = runInstaller(home, ["logs"]);
  assert.equal(run.status, 0, run.stderr);
  assert.match(run.stdout, /hello from the server/);
});

test(
  "uninstall preserves data; --purge wipes exactly the server paths",
  DARWIN ? {} : SKIP_DARWIN,
  async () => {
    const home = await freshHome();
    assert.equal(runInstaller(home, ["install", fixture.tarball]).status, 0);
    const dataDir = path.join(home, ".local", "share", "mundus-server");
    await writeFile(path.join(dataDir, "ark.db"), "db-bytes");
    const keep = runInstaller(home, ["uninstall"]);
    assert.equal(keep.status, 0, keep.stderr);
    assert.equal(existsSync(path.join(home, ".local", "bin", SERVER_BINARY_NAME)), false);
    assert.equal(
      existsSync(path.join(home, "Library", "LaunchAgents", "mundus-server.plist")),
      false,
    );
    assert.equal(existsSync(path.join(dataDir, "ark.db")), true);
    // Reinstall, then purge: only the exact config/data paths go away.
    assert.equal(runInstaller(home, ["install", fixture.tarball]).status, 0);
    const purge = runInstaller(home, ["uninstall", "--purge"]);
    assert.equal(purge.status, 0, purge.stderr);
    assert.equal(existsSync(dataDir), false);
    assert.equal(existsSync(path.join(home, ".config", "mundus")), false);
  },
);

test("uninstall --purge refuses a symlinked data dir", DARWIN ? {} : SKIP_DARWIN, async () => {
  const home = await freshHome();
  assert.equal(runInstaller(home, ["install", fixture.tarball]).status, 0);
  const dataDir = path.join(home, ".local", "share", "mundus-server");
  const target = await tempDir("mundus-srv-target-");
  await writeFile(path.join(target, "sentinel"), "do not delete");
  await rm(dataDir, { recursive: true, force: true });
  await symlink(target, dataDir);
  const run = runInstaller(home, ["uninstall", "--purge"]);
  assert.notEqual(run.status, 0);
  assert.match(run.stderr, /symlink/);
  assert.equal(existsSync(path.join(target, "sentinel")), true);
});
