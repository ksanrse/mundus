import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { existsSync } from "node:fs";
import { copyFile, mkdir, mkdtemp, readFile, rm, utimes, writeFile } from "node:fs/promises";
import os from "node:os";
import path from "node:path";
import { before, test } from "node:test";
import { buildServerZip, SERVER_BINARY } from "./scripts/build-server-zip-windows.mjs";

// Fixture-driven tests of desktop/install-windows-server.ps1. Every run uses
// temporary directories, a stub schtasks.exe and a stub CLI (the documented
// MUNDUS_SERVER_* seams, which also put the installer in isolated mode), so
// no real task is registered, no real server binary runs and no real user
// profile is touched — here or on the CI runners, which execute elevated.

const REPO_ROOT = path.resolve(import.meta.dirname, "..");
const INSTALLER = path.join(REPO_ROOT, "desktop", "install-windows-server.ps1");
const WIN32 = process.platform === "win32";
const SKIP_WIN = { skip: "installer fixture tests run on Windows only" };
const FAKE_COMMIT = "b".repeat(40);
const TASK = "MundusServer";

const tempDir = (prefix) => mkdtemp(path.join(os.tmpdir(), prefix));

let fixture; // { dir, zipV1, zipV2, schTasksStub, cliStub }

before(async () => {
  const dir = await tempDir("mundus-srv-win-");
  const binV1 = path.join(dir, "bin-v1");
  await writeFile(binV1, "fake server binary v1\n");
  const binV2 = path.join(dir, "bin-v2");
  await writeFile(binV2, "fake server binary v2\n");
  // A minimal checkout root for the zip build: version/BOM inputs, the real
  // installer and connector build script, and a one-connector catalog with a
  // valid source manifest. (The real connectors/ tree awaits the conn-catalog
  // slice's source connector.json manifests, so the real root cannot build a
  // bundle yet — the fixture proves the packaging contract either way.)
  const packRoot = path.join(dir, "pack-root");
  await mkdir(path.join(packRoot, "desktop"), { recursive: true });
  await mkdir(path.join(packRoot, "runtime", "crates", "engine-base", "src"), { recursive: true });
  await mkdir(path.join(packRoot, "scripts"), { recursive: true });
  await mkdir(path.join(packRoot, "connectors", "demo"), { recursive: true });
  await writeFile(
    path.join(packRoot, "desktop", "release-versions.json"),
    JSON.stringify({ win: "1.2.3" }),
  );
  await writeFile(
    path.join(packRoot, "toolchain.json"),
    JSON.stringify({ node: "24.15.0", rust: "1.100.1" }),
  );
  await writeFile(
    path.join(packRoot, "runtime", "crates", "engine-base", "src", "protocol_version.rs"),
    'pub const API_VERSION: &str = "1.0.0";\n',
  );
  await copyFile(INSTALLER, path.join(packRoot, "desktop", "install-windows-server.ps1"));
  for (const name of ["build-connectors.mjs", "connector-manifest.mjs"]) {
    await copyFile(path.join(REPO_ROOT, "scripts", name), path.join(packRoot, "scripts", name));
  }
  await writeFile(
    path.join(packRoot, "connectors", "registry.json"),
    JSON.stringify({
      connectors: [
        {
          id: "demo",
          name: "Demo",
          description: "demo connector",
          connection: [{ type: "file", label: "file", run: "node entry.mjs" }],
        },
      ],
    }),
  );
  await writeFile(
    path.join(packRoot, "connectors", "demo", "connector.json"),
    JSON.stringify({
      id: "demo",
      name: "Demo package",
      version: "1.2.3",
      entry: "entry.mjs",
      permissions: ["objects.upsert"],
    }),
  );
  await writeFile(
    path.join(packRoot, "connectors", "demo", "entry.mjs"),
    "export function main() { return 1; }\n",
  );
  const previous = process.env.MUNDUS_BUILD_VERSION;
  process.env.MUNDUS_BUILD_VERSION = "1.2.3";
  const pack = (binary, outDir) =>
    buildServerZip({ root: packRoot, commit: FAKE_COMMIT, binary, outDir, sourceDateEpoch: 0 });
  let zipV1;
  let zipV2;
  try {
    zipV1 = (await pack(binV1, dir)).file;
    zipV2 = (await pack(binV2, path.join(dir, "v2"))).file;
  } finally {
    if (previous === undefined) delete process.env.MUNDUS_BUILD_VERSION;
    else process.env.MUNDUS_BUILD_VERSION = previous;
  }
  // Stub schtasks.exe: logs every invocation, /Query exit code configurable.
  const schTasksStub = path.join(dir, "stub-schtasks.cmd");
  await writeFile(
    schTasksStub,
    [
      "@echo off",
      '>>"%MUNDUS_SERVER_STUB_LOG%" echo %*',
      'if /i "%~1"=="/Query" (',
      "  if defined MUNDUS_SERVER_STUB_QUERY_EXIT (exit /b %MUNDUS_SERVER_STUB_QUERY_EXIT%) else (exit /b 1)",
      ")",
      "exit /b 0",
      "",
    ].join("\r\n"),
  );
  // Stub server CLI: logs, optionally deletes the lock file, configurable exit.
  const cliStub = path.join(dir, "stub-cli.cmd");
  await writeFile(
    cliStub,
    [
      "@echo off",
      '>>"%MUNDUS_SERVER_STUB_LOG%" echo CLI %*',
      'if defined MUNDUS_SERVER_STUB_LOCK if exist "%MUNDUS_SERVER_STUB_LOCK%" del /q "%MUNDUS_SERVER_STUB_LOCK%"',
      "if defined MUNDUS_SERVER_STUB_CLI_EXIT (exit /b %MUNDUS_SERVER_STUB_CLI_EXIT%) else (exit /b 0)",
      "",
    ].join("\r\n"),
  );
  fixture = { dir, zipV1, zipV2, schTasksStub, cliStub };
});

// Fresh isolated dirs per test: the installer never sees the real
// %LOCALAPPDATA%/%APPDATA% and never reaches the real schtasks.exe.
async function freshDirs() {
  const root = await tempDir("mundus-srv-win-home-");
  const dirs = {
    programs: path.join(root, "programs"),
    config: path.join(root, "config"),
    data: path.join(root, "data"),
    log: path.join(root, "stub.log"),
  };
  await writeFile(dirs.log, "");
  return dirs;
}

function runInstaller(dirs, args, extraEnv = {}) {
  return spawnSync(
    "powershell.exe",
    ["-NoProfile", "-ExecutionPolicy", "Bypass", "-File", INSTALLER, ...args],
    {
      encoding: "utf8",
      env: {
        ...process.env,
        MUNDUS_SERVER_PROGRAMS_DIR: dirs.programs,
        MUNDUS_SERVER_CONFIG_DIR: dirs.config,
        MUNDUS_SERVER_DATA_DIR: dirs.data,
        MUNDUS_SERVER_SCHTASKS_BIN: fixture.schTasksStub,
        MUNDUS_SERVER_CLI_BIN: fixture.cliStub,
        MUNDUS_SERVER_STUB_LOG: dirs.log,
        ...extraEnv,
      },
    },
  );
}
const stubLog = (dirs) => readFile(dirs.log, "utf8");
const binPath = (dirs) => path.join(dirs.programs, SERVER_BINARY);
const lockPath = (dirs) => path.join(dirs.data, "mundus-server.lock.json");

test(
  "install lays out the per-user tree and registers nothing yet",
  WIN32 ? {} : SKIP_WIN,
  async () => {
    const dirs = await freshDirs();
    const run = runInstaller(dirs, ["install", fixture.zipV1]);
    assert.equal(run.status, 0, run.stderr);
    assert.equal(await readFile(binPath(dirs), "utf8"), "fake server binary v1\n");
    // The official connector packages bundle is placed next to the binary.
    const bundleDir = path.join(dirs.programs, "connectors-bundle");
    assert.equal(existsSync(path.join(bundleDir, "catalog.json")), true, "bundle catalog placed");
    assert.equal(
      existsSync(path.join(bundleDir, "dist", "demo", "connector.json")),
      true,
      "bundle dist tree placed",
    );
    assert.equal(existsSync(dirs.config), true);
    assert.equal(existsSync(path.join(dirs.data, "logs")), true);
    // No task registration and no CLI calls during a plain install.
    const log = await stubLog(dirs);
    assert.doesNotMatch(log, /\/Create/);
    assert.doesNotMatch(log, /CLI /);
    assert.match(run.stdout, /next: .* enable/);
  },
);

test(
  "install refuses a data dir holding the Desktop engine.lock.json",
  WIN32 ? {} : SKIP_WIN,
  async () => {
    const dirs = await freshDirs();
    await mkdir(dirs.data, { recursive: true });
    await writeFile(path.join(dirs.data, "engine.lock.json"), "{}");
    const run = runInstaller(dirs, ["install", fixture.zipV1]);
    assert.notEqual(run.status, 0);
    assert.match(run.stderr, /engine\.lock\.json/);
    assert.equal(existsSync(binPath(dirs)), false);
  },
);

test(
  "enable registers the per-user ONLOGON task with a hidden pinned action",
  WIN32 ? {} : SKIP_WIN,
  async () => {
    const dirs = await freshDirs();
    assert.equal(runInstaller(dirs, ["install", fixture.zipV1]).status, 0);
    const run = runInstaller(dirs, ["enable"]);
    assert.equal(run.status, 0, run.stderr);
    const log = await stubLog(dirs);
    assert.match(log, new RegExp(`/Create .*/TN ${TASK} .*/SC ONLOGON .*/RL LIMITED`));
    const action = /-EncodedCommand ([A-Za-z0-9+/=]+)/.exec(log);
    assert.ok(action, "task action carries an -EncodedCommand");
    const decoded = Buffer.from(action[1], "base64").toString("utf16le");
    assert.ok(decoded.includes(binPath(dirs)), "action pins the binary path");
    assert.ok(decoded.includes(`--data-dir '${dirs.data}'`), "action pins the data dir");
    assert.ok(decoded.includes("MUNDUS_CONNECTORS_BUNDLE_DIR"), "action pins the bundle env var");
    assert.ok(
      decoded.includes(path.join(dirs.programs, "connectors-bundle")),
      "action pins the bundle path",
    );
  },
);

test("start runs the registered task", WIN32 ? {} : SKIP_WIN, async () => {
  const dirs = await freshDirs();
  assert.equal(runInstaller(dirs, ["install", fixture.zipV1]).status, 0);
  assert.equal(runInstaller(dirs, ["enable"]).status, 0);
  // The stub is stateless: declare the registered state for this run.
  const run = runInstaller(dirs, ["start"], { MUNDUS_SERVER_STUB_QUERY_EXIT: "0" });
  assert.equal(run.status, 0, run.stderr);
  assert.match(await stubLog(dirs), new RegExp(`/Run /TN ${TASK}`));
});

test(
  "update swaps the binary atomically and preserves the data dir",
  WIN32 ? {} : SKIP_WIN,
  async () => {
    const dirs = await freshDirs();
    assert.equal(runInstaller(dirs, ["install", fixture.zipV1]).status, 0);
    await writeFile(path.join(dirs.data, "ark.db"), "db-bytes");
    await writeFile(path.join(dirs.data, "mundus-device-id.txt"), "device-1");
    const run = runInstaller(dirs, ["update", fixture.zipV2]);
    assert.equal(run.status, 0, run.stderr);
    assert.equal(await readFile(binPath(dirs), "utf8"), "fake server binary v2\n");
    assert.equal(
      existsSync(path.join(dirs.programs, "connectors-bundle", "catalog.json")),
      true,
      "bundle survives the update swap",
    );
    assert.equal(await readFile(path.join(dirs.data, "ark.db"), "utf8"), "db-bytes");
    assert.equal(await readFile(path.join(dirs.data, "mundus-device-id.txt"), "utf8"), "device-1");
  },
);

test(
  "update while running stops gracefully, re-registers and restarts",
  WIN32 ? {} : SKIP_WIN,
  async () => {
    const dirs = await freshDirs();
    assert.equal(runInstaller(dirs, ["install", fixture.zipV1]).status, 0);
    await writeFile(lockPath(dirs), "{}");
    await writeFile(path.join(dirs.data, "ark.db"), "db-bytes");
    const run = runInstaller(dirs, ["update", fixture.zipV2], {
      MUNDUS_SERVER_STUB_QUERY_EXIT: "0", // task registered
      MUNDUS_SERVER_STUB_LOCK: lockPath(dirs), // stub CLI releases the lock on stop
    });
    assert.equal(run.status, 0, run.stderr);
    const log = await stubLog(dirs);
    assert.match(log, /CLI stop --data-dir/); // graceful stop, never /End
    assert.doesNotMatch(log, /\/End/);
    assert.match(log, /\/Create/); // re-registered on the new paths
    assert.match(log, new RegExp(`/Run /TN ${TASK}`)); // restarted
    assert.equal(await readFile(binPath(dirs), "utf8"), "fake server binary v2\n");
    assert.equal(await readFile(path.join(dirs.data, "ark.db"), "utf8"), "db-bytes");
    assert.equal(existsSync(lockPath(dirs)), false);
  },
);

test(
  "stop is graceful through the server CLI, never schtasks /End",
  WIN32 ? {} : SKIP_WIN,
  async () => {
    const dirs = await freshDirs();
    assert.equal(runInstaller(dirs, ["install", fixture.zipV1]).status, 0);
    await writeFile(lockPath(dirs), "{}");
    const run = runInstaller(dirs, ["stop"], { MUNDUS_SERVER_STUB_LOCK: lockPath(dirs) });
    assert.equal(run.status, 0, run.stderr);
    const log = await stubLog(dirs);
    assert.match(log, /CLI stop --data-dir/);
    assert.doesNotMatch(log, /\/End/);
    assert.match(run.stdout, /stopped \(graceful/);
  },
);

test("status reports task registration and lock state", WIN32 ? {} : SKIP_WIN, async () => {
  const dirs = await freshDirs();
  const notRegistered = runInstaller(dirs, ["status"]);
  assert.equal(notRegistered.status, 0, notRegistered.stderr);
  assert.match(notRegistered.stdout, new RegExp(`task '${TASK}' is not registered`));
  assert.match(notRegistered.stdout, /no lock file/);
  await mkdir(dirs.data, { recursive: true });
  await writeFile(lockPath(dirs), "{}");
  const registered = runInstaller(dirs, ["status"], { MUNDUS_SERVER_STUB_QUERY_EXIT: "0" });
  assert.equal(registered.status, 0, registered.stderr);
  assert.match(registered.stdout, /lock file: .*server running/);
});

test("logs tails the newest file in the data log dir", WIN32 ? {} : SKIP_WIN, async () => {
  const dirs = await freshDirs();
  assert.equal(runInstaller(dirs, ["install", fixture.zipV1]).status, 0);
  const logDir = path.join(dirs.data, "logs");
  const older = path.join(logDir, "mundus-server.2026-12-24.log");
  const newer = path.join(logDir, "mundus-server.2026-12-25.log");
  await writeFile(older, "old line\n");
  await writeFile(newer, "hello from the server\n");
  const past = new Date("2026-12-24T00:00:00Z");
  const now = new Date("2026-12-25T00:00:00Z");
  await utimes(older, past, past);
  await utimes(newer, now, now);
  const run = runInstaller(dirs, ["logs"]);
  assert.equal(run.status, 0, run.stderr);
  assert.match(run.stdout, /hello from the server/);
  assert.doesNotMatch(run.stdout, /old line/);
});

test(
  "uninstall preserves data; -Purge wipes exactly the server paths",
  WIN32 ? {} : SKIP_WIN,
  async () => {
    const dirs = await freshDirs();
    assert.equal(runInstaller(dirs, ["install", fixture.zipV1]).status, 0);
    await writeFile(path.join(dirs.data, "ark.db"), "db-bytes");
    // The stub is stateless: declare the registered state for these runs.
    const registered = { MUNDUS_SERVER_STUB_QUERY_EXIT: "0" };
    const keep = runInstaller(dirs, ["uninstall"], registered);
    assert.equal(keep.status, 0, keep.stderr);
    assert.equal(existsSync(binPath(dirs)), false);
    assert.equal(
      existsSync(path.join(dirs.programs, "connectors-bundle")),
      false,
      "bundle payload removed on uninstall",
    );
    assert.match(await stubLog(dirs), new RegExp(`/Delete /TN ${TASK}`));
    assert.equal(existsSync(path.join(dirs.data, "ark.db")), true);
    assert.equal(runInstaller(dirs, ["install", fixture.zipV1]).status, 0);
    const purge = runInstaller(dirs, ["uninstall", "-Purge"], registered);
    assert.equal(purge.status, 0, purge.stderr);
    assert.equal(existsSync(dirs.data), false);
    assert.equal(existsSync(dirs.config), false);
  },
);

test("uninstall -Purge refuses a reparse-point data dir", WIN32 ? {} : SKIP_WIN, async (t) => {
  const dirs = await freshDirs();
  assert.equal(runInstaller(dirs, ["install", fixture.zipV1]).status, 0);
  const target = await tempDir("mundus-srv-win-target-");
  await writeFile(path.join(target, "sentinel"), "do not delete");
  await rm(dirs.data, { recursive: true, force: true });
  const junction = spawnSync("cmd.exe", ["/c", "mklink", "/J", dirs.data, target], {
    encoding: "utf8",
  });
  if (junction.status !== 0) {
    t.skip("cannot create a junction on this host");
    return;
  }
  const run = runInstaller(dirs, ["uninstall", "-Purge"]);
  assert.notEqual(run.status, 0);
  assert.match(run.stderr, /reparse point/);
  assert.equal(existsSync(path.join(target, "sentinel")), true);
});
