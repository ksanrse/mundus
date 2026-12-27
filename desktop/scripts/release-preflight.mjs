#!/usr/bin/env node

import { execFileSync } from "node:child_process";
import { existsSync, readFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { readReleaseVersion } from "./release-version.mjs";
import { compareSemver } from "./release-utils.mjs";
import { deriveReleaseBom, VERSION_CHANNEL } from "./release-bom.mjs";
import { latestPublishedRelease } from "./release-plan.mjs";
import { RELEASE_REPOS } from "./release-repos.mjs";

export const SHELL_ROOT = path.resolve(import.meta.dirname, "..");

export function currentCommit() {
  return execFileSync("git", ["rev-parse", "HEAD"], { cwd: SHELL_ROOT, encoding: "utf8" }).trim();
}

export function ensureCleanSource(repoRoot = path.resolve(SHELL_ROOT, "..")) {
  const tracked = execFileSync("git", ["status", "--porcelain", "--untracked-files=no"], {
    cwd: repoRoot,
    encoding: "utf8",
  }).trim();
  const untracked = execFileSync(
    "git",
    [
      "ls-files",
      "--others",
      "--exclude-standard",
      "--",
      "desktop/scripts",
      "desktop/build",
      "manager",
      "runtime/src",
      "runtime/crates",
    ],
    { cwd: repoRoot, encoding: "utf8" },
  ).trim();
  if (tracked || untracked) {
    const status = execFileSync("git", ["status", "--porcelain"], {
      cwd: repoRoot,
      encoding: "utf8",
    }).trim();
    throw new Error(
      `release builds require a clean tracked and source worktree${status ? `\n${status}` : ""}`,
    );
  }
}

// KOS-233: the Engine is built from the same commit/version as Desktop
// (build-backend.mjs). This catches a stale `.tmp/engine.next` left over
// from an earlier, differently-versioned build — the exact class of bug that
// let a published Engine 0.1.3 silently ship under a local 0.9.38 Desktop.
export function verifyEngineArtifact(version, commit) {
  const file = path.join(SHELL_ROOT, ".tmp", "engine.next", "engine-manifest.json");
  if (!existsSync(file)) throw new Error(`Engine manifest is missing: ${file}`);
  const manifest = JSON.parse(readFileSync(file, "utf8"));
  if (manifest.version !== version)
    throw new Error(
      `Engine manifest version ${manifest.version} does not match release version ${version} — rerun build:backend`,
    );
  if (manifest.source_commit !== commit)
    throw new Error(
      `Engine manifest source_commit does not match HEAD — rerun build:backend (stale .tmp/engine.next?)`,
    );
  return manifest;
}

// Reject a release that isn't strictly newer than the latest published tag —
// this is what makes "one product, one version" hold across the whole
// history, not just at build time. A nightly (`X.Y.Z-nightly.N`) is newer than
// every published stable release by semver precedence, so the same rule keeps
// it above the baseline. Network-dependent, so it is the one check
// `--local`/MUNDUS_RELEASE_LOCAL skip: an offline or throwaway local build has
// no way to reach the GitHub API and does not need this guarantee.
//
// The list endpoint (not releases/latest) is deliberate: `latest` answers 404
// both for a missing repo and for a repo with zero releases, while the list
// answers 200 `[]` for the latter — the only state in which any version is
// publishable, which is exactly what a first publish relies on.
export async function assertVersionIsPublishable({ platform, version, fetchImpl = fetch }) {
  const repo = RELEASE_REPOS[platform];
  if (!repo) throw new Error(`Unknown platform "${platform}"`);
  const response = await fetchImpl(`https://api.github.com/repos/${repo}/releases?per_page=100`);
  if (!response.ok)
    throw new Error(
      `could not read the published ${repo} releases (HTTP ${response.status}) — pass --local for an offline/local build`,
    );
  const latest = latestPublishedRelease(await response.json())?.version;
  if (!latest) return;
  const order = compareSemver(version, latest);
  // Windows creates a new cortex release and must be strictly newer.
  // macOS and the Linux server attach assets to the same product version
  // (KOS-349), so equal is allowed; only a downgrade fails.
  if (platform === "mac" || platform === "linux") {
    if (order < 0)
      throw new Error(
        `release version ${version} must be greater than or equal to the latest published ${latest} on ${repo}`,
      );
    return;
  }
  if (order <= 0)
    throw new Error(
      `release version ${version} must be greater than the latest published ${latest} on ${repo}`,
    );
}

// Release builds are cut from `main` HEAD only — this is what "no local flag"
// buys: the published binary can always be reproduced from a plain `git
// checkout main`. `--local`/MUNDUS_RELEASE_LOCAL is for testing a build off a
// feature branch (e.g. this very branch before it merges).
export function assertBuildingFromMain(
  repoRoot,
  currentBranch = () =>
    execFileSync("git", ["rev-parse", "--abbrev-ref", "HEAD"], {
      cwd: repoRoot,
      encoding: "utf8",
    }).trim(),
) {
  const branch = currentBranch();
  if (branch !== "main")
    throw new Error(
      `release builds must run from main HEAD (current branch: ${branch}) — pass --local (or set MUNDUS_RELEASE_LOCAL=1) for an offline/local build off another ref`,
    );
}

export async function runReleasePreflight({ platform, local = false, requireCleanSource = true }) {
  if (platform !== "win" && platform !== "mac" && platform !== "linux")
    throw new Error(`Unknown platform "${platform}"`);
  // Each channel reads its own pin. A mac preflight never loads the win
  // version, and the win path below never loads mac. The Linux server reads
  // the win pin (KOS-233 one-product-one-version, VERSION_CHANNEL in
  // release-bom.mjs).
  const version = readReleaseVersion({ platform: VERSION_CHANNEL[platform] ?? platform });
  // Local / CI handoff builds (MUNDUS_RELEASE_LOCAL) may bump the pin on a
  // detached plan.sha without committing — skip the clean-tree gate.
  // Publish also skips it: the build already passed this check, and may have
  // written ignored or generated files afterwards.
  if (!local && requireCleanSource) ensureCleanSource();
  const commit = currentCommit();
  if (!local) {
    assertBuildingFromMain(path.resolve(SHELL_ROOT, ".."));
    await assertVersionIsPublishable({ platform, version });
  }
  // KOS-349: both win and mac derive a platform BOM. Windows still verifies
  // the staged Engine payload under .tmp/engine.next; mac packaging reads
  // cargo release binaries directly, so the Engine manifest check is win-only.
  const bom = await deriveReleaseBom(path.resolve(SHELL_ROOT, ".."), platform, commit);
  if (platform === "win") verifyEngineArtifact(version, commit);
  return { platform, version, currentCommit: commit, bom };
}

export function resolvePreflightArgs(args, env = process.env) {
  const index = args.indexOf("--platform");
  return {
    platform: index === -1 ? undefined : args[index + 1],
    local: args.includes("--local") || env.MUNDUS_RELEASE_LOCAL === "1",
  };
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const { platform, local } = resolvePreflightArgs(process.argv.slice(2));
  runReleasePreflight({ platform, local })
    .then(({ platform: checkedPlatform, version, bom }) =>
      console.log(`[release-preflight] PASS ${checkedPlatform} v${version} BOM ${bom.value.id}`),
    )
    .catch((error) => {
      console.error(
        `[release-preflight] FATAL: ${error instanceof Error ? error.message : String(error)}`,
      );
      process.exitCode = 1;
    });
}
