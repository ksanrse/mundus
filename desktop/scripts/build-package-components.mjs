#!/usr/bin/env node
import { spawnSync } from "node:child_process";
import { cpSync, existsSync, mkdirSync, rmSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

import { env, MANAGER_EXE } from "./brand.mjs";
import { packageManager } from "./nsh-cli.mjs";
import { releaseBuildIdentity } from "./release-build-env.mjs";
import { stampExe } from "./stamp-exe.mjs";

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
// Manager (`manager/`) as `nsh package` lays it out, `Mundus.exe` with its
// `nsh\\` directory beside it, under the name the tray resolves.
// Same product version and source commit the Engine bakes in
// (build-backend.mjs / release-build-env.mjs), so the About page shows the
// Mundus version rather than the crate's 0.1.0.
const identity = releaseBuildIdentity(root);
const built = packageManager("windows", identity.env);
const managerExe = path.join(built, MANAGER_EXE);
if (!existsSync(managerExe)) {
  console.error(`[build-package-components] missing ${managerExe}`);
  process.exit(1);
}
// Wipe the whole staging area — a stale sibling dir must never reach the
// installer payload.
const componentsRoot = path.join(root, "desktop", ".tmp", "components");
rmSync(componentsRoot, { recursive: true, force: true });
const managerStage = path.join(componentsRoot, "manager", "win-unpacked");
mkdirSync(path.dirname(managerStage), { recursive: true });
cpSync(built, managerStage, { recursive: true });
stampExe(path.join(managerStage, MANAGER_EXE), identity.productVersion);
