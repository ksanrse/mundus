import assert from "node:assert/strict";
import { mkdtemp, mkdir, writeFile, copyFile, chmod, rm, readFile } from "node:fs/promises";
import { existsSync } from "node:fs";
import os from "node:os";
import path from "node:path";
import { test } from "node:test";
import { dmgName, MANAGER_MAC_BIN, ENGINE_BINARY_UNIX, PRODUCT_NAME } from "./brand.mjs";

test("dmgName is Mundus-<ver>.dmg", () => {
  assert.equal(dmgName("1.2.3"), "Mundus-1.2.3.dmg");
});

// stageMacosApp codesigns the bundle on darwin, and codesign refuses plain
// text files as executables, so stand in a real Mach-O there.
async function writeFakeBinary(file, text) {
  if (process.platform === "darwin") await copyFile("/usr/bin/true", file);
  else await writeFile(file, text);
}

test("stageMacosApp lays out Engine + Manager + helpers for lookup", async () => {
  const { stageMacosApp } = await import("./package-macos-dmg.mjs");
  const root = await mkdtemp(path.join(os.tmpdir(), "mundus-dmg-"));
  const previous = process.env.CARGO_TARGET_DIR;
  try {
    const cargoTarget = path.join(root, "cargo-target");
    await mkdir(path.join(cargoTarget, "release"), { recursive: true });
    const engine = path.join(cargoTarget, "release", ENGINE_BINARY_UNIX);
    const manager = path.join(cargoTarget, "release", "manager");
    await writeFakeBinary(engine, "engine-bin");
    await writeFakeBinary(manager, "manager-bin");
    await chmod(engine, 0o755);
    await chmod(manager, 0o755);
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
    const launcherHelper = path.join(helpersDir, "engine-launcher");
    const createdLauncherHelper = !existsSync(launcherHelper);
    if (createdLauncherHelper) await writeFakeBinary(launcherHelper, "launcher-helper");

    try {
      const stageDir = path.join(root, "stage");
      const appPath = stageMacosApp({ version: "1.2.3", stageDir });
      // The app carries the product name alone: "Mundus.app".
      assert.ok(appPath.endsWith(`${PRODUCT_NAME}.app`));
      assert.equal(existsSync(path.join(appPath, "Contents", "MacOS", MANAGER_MAC_BIN)), true);
      assert.equal(existsSync(path.join(appPath, "Contents", "MacOS", ENGINE_BINARY_UNIX)), true);
      assert.equal(
        existsSync(
          path.join(appPath, "Contents", "MacOS", "native", "macos", "hotkey-hold-monitor"),
        ),
        true,
      );
      assert.equal(
        existsSync(path.join(appPath, "Contents", "MacOS", "native", "macos", "engine-menu-bar")),
        true,
      );
      assert.equal(
        existsSync(path.join(appPath, "Contents", "MacOS", "native", "macos", "engine-launcher")),
        false,
      );
      const helperBundle = path.join(appPath, "Contents", "Helpers", "MundusEngine.app");
      assert.equal(
        existsSync(path.join(helperBundle, "Contents", "MacOS", "engine-launcher")),
        true,
      );
      const helperPlist = await readFile(path.join(helperBundle, "Contents", "Info.plist"), "utf8");
      assert.match(
        helperPlist,
        /<key>CFBundleIdentifier<\/key>\s*<string>computer\.mundus\.app\.engine<\/string>/,
      );
      assert.match(helperPlist, /<key>LSUIElement<\/key>\s*<true\/>/);
      const plist = await readFile(path.join(appPath, "Contents", "Info.plist"), "utf8");
      assert.match(plist, /<key>CFBundleIconFile<\/key>\s*<string>mundus<\/string>/);
      assert.match(plist, /<key>LSUIElement<\/key>\s*<true\/>/);
      if (process.platform === "darwin") {
        assert.equal(existsSync(path.join(appPath, "Contents", "Resources", "mundus.icns")), true);
      }
    } finally {
      if (createdHelper) await rm(helper, { force: true });
      if (createdTrayHelper) await rm(trayHelper, { force: true });
      if (createdLauncherHelper) await rm(launcherHelper, { force: true });
    }
  } finally {
    if (previous === undefined) delete process.env.CARGO_TARGET_DIR;
    else process.env.CARGO_TARGET_DIR = previous;
    await rm(root, { recursive: true, force: true });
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
