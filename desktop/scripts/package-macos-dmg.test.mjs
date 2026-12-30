import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { mkdtemp, mkdir, writeFile, copyFile, chmod, rm, readFile } from "node:fs/promises";
import { existsSync } from "node:fs";
import os from "node:os";
import path from "node:path";
import { test } from "node:test";
import {
  dmgName,
  MANAGER_MAC_BIN,
  ENGINE_BINARY_UNIX,
  PRODUCT_NAME,
  SERVER_BINARY_UNIX,
} from "./brand.mjs";

const repoRoot = path.resolve(import.meta.dirname, "..", "..");

test("dmgName is Mundus-<ver>.dmg", () => {
  assert.equal(dmgName("1.2.3"), "Mundus-1.2.3.dmg");
});

// stageMacosApp codesigns the bundle on darwin, and codesign refuses plain
// text files as executables, so stand in a real Mach-O there.
async function writeFakeBinary(file, text) {
  if (process.platform === "darwin") await copyFile("/usr/bin/true", file);
  else await writeFile(file, text);
}

// What `nsh package --target macos` leaves: the Manager binary and its pages.
async function makeFixtureManagerApp(parent) {
  const app = path.join(parent, "nsh-out", `${PRODUCT_NAME}.app`);
  await mkdir(path.join(app, "Contents", "MacOS"), { recursive: true });
  await mkdir(path.join(app, "Contents", "Resources", "nsh"), { recursive: true });
  const binary = path.join(app, "Contents", "MacOS", MANAGER_MAC_BIN);
  await writeFakeBinary(binary, "manager-bin");
  await chmod(binary, 0o755);
  await writeFile(path.join(app, "Contents", "Resources", "nsh", "app.json"), "{}\n");
  await writeFile(path.join(app, "Contents", "Info.plist"), "<plist>nsh</plist>\n");
  return app;
}

// A hermetic checkout root for the independent connector build: the real
// build script + its manifest mirror + one demo connector with a valid
// source manifest (the same fixture pattern the tarball/zip tests use).
async function makeFixtureBundleRoot(parent) {
  const root = path.join(parent, "fixture-root");
  await mkdir(path.join(root, "scripts"), { recursive: true });
  for (const name of ["build-connectors.mjs", "connector-manifest.mjs"]) {
    await copyFile(path.join(repoRoot, "scripts", name), path.join(root, "scripts", name));
  }
  await mkdir(path.join(root, "connectors", "demo"), { recursive: true });
  await writeFile(
    path.join(root, "connectors", "registry.json"),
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
    path.join(root, "connectors", "demo", "connector.json"),
    JSON.stringify({
      id: "demo",
      name: "Demo package",
      version: "1.2.3",
      entry: "entry.mjs",
      permissions: ["objects.upsert"],
    }),
  );
  await writeFile(
    path.join(root, "connectors", "demo", "entry.mjs"),
    "export function main() { return 1; }\n",
  );
  return root;
}

// Fake the two staged binaries under CARGO_TARGET_DIR (the layout the
// packager reads) and the tray helper under the repo's desktop/.tmp.
async function fakeStagedInputs(root) {
  const cargoTarget = path.join(root, "cargo-target");
  await mkdir(path.join(cargoTarget, "release"), { recursive: true });
  for (const [name, text] of [
    [ENGINE_BINARY_UNIX, "engine-bin"],
    [SERVER_BINARY_UNIX, "server-bin"],
  ]) {
    const file = path.join(cargoTarget, "release", name);
    await writeFakeBinary(file, text);
    await chmod(file, 0o755);
  }
  const previous = process.env.CARGO_TARGET_DIR;
  process.env.CARGO_TARGET_DIR = cargoTarget;
  const helpersDir = path.resolve(import.meta.dirname, "..", ".tmp", "native", "macos");
  await mkdir(helpersDir, { recursive: true });
  const trayHelper = path.join(helpersDir, "engine-menu-bar");
  const createdTrayHelper = !existsSync(trayHelper);
  if (createdTrayHelper) await writeFakeBinary(trayHelper, "tray-helper");
  return { previous, createdTrayHelper, trayHelper };
}

async function restoreStagedInputs(root, previous, createdTrayHelper, trayHelper) {
  if (createdTrayHelper) await rm(trayHelper, { force: true });
  if (previous === undefined) delete process.env.CARGO_TARGET_DIR;
  else process.env.CARGO_TARGET_DIR = previous;
  await rm(root, { recursive: true, force: true });
}

test("stageMacosApp lays out Engine + Manager + CLI + helpers for lookup", async () => {
  const { stageMacosApp } = await import("./package-macos-dmg.mjs");
  const root = await mkdtemp(path.join(os.tmpdir(), "mundus-dmg-"));
  const previous = process.env.CARGO_TARGET_DIR;
  try {
    const cargoTarget = path.join(root, "cargo-target");
    await mkdir(path.join(cargoTarget, "release"), { recursive: true });
    const engine = path.join(cargoTarget, "release", ENGINE_BINARY_UNIX);
    const server = path.join(cargoTarget, "release", SERVER_BINARY_UNIX);
    await writeFakeBinary(engine, "engine-bin");
    await writeFakeBinary(server, "server-bin");
    await chmod(engine, 0o755);
    await chmod(server, 0o755);
    process.env.CARGO_TARGET_DIR = cargoTarget;

    // Helpers under desktop/.tmp relative to package script — point via real tree.
    // stageMacosApp reads desktop/.tmp/native/macos from the repo; create there
    // only if missing and clean up after.
    const helpersDir = path.resolve(import.meta.dirname, "..", ".tmp", "native", "macos");
    await mkdir(helpersDir, { recursive: true });
    const helper = path.join(helpersDir, "hotkey-hold-monitor");
    const createdHelper = !existsSync(helper);
    if (createdHelper) await writeFakeBinary(helper, "helper");
    const trayHelper = path.join(helpersDir, "engine-menu-bar");
    const createdTrayHelper = !existsSync(trayHelper);
    if (createdTrayHelper) await writeFakeBinary(trayHelper, "tray-helper");

    try {
      const stageDir = path.join(root, "stage");
      const bundleRoot = await makeFixtureBundleRoot(root);
      const managerApp = await makeFixtureManagerApp(root);
      const appPath = stageMacosApp({ version: "1.2.3", stageDir, bundleRoot, managerApp });
      // NSH's pages travel with the binary; its plist gives way to ours.
      assert.equal(
        existsSync(path.join(appPath, "Contents", "Resources", "nsh", "app.json")),
        true,
      );
      // The official connector packages stage into Contents/Resources from
      // the fixture root (hermetic); the real-catalog content is asserted by
      // the dedicated bundle test below.
      assert.equal(
        existsSync(
          path.join(
            appPath,
            "Contents",
            "Resources",
            "connectors-bundle",
            "dist",
            "demo",
            "connector.json",
          ),
        ),
        true,
      );
      // The app carries the product name alone: "Mundus.app".
      assert.ok(appPath.endsWith(`${PRODUCT_NAME}.app`));
      assert.equal(existsSync(path.join(appPath, "Contents", "MacOS", MANAGER_MAC_BIN)), true);
      assert.equal(existsSync(path.join(appPath, "Contents", "MacOS", ENGINE_BINARY_UNIX)), true);
      // The product CLI ships inside the .app next to the Engine.
      assert.equal(existsSync(path.join(appPath, "Contents", "MacOS", SERVER_BINARY_UNIX)), true);
      assert.equal(
        existsSync(
          path.join(appPath, "Contents", "MacOS", "native", "macos", "hotkey-hold-monitor"),
        ),
        false,
      );
      assert.equal(
        existsSync(path.join(appPath, "Contents", "MacOS", "native", "macos", "engine-menu-bar")),
        true,
      );
      const plist = await readFile(path.join(appPath, "Contents", "Info.plist"), "utf8");
      assert.doesNotMatch(
        plist,
        /NSMicrophoneUsageDescription|NSSpeechRecognitionUsageDescription/,
      );
      assert.match(plist, /<key>CFBundleIconFile<\/key>\s*<string>mundus<\/string>/);
      assert.match(plist, /<key>LSUIElement<\/key>\s*<true\/>/);
      if (process.platform === "darwin") {
        assert.equal(existsSync(path.join(appPath, "Contents", "Resources", "mundus.icns")), true);
      }
    } finally {
      if (createdHelper) await rm(helper, { force: true });
      if (createdTrayHelper) await rm(trayHelper, { force: true });
    }
  } finally {
    if (previous === undefined) delete process.env.CARGO_TARGET_DIR;
    else process.env.CARGO_TARGET_DIR = previous;
    await rm(root, { recursive: true, force: true });
  }
});

test("stageMacosApp fails closed when the CLI binary was not built", async () => {
  const { stageMacosApp } = await import("./package-macos-dmg.mjs");
  const root = await mkdtemp(path.join(os.tmpdir(), "mundus-dmg-"));
  const previous = process.env.CARGO_TARGET_DIR;
  try {
    const cargoTarget = path.join(root, "cargo-target");
    await mkdir(path.join(cargoTarget, "release"), { recursive: true });
    // Engine present, the mundus-server CLI binary absent.
    const engine = path.join(cargoTarget, "release", ENGINE_BINARY_UNIX);
    await writeFakeBinary(engine, "engine-bin");
    process.env.CARGO_TARGET_DIR = cargoTarget;
    const managerApp = await makeFixtureManagerApp(root);
    assert.throws(
      () => stageMacosApp({ version: "1.2.3", stageDir: path.join(root, "stage"), managerApp }),
      (error) => {
        assert.match(error.message, new RegExp(`missing ${SERVER_BINARY_UNIX}`));
        return true;
      },
    );
  } finally {
    if (previous === undefined) delete process.env.CARGO_TARGET_DIR;
    else process.env.CARGO_TARGET_DIR = previous;
    await rm(root, { recursive: true, force: true });
  }
});

test("stageMacosApp fails closed when the Manager app was not packaged", async () => {
  const { stageMacosApp } = await import("./package-macos-dmg.mjs");
  const root = await mkdtemp(path.join(os.tmpdir(), "mundus-dmg-"));
  const { previous, createdTrayHelper, trayHelper } = await fakeStagedInputs(root);
  try {
    assert.throws(
      () =>
        stageMacosApp({
          version: "1.2.3",
          stageDir: path.join(root, "stage"),
          managerApp: path.join(root, "nowhere.app"),
        }),
      /run `nsh package --target macos` in manager\/ui/,
    );
  } finally {
    await restoreStagedInputs(root, previous, createdTrayHelper, trayHelper);
  }
});

test("createUnsignedDmg refuses non-darwin hosts", async () => {
  if (process.platform === "darwin") return;
  const { createUnsignedDmg } = await import("./package-macos-dmg.mjs");
  assert.throws(
    () => createUnsignedDmg({ appPath: "/tmp/x.app", dmgPath: "/tmp/x.dmg", volumeName: "x" }),
    /requires macOS/,
  );
});

test("dmgbuild settings carry the drag-to-Applications layout", async () => {
  const source = await readFile(path.join(import.meta.dirname, "package-macos-dmg.mjs"), "utf8");
  // Applications symlink, volume icon, and hidpi background are what turn the
  // raw image into the classic install window — guard them in the settings.
  assert.match(source, /"symlinks":\s*\{\s*"Applications":\s*"\/Applications"\s*\}/);
  assert.match(source, /"icon":.*mundus\.icns/);
  assert.match(source, /"background":/);
  assert.match(source, /"icon_locations":\s*\{[^}]*"Applications":\s*\(495,\s*195\)/);
});

test("gatekeeper check uses the packaged Mundus.app bundle name", async () => {
  const source = await readFile(
    path.join(import.meta.dirname, "macos-gatekeeper-check.mjs"),
    "utf8",
  );
  assert.match(source, /const APP_NAME = `\$\{PRODUCT_NAME\}\.app`;/);
  assert.doesNotMatch(source, /PRODUCT_NAME\} Manager\.app/);
});

test("stageMacosApp stages the official connectors bundle into Contents/Resources", async () => {
  const { stageMacosApp } = await import("./package-macos-dmg.mjs");
  const { verifyStagedBundle } = await import("./connectors-bundle.mjs");
  const root = await mkdtemp(path.join(os.tmpdir(), "mundus-dmg-bundle-"));
  const { previous, createdTrayHelper, trayHelper } = await fakeStagedInputs(root);
  try {
    // Default bundle root: the REAL checkout, so the staged bundle carries
    // the real official connectors (hevy + huawei-health) built by the real
    // build script — the reviewer NO-GO scenario, asserted end to end.
    const managerApp = await makeFixtureManagerApp(root);
    const stageDir = path.join(root, "stage");
    const appPath = stageMacosApp({ version: "1.2.3", stageDir, managerApp });
    const bundle = path.join(appPath, "Contents", "Resources", "connectors-bundle");

    const catalog = JSON.parse(await readFile(path.join(bundle, "catalog.json"), "utf8"));
    assert.deepEqual(
      catalog.connectors.map((connector) => connector.id).sort(),
      ["hevy", "huawei-health"],
      "the staged catalog lists the official connectors",
    );
    for (const id of ["hevy", "huawei-health"]) {
      const manifest = JSON.parse(
        await readFile(path.join(bundle, "dist", id, "connector.json"), "utf8"),
      );
      assert.deepEqual(Object.keys(manifest), [
        "id",
        "name",
        "version",
        "entry",
        "entrySha256",
        "permissions",
      ]);
      assert.equal(manifest.id, id);
      assert.match(manifest.entrySha256, /^[0-9a-f]{64}$/);
      // entrySha256 pins the STAGED entry bytes.
      const entry = await readFile(path.join(bundle, "dist", id, manifest.entry));
      assert.equal(manifest.entrySha256, createHash("sha256").update(entry).digest("hex"));
      // integrity.json verifies against the staged payload files.
      const integrity = JSON.parse(
        await readFile(path.join(bundle, "dist", id, "integrity.json"), "utf8"),
      );
      assert.equal(integrity.algorithm, "sha256");
      for (const [name, hash] of Object.entries(integrity.files)) {
        const file = await readFile(path.join(bundle, "dist", id, name));
        assert.equal(createHash("sha256").update(file).digest("hex"), hash, `${id}/${name} hash`);
      }
    }
    // The packager's own fail-closed verifier accepts the staged tree.
    assert.equal(verifyStagedBundle(bundle).connectors.length, 2);
  } finally {
    await restoreStagedInputs(root, previous, createdTrayHelper, trayHelper);
  }
});

test("verifyStagedBundle refuses a missing or tampered bundle fail-closed", async () => {
  const { stageConnectorsBundle, verifyStagedBundle } = await import("./connectors-bundle.mjs");
  const root = await mkdtemp(path.join(os.tmpdir(), "mundus-bundle-verify-"));
  try {
    assert.throws(() => verifyStagedBundle(path.join(root, "missing")), /no catalog\.json/);

    const bundleRoot = await makeFixtureBundleRoot(root);
    const bundle = path.join(root, "bundle");
    stageConnectorsBundle({ root: bundleRoot, bundleDir: bundle });
    assert.equal(verifyStagedBundle(bundle).connectors.length, 1);

    // Tamper with a staged entry file: the entry pin must refuse it.
    await writeFile(path.join(bundle, "dist", "demo", "entry.mjs"), "// tampered\n");
    assert.throws(() => verifyStagedBundle(bundle), /sha256 does not match entrySha256/);
  } finally {
    await rm(root, { recursive: true, force: true });
  }
});
