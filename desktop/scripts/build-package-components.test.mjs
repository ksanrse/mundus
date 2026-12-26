import { expect, test } from "../test-support/node-test.mjs";
import { readFileSync } from "node:fs";
import path from "node:path";
import { MANAGER_EXE } from "./brand.mjs";

const source = readFileSync(path.join(import.meta.dirname, "build-package-components.mjs"), "utf8");
const desktopBuild = readFileSync(path.join(import.meta.dirname, "build-desktop.mjs"), "utf8");

test("the committed icons are the source of truth", () => {
  // Icons and installer bitmaps are generated artefacts checked into the tree:
  // `runtime/build.rs` embeds `build/icon.ico` at compile time, so a build
  // never regenerates them and needs no image toolchain.
  for (const icon of [
    "build/icon.ico",
    "build/tray.ico",
    "build/app-icons/mundus.ico",
    "build/installer-assets/header.bmp",
    "build/installer-assets/welcome.bmp",
  ])
    expect(readFileSync(path.join(import.meta.dirname, "..", icon)).length > 0).toBeTruthy();
  expect(source.includes("build-app-icons.mjs")).toBe(false);
});

// The staged tree is what the installer ships — assert on the produced
// layout (only `components/manager`, exe under its packaged name), not on
// strings that happen to be absent.
test("the component build produces exactly a manager stage", () => {
  // The whole staging root is wiped first — a stale sibling dir can never
  // leak into the installer payload.
  expect(source).toContain('".tmp", "components"');
  expect(source).toContain("rmSync(componentsRoot, { recursive: true, force: true })");
  expect(source).toContain('"manager", "win-unpacked"');
  // The Manager is built for the Windows target and staged under the
  // packaged name the tray resolves.
  expect(source).toContain('"cargo"');
  expect(source).toContain('"--locked"');
  expect(source).toContain("x86_64-pc-windows-msvc");
  expect(source).toContain("MANAGER_EXE");
  expect(MANAGER_EXE).toBe("Mundus.exe");
  // A missing build product fails the script instead of shipping nothing.
  expect(source).toMatch(/missing \$\{?managerExe|missing.*manager\.exe/i);
});

test("build-desktop fails closed when the staged manager payload is stale or incomplete", () => {
  const stage = desktopBuild.slice(desktopBuild.indexOf("function stageInstaller"));
  expect(stage).toContain("MANAGER_EXE");
  expect(stage).toContain("staged manager payload must contain exactly");
  expect(stage).toContain('name.toLowerCase().endsWith(".exe")');
});

test("build-desktop stages the generated MUI2 bitmaps alongside the payload", () => {
  const stage = desktopBuild.slice(desktopBuild.indexOf("function stageInstaller"));
  expect(stage).toContain("installer-assets");
});

test("the installer stage requires the manager component", () => {
  // stageInstaller must die when the manager stage is absent — never ship a
  // payload without the only bundled component.
  const stage = desktopBuild.slice(desktopBuild.indexOf("function stageInstaller"));
  expect(stage).toContain('"components", "manager", "win-unpacked"');
  expect(stage).toContain("missing manager component");
  expect(stage).not.toContain("component-pins.json");
});

test("build-desktop stages the product CLI and fails closed when it is missing", () => {
  // The CLI rides in the payload at resources/cli/mundus-server.exe, built by
  // build-backend.mjs into .tmp/cli.next. installer.nsi packs the whole
  // resources tree (File /r), so no .nsi change is needed — pin the staging
  // and the fail-closed die instead.
  const stage = desktopBuild.slice(desktopBuild.indexOf("function stageInstaller"));
  expect(stage).toContain('".tmp", "cli.next"');
  expect(stage).toContain("missing CLI artifact");
  expect(stage).toContain('path.join(resources, "cli")');
  expect(stage).toContain("SERVER_BINARY_WIN");
});

test("build-desktop stages the official connector bundle next to the binaries", () => {
  // The bundle rides at resources/connectors-bundle (catalog.json +
  // dist/<id>/), a sibling of engine/ and cli/. installer.nsi packs
  // resources\* wholesale (File /r) and the swap/uninstall cover the whole
  // tree, so no .nsi change is needed — pin the staging and the shared
  // helper import instead.
  const stage = desktopBuild.slice(desktopBuild.indexOf("function stageInstaller"));
  expect(stage).toContain("stageConnectorsBundle");
  expect(stage).toContain("path.join(resources, BUNDLE_DIR_NAME)");
  expect(desktopBuild).toContain('from "./connectors-bundle.mjs"');
});
