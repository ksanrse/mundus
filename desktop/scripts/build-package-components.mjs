#!/usr/bin/env node
import { spawnSync } from "node:child_process";
import { copyFileSync, existsSync, mkdirSync, readdirSync, rmSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

import { env, MANAGER_EXE } from "./brand.mjs";
import { releaseBuildIdentity } from "./release-build-env.mjs";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../..");
// Release preflight demands a clean worktree on main; local staging (for
// `just build-local`) skips it.
const local = process.argv.includes("--local") || env("RELEASE_LOCAL") === "1";
if (!local) {
  const preflight = spawnSync(
    process.execPath,
    [path.join(root, "desktop", "scripts", "release-preflight.mjs"), "--platform", "win"],
    { cwd: path.join(root, "desktop"), stdio: "inherit", windowsHide: true },
  );
  if (preflight.status !== 0) process.exit(preflight.status ?? 1);
}
// Manager is the only bundled component: `components/manager` ships the NSH
// Manager (`manager/`), a single-file Rust/GPUI exe that embeds its pages as
// `ui/bundle.js`, staged under the packaged name the tray resolves. The target
// triple is the toolchain.target the release BOM records for Windows builds.
const MANAGER_TARGET = "x86_64-pc-windows-msvc";
const managerRelease = path.join(root, "manager", "target", MANAGER_TARGET, "release");
const managerBuild = spawnSync(
  "cargo",
  [
    "build",
    "--locked",
    "--release",
    "--target",
    MANAGER_TARGET,
    "--manifest-path",
    path.join(root, "manager", "Cargo.toml"),
    "--target-dir",
    path.join(root, "manager", "target"),
  ],
  {
    cwd: path.join(root, "manager"),
    stdio: "inherit",
    windowsHide: true,
    // Same product version and source commit the Engine bakes in
    // (build-backend.mjs / release-build-env.mjs), so the About page shows
    // the Mundus version rather than the crate's 0.1.0.
    env: releaseBuildIdentity(root).env,
  },
);
if (managerBuild.status !== 0) process.exit(managerBuild.status ?? 1);
const managerExe = path.join(managerRelease, "manager.exe");
if (!existsSync(managerExe)) {
  console.error(`[build-package-components] missing ${managerExe}`);
  process.exit(1);
}
// Wipe the whole staging area — a stale sibling dir must never reach the
// installer payload.
const componentsRoot = path.join(root, "desktop", ".tmp", "components");
rmSync(componentsRoot, { recursive: true, force: true });
const managerStage = path.join(componentsRoot, "manager", "win-unpacked");
mkdirSync(managerStage, { recursive: true });
copyFileSync(managerExe, path.join(managerStage, MANAGER_EXE));
for (const entry of readdirSync(managerRelease)) {
  if (entry.toLowerCase().endsWith(".dll"))
    copyFileSync(path.join(managerRelease, entry), path.join(managerStage, entry));
}
