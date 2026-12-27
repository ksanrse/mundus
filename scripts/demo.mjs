#!/usr/bin/env node
// A throwaway Mundus on a demo database: `just demo`.
//
// `just dev` runs the Manager against the real Engine. This one is for UI work:
// the same two debug binaries on a directory of their own under
// <tmp>/mundus-demo/<n>, so %APPDATA%\Mundus and %LOCALAPPDATA%\Mundus are never
// opened. Several instances run side by side.
import { spawn, spawnSync } from "node:child_process";
import { existsSync } from "node:fs";
import { copyFile, mkdir, readFile, readdir, rm, stat, utimes, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import path from "node:path";
import process from "node:process";
import { fileURLToPath } from "node:url";
import { parseArgs } from "node:util";

import { createEngineClient, readEngineLock } from "../connectors/lib/engine-rpc.mjs";
import { refreshBundle, startDevServer } from "./ui-bundle.mjs";

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const EXE = process.platform === "win32" ? ".exe" : "";
const INSTANCES = 8;
const ICON = path.join(ROOT, "desktop", "build", "app-icons", "mundus-demo.ico");
/// A demo Engine keeps its database in a directory of its own; the profile of
/// the installed app is the one place this script must never point at.
const DEMO_ROOT = path.join(tmpdir(), "mundus-demo");
const START_ATTEMPTS = 180;
const POLL_MS = 500;
const DEMO_DEVICE = "demo-device";
/// How far back the seeded usage reaches: a year and a few days, so the week,
/// month, year and all-time charts of the Activity page all have something to
/// draw on a fresh demo database.
const DAYS = 370;
/// `nsh dev`'s server-only port; the Manager attaches with
/// MUNDUS_NSH_DEV_SERVER and reloads a page the moment it is saved.
const HOT_PORT = 8790;

const HELP = `Usage: node scripts/demo.mjs [--instance N] [--reset] [--no-seed]

A Mundus of its own: the debug Engine and Manager of this checkout on the directory
${DEMO_ROOT}/<n> — never %APPDATA%\\Mundus, never %LOCALAPPDATA%\\Mundus.

  --instance N  instance N (1..${INSTANCES}); default: the first whose engine.lock.json names no
                live pid, which is what lets several demos run side by side.
  --reset       delete that directory first: a new, empty database.
  --no-seed     no demo content (6 apps, a year of usage); the Activity page is then empty.

The pages come from \`nsh dev\` on port ${HOT_PORT}, as the Atlas demo loop does: saving a TSX
redraws the window, no restart. Without the toolchain the Manager wears the bundle compiled into
it, rebuilt from this tree first.

The window is titled mundus-demo-<n> and wears the grey icon, so the taskbar tells it apart
from the installed app. The Engine runs in test mode, so it records nothing of what really
runs on this machine and can never repoint the installed app's autostart.
Two side effects: it runs \`cargo build\` for both binaries (output in
target/ and manager/target/), and the Engine outlives the Manager — its pid is in
<data-dir>/engine.lock.json. Stop it with PowerShell Stop-Process when you are done with it.
`;

/// The demo apps as [id, window label, process]. Ids are fixed, so a re-run
/// updates these rows instead of adding new ones; the label is what the Activity
/// page prints.
const APPS = [
  ["demo-code", "Visual Studio Code", "Code.exe"],
  ["demo-terminal", "Windows Terminal", "WindowsTerminal.exe"],
  ["demo-browser", "Google Chrome", "chrome.exe"],
  ["demo-chat", "Slack", "slack.exe"],
  ["demo-design", "Figma", "Figma.exe"],
  ["demo-music", "Spotify", "Spotify.exe"],
];
/// One working day, stretch by stretch: which app was in front, and for how many
/// minutes. Fixed starts keep every span's start second the same on a re-run, and
/// the store keys a titled span on (start second, app) — so the write replaces
/// rather than appends.
const DAY_APPS = [1, 0, 2, 0, 3, 0, 5, 4, 0, 2];
const DAY_MINUTES = [25, 85, 20, 70, 15, 60, 30, 45, 50, 25];
const WORK_START_HOUR = 9;

/// The tracked-app row of a demo app on the wire, first seen and last seen at
/// `seenAt`: the Engine has no other way to learn a window label.
const trackedApp = ([id, displayName, processName], seenAt, exePath) =>
  Object.assign(
    { id, platform: "windows", exePath, normalizedExePath: exePath.toLowerCase(), processName },
    { displayName, publisher: null, iconRef: null, firstSeenAt: seenAt, lastSeenAt: seenAt },
  );
const exePathOf = ([, , processName]) => `C:\\Demo\\${processName}`;

function fail(message) {
  console.error(`demo: ${message}`);
  process.exit(1);
}

/// Announces a phase and returns the call that reports how long it took, so
/// nobody has to guess whether the demo is still working or waiting.
function phase(label) {
  const started = Date.now();
  console.error(`demo: ${label}…`);
  return () => {
    const seconds = (Date.now() - started) / 1000;
    console.error(`demo: ${label} — ${seconds.toFixed(1)}s`);
    return seconds;
  };
}

/// A live pid answers signal 0: ESRCH is nobody, EPERM is somebody else's user.
function isAlive(pid) {
  if (!Number.isInteger(pid) || pid <= 0) return false;
  try {
    process.kill(pid, 0);
    return true;
  } catch (error) {
    return error.code === "EPERM";
  }
}

const lockPid = (directory) =>
  readFile(path.join(directory, "engine.lock.json"), "utf8")
    .then((raw) => Number(JSON.parse(raw).pid))
    .catch(() => 0);

/// The instance to run: the pinned one, or the first whose Engine is not up.
async function pickInstance(pinned) {
  if (pinned !== undefined) {
    const instance = Number(pinned);
    if (!Number.isInteger(instance) || instance < 1 || instance > INSTANCES) {
      fail(`--instance takes a number from 1 to ${INSTANCES}; got ${pinned}`);
    }
    return instance;
  }
  for (let instance = 1; instance <= INSTANCES; instance += 1) {
    if (!isAlive(await lockPid(path.join(DEMO_ROOT, String(instance))))) return instance;
  }
  fail(`all ${INSTANCES} demo instances are running; close one or pass --instance`);
}

function run(command, args) {
  const result = spawnSync(command, args, { stdio: "inherit", cwd: ROOT });
  if (result.error) fail(`${command}: ${result.error.message}`);
  if (result.status !== 0) process.exit(result.status ?? 1);
}
function targetDirectory(manifestArgs) {
  const result = spawnSync(
    "cargo",
    ["metadata", "--no-deps", "--format-version", "1", ...manifestArgs],
    { encoding: "utf8", cwd: ROOT },
  );
  if (result.status !== 0) fail(`cargo metadata failed: ${result.stderr ?? ""}`);
  return JSON.parse(result.stdout).target_directory;
}

/// The Engine's own log, for a start that failed where nobody can read it.
async function logTail(directory) {
  const dir = path.join(directory, "logs");
  const newest = (await readdir(dir).catch(() => [])).sort().at(-1);
  const text = newest ? await readFile(path.join(dir, newest), "utf8").catch(() => "") : "";
  return text.slice(-1200).trim() || "no log";
}

/// Starts the Engine and waits until this directory's lock answers a read.
async function startEngine({ dataDir, engineExe }) {
  const child = spawn(engineExe, ["--start"], {
    // Its own process group: closing the Manager must not take the Engine down,
    // and Ctrl+C in this console belongs to the Manager alone.
    detached: true,
    stdio: "ignore",
    windowsHide: true,
    cwd: ROOT,
    env: {
      ...process.env,
      MUNDUS_DATA_DIR: dataDir,
      MUNDUS_SKIP_SYNC: "1",
      MUNDUS_FILE_INDEX: "0",
      MUNDUS_APP_INDEX_INITIAL_DELAY_MS: "0",
      MUNDUS_BACKUP_INTERVAL_HOURS: "24",
      MUNDUS_BACKUP_RETAIN_COUNT: "1",
      // Test mode is what makes the two lines below take effect: the demo holds
      // the seeded week, no real activity, and cannot touch autostart.
      MUNDUS_TEST_MODE: "1",
      MUNDUS_USAGE_TRACKER: "0",
    },
  });
  child.unref();
  const lockPath = path.join(dataDir, "engine.lock.json");
  for (let attempt = 0; attempt < START_ATTEMPTS; attempt += 1) {
    if (child.exitCode !== null) {
      fail(`the Engine exited while starting; it logged:\n${await logTail(dataDir)}`);
    }
    try {
      const lock = await readEngineLock(lockPath);
      const client = createEngineClient({ lock, clientClass: "mundus-demo" });
      // Any read proves the port answers and the lock's token works.
      await client.call("time.running", {});
      return { client, pid: lock.pid };
    } catch {
      await new Promise((done) => setTimeout(done, POLL_MS));
    }
  }
  const waited = (START_ATTEMPTS * POLL_MS) / 1000;
  fail(`no Engine answered in ${waited}s (${lockPath}); it logged:\n${await logTail(dataDir)}`);
}

/// The spans of the last `DAYS` days: one working day each, weekends shorter
/// and later, today only as far as it has happened, so nothing is written into
/// the future.
function demoSpans(nowMs) {
  const now = new Date(nowMs);
  const spans = [];
  for (let back = DAYS - 1; back >= 0; back -= 1) {
    const midnight = new Date(now.getFullYear(), now.getMonth(), now.getDate() - back);
    const weekend = midnight.getDay() === 0 || midnight.getDay() === 6;
    let cursor = midnight.getTime() + (weekend ? 11 : WORK_START_HOUR) * 3_600_000;
    for (const [index, minutes] of DAY_MINUTES.entries()) {
      const startSecond = Math.floor(cursor / 1000);
      cursor += Math.max(5, Math.round(minutes * (weekend ? 0.4 : 1))) * 60_000;
      // A minute of slack: a span ending "now" may still be open.
      if (cursor > nowMs - 60_000) continue;
      const owner = APPS[DAY_APPS[index]];
      spans.push({ owner, startSecond, endSecond: Math.floor(cursor / 1000) });
    }
  }
  return spans;
}

/// The demo week, through the Engine API only (`docs/write-boundary.md`: no
/// process but the Engine opens ark.db).
async function seed(client, nowMs) {
  const seenAt = new Date(nowMs).toISOString();
  for (const demo of APPS) {
    await client.call("usage.apps.upsert", {
      tracked_app: trackedApp(demo, seenAt, exePathOf(demo)),
      device_id: DEMO_DEVICE,
    });
  }
  const spans = demoSpans(nowMs);
  const today = new Date(nowMs).toDateString();
  const todaySpans = spans.filter(
    ({ startSecond }) => new Date(startSecond * 1000).toDateString() === today,
  ).length;
  // One call carries many spans and the Engine writes them in one transaction:
  // a span per call cost 24 ms of commit each, so a year of demo data took a
  // minute and a half before the window could open.
  console.error(`demo: seeding ${spans.length} usage spans…`);
  const BATCH = 1_000;
  for (let at = 0; at < spans.length; at += BATCH) {
    await client.call("usage.spans.batch", {
      usage_spans: spans.slice(at, at + BATCH).map(({ owner, startSecond, endSecond }) => ({
        deviceId: DEMO_DEVICE,
        startedAtUnix: startSecond,
        endedAtUnix: endSecond,
        trackedAppId: owner[0],
        windowTitle: owner[1],
        flags: 0,
        updatedAt: new Date(startSecond * 1000).toISOString(),
      })),
    });
  }
  return { apps: APPS.length, spans: spans.length, today: todaySpans };
}

/**
 * The pages, always live: `nsh dev --server-only` serves them on HOT_PORT and
 * the Manager attaches to it, so a saved TSX redraws the window without a
 * restart — the same loop the Atlas demo runs. A checkout without the
 * toolchain still gets a demo, on the bundle compiled into the Manager, and
 * that bundle is rebuilt first so it is at least this tree's own.
 */
async function startPages() {
  try {
    const child = await startDevServer({ root: ROOT, port: HOT_PORT });
    console.error(`demo: pages hot reload from ws://127.0.0.1:${HOT_PORT}/ws`);
    return child;
  } catch (error) {
    console.error(`demo: no hot reload (${error.message})`);
    refreshBundle({ root: ROOT });
    return null;
  }
}

/**
 * On macOS, Dock and Menu Bar read the process name and adaptive Liquid Glass
 * icon (`Assets.car` + `CFBundleIconName`) from the `.app` bundle. Wrap the
 * debug binary in `Mundus Dev.app` and compile `Mundus.icon` into its
 * `Resources/Assets.car` when the icon source is newer.
 */
async function macosDevAppBinary(binaryPath, managerTarget) {
  if (process.platform !== "darwin") return binaryPath;
  const appBundle = path.join(managerTarget, "debug", "Mundus Dev.app");
  const appDir = path.join(appBundle, "Contents");
  const macosDir = path.join(appDir, "MacOS");
  const resourcesDir = path.join(appDir, "Resources");
  const bundledBin = path.join(macosDir, "Mundus Dev");
  await mkdir(macosDir, { recursive: true });
  await mkdir(resourcesDir, { recursive: true });
  await copyFile(binaryPath, bundledBin);

  const iconSource = path.join(ROOT, "desktop", "build", "macos", "Mundus.icon");
  const assetsCar = path.join(resourcesDir, "Assets.car");
  let hasIconCatalog = existsSync(assetsCar);
  if (existsSync(iconSource)) {
    const srcMtime = Math.max(
      (await stat(path.join(iconSource, "icon.json"))).mtimeMs,
      (await stat(path.join(iconSource, "Assets", "mundus.svg"))).mtimeMs,
    );
    const carMtime = hasIconCatalog ? (await stat(assetsCar)).mtimeMs : 0;
    if (srcMtime > carMtime) {
      const partialPlist = path.join(resourcesDir, "icon-partial.plist");
      const compiled = spawnSync(
        "xcrun",
        [
          "actool",
          iconSource,
          "--compile",
          resourcesDir,
          "--output-format",
          "human-readable-text",
          "--notices",
          "--warnings",
          "--errors",
          "--output-partial-info-plist",
          partialPlist,
          "--app-icon",
          "Mundus",
          "--include-all-app-icons",
          "--enable-on-demand-resources",
          "NO",
          "--development-region",
          "en",
          "--target-device",
          "mac",
          "--minimum-deployment-target",
          "15.0",
          "--platform",
          "macosx",
        ],
        { cwd: ROOT, stdio: "ignore" },
      );
      await rm(partialPlist, { force: true });
      hasIconCatalog = compiled.status === 0 && existsSync(assetsCar);
    }
  }

  const iconKeys = hasIconCatalog
    ? `  <key>CFBundleIconFile</key>
  <string>Mundus</string>
  <key>CFBundleIconName</key>
  <string>Mundus</string>
`
    : "";
  const plist = `<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key>
  <string>Mundus Dev</string>
  <key>CFBundleDisplayName</key>
  <string>Mundus Dev</string>
  <key>CFBundleExecutable</key>
  <string>Mundus Dev</string>
  <key>CFBundleIdentifier</key>
  <string>computer.mundus.dev</string>
  <key>CFBundlePackageType</key>
  <string>APPL</string>
${iconKeys}  <key>NSHighResolutionCapable</key>
  <true/>
</dict>
</plist>
`;
  await writeFile(path.join(appDir, "Info.plist"), plist, "utf8");
  const now = new Date();
  await utimes(appBundle, now, now);
  return bundledBin;
}

async function main() {
  let values;
  try {
    values = parseArgs({
      args: process.argv.slice(2),
      options: {
        instance: { type: "string" },
        reset: { type: "boolean" },
        "no-seed": { type: "boolean" },
        help: { type: "boolean", short: "h" },
      },
    }).values;
  } catch (error) {
    console.error(`${error.message}\n\n${HELP}`);
    process.exit(2);
  }
  if (values.help) {
    console.log(HELP);
    return;
  }

  const instance = await pickInstance(values.instance);
  const dataDir = path.resolve(DEMO_ROOT, String(instance));
  // The profile the installed app uses is the one directory a demo never takes.
  const appData = (process.env.APPDATA ?? "").trim();
  if (appData !== "" && dataDir === path.resolve(appData, "Mundus")) {
    fail(`${dataDir} is the installed app's data directory; a demo never starts there`);
  }
  if (isAlive(await lockPid(dataDir))) {
    fail(`instance ${instance} already has an Engine running (${dataDir}); stop it first`);
  }
  if (values.reset) await rm(dataDir, { recursive: true, force: true });
  await mkdir(dataDir, { recursive: true });

  console.error(`demo: instance ${instance} -> ${dataDir}`);
  const engineExe = path.join(targetDirectory([]), "debug", `mundus-engine${EXE}`);
  const managerManifest = path.join("manager", "Cargo.toml");
  const managerTarget = targetDirectory(["--manifest-path", managerManifest]);
  const overall = Date.now();
  let done = phase("building the Engine");
  run("cargo", ["build", "-p", "engine", "--bin", "mundus-engine"]);
  done();
  // Start the pages before building the Manager: the dev server needs nothing
  // from it, and the fallback bundle has to be current before `include_str!`
  // reads it.
  done = phase("starting the pages dev server");
  const hot = await startPages();
  done();
  done = phase("building the Manager");
  run("cargo", ["build", "--manifest-path", managerManifest]);
  done();

  done = phase("starting the Engine");
  const { client, pid } = await startEngine({ dataDir, engineExe });
  done();
  console.error(`demo: engine ${pid} on ${dataDir}`);
  if (!values["no-seed"]) {
    done = phase(`seeding the demo data`);
    const seeded = await seed(client, Date.now());
    const seedSeconds = done();
    console.log(
      `seeded ${seeded.apps} apps and ${seeded.spans} usage spans over ${DAYS} days` +
        ` (${seeded.today} today) as "${DEMO_DEVICE}" in ${seedSeconds.toFixed(1)}s`,
    );
  }
  console.error(
    `demo: ready in ${((Date.now() - overall) / 1000).toFixed(1)}s — opening the window now`,
  );

  const env = { ...process.env, MUNDUS_DATA_DIR: dataDir, MUNDUS_ENGINE_PATH: engineExe };
  env.MUNDUS_WINDOW_TITLE = `mundus-demo-${instance}`;
  if (hot) env.MUNDUS_NSH_DEV_SERVER = `ws://127.0.0.1:${HOT_PORT}/ws`;
  if (existsSync(ICON)) {
    env.MUNDUS_WINDOW_ICON = ICON;
  } else {
    console.error(`demo: no ${ICON}; the window wears the installed app's icon`);
  }
  // No MUNDUS_SKIP_ENGINE_BOOT: the Engine above is already answering, and the
  // Manager reuses a healthy one instead of spawning a second.
  const managerBin = await macosDevAppBinary(
    path.join(managerTarget, "debug", `manager${EXE}`),
    managerTarget,
  );
  const manager = spawn(managerBin, [], {
    stdio: "inherit",
    cwd: ROOT,
    env,
  });
  // The pages server is this script's child, so it goes when the demo does —
  // including a Ctrl+C that ends this process rather than the Manager.
  process.on("exit", () => hot?.kill());
  const code = await new Promise((done) =>
    manager.on("exit", (exitCode, signal) => done(exitCode ?? (signal ? 1 : 0))),
  );
  process.exit(code ?? 0);
}

await main();
