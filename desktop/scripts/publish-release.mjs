#!/usr/bin/env node

import { spawnSync } from "node:child_process";
import { existsSync, mkdirSync, writeFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { requireArgs } from "./release-utils.mjs";
import { verifyLocalReleaseManifest } from "./release-channel-local.mjs";
import {
  createReleaseManifest,
  MANIFEST_CREATOR_PLATFORM,
  manifestBytes,
  mergeReleaseManifest,
  parseReleaseManifest,
  RELEASE_MANIFEST_FILE,
} from "./release-manifest.mjs";
import { previousReleaseBaseline } from "./release-plan.mjs";
import { runReleasePreflight } from "./release-preflight.mjs";
import { releaseTarget } from "./release-repos.mjs";
import {
  assertExactArtifactSet,
  assertReceiptMatchesBom,
  readReceipt,
  verifyReceiptArtifacts,
} from "./release-receipt.mjs";
import { dmgName, installerName } from "./brand.mjs";
import { isNightlyVersion } from "./release-version.mjs";

const ROOT = path.resolve(import.meta.dirname, "..");

/// The rolling release the updater's feed reads (`DEFAULT_FEED_BASE` in
/// `runtime/src/updater/feed.rs`). Every publish refreshes it, so the address
/// never depends on which release GitHub happens to mark as latest — a
/// component release (`dictation-v*`) once took that badge and left the product
/// without a `manifest.json` to read.
export const FEED_POINTER_TAG = "nightly";

function die(message) {
  throw new Error(message);
}

/** True when gh release view succeeds for v${version}. */
export function releaseExists(repository, version, run = spawnSync) {
  const result = run("gh", ["release", "view", `v${version}`, "--repo", repository], {
    cwd: ROOT,
    encoding: "utf8",
    stdio: ["ignore", "pipe", "pipe"],
    windowsHide: true,
    env: process.env,
  });
  if (result.error) throw result.error;
  return result.status === 0;
}

export function duplicateRelease(repository, version, run = spawnSync) {
  if (releaseExists(repository, version, run))
    die(`immutable release already exists: ${repository} v${version}`);
  // releaseExists already ran gh; re-probe for fail-closed auth errors when
  // the release is missing (status !== 0).
  const result = run("gh", ["release", "view", `v${version}`, "--repo", repository], {
    cwd: ROOT,
    encoding: "utf8",
    stdio: ["ignore", "pipe", "pipe"],
    windowsHide: true,
    env: process.env,
  });
  if (result.error) throw result.error;
  const output = `${result.stdout}\n${result.stderr}`.toLowerCase();
  if (!/(?:release\s+not\s+found|http\D*404|status\D*404)/i.test(output))
    die(`duplicate-release check failed closed: ${result.stderr?.trim() || "unknown gh error"}`);
}

function installerFileName(platform, version) {
  return platform === "mac" ? dmgName(version) : installerName(version);
}

/**
 * manifest.json already attached to release v<version>, or null when the
 * release has none yet. Fails closed on any gh/API error.
 */
export function fetchReleaseManifest(repository, version, run = spawnSync) {
  const options = {
    cwd: ROOT,
    encoding: "utf8",
    stdio: ["ignore", "pipe", "pipe"],
    windowsHide: true,
    env: process.env,
  };
  const view = run("gh", ["api", `repos/${repository}/releases/tags/v${version}`], options);
  if (view.error) throw view.error;
  if (view.status !== 0)
    die(`cannot read release v${version} assets: ${view.stderr?.trim() || "gh api failed"}`);
  const asset = (JSON.parse(view.stdout).assets ?? []).find(
    ({ name }) => name === RELEASE_MANIFEST_FILE,
  );
  if (!asset) return null;
  const raw = run(
    "gh",
    [
      "api",
      "-H",
      "Accept: application/octet-stream",
      `repos/${repository}/releases/assets/${asset.id}`,
    ],
    options,
  );
  if (raw.error) throw raw.error;
  if (raw.status !== 0)
    die(`cannot download ${RELEASE_MANIFEST_FILE} of v${version}: ${raw.stderr?.trim()}`);
  return parseReleaseManifest(raw.stdout);
}

/**
 * KOS-350 publish set: installer + manifest.json. Provenance and receipt are
 * never uploaded. `manifestPath` is the merged manifest when the release
 * already had one.
 */
export function publishAssetPaths({
  platform,
  version,
  outputDir,
  manifestPath = path.join(outputDir, RELEASE_MANIFEST_FILE),
}) {
  const files = [path.join(outputDir, installerFileName(platform, version)), manifestPath];
  for (const file of files) {
    if (!existsSync(file)) die(`missing publish artifact: ${file}`);
  }
  return files;
}

// run(cmd, args) → { status, stdout, stderr } — injectable so tests never
// touch git. Default implementation spawns in the desktop directory.
function gitRun(cmd, args) {
  const result = spawnSync(cmd, args, {
    cwd: ROOT,
    encoding: "utf8",
    windowsHide: true,
  });
  if (result.error) throw result.error;
  return { status: result.status ?? 1, stdout: result.stdout ?? "", stderr: result.stderr ?? "" };
}

/**
 * GitHub release body: a header line plus every non-merge commit in
 * `fromCommit..toCommit` (exclusive of the previous release's source commit)
 * as `- <short sha> — <title> — @login`. Fails closed: a git error throws —
 * the release must never go out with no commit list. @login comes from the
 * GitHub commits API (`author.login`); if GitHub has no account for that
 * commit, the notes fall back to the git author name.
 */
// The DMG is not notarized (KOS-349): a browser download is quarantined and
// Gatekeeper blocks it, so the notes lead with the quarantine-free install.
export const MACOS_INSTALL_NOTE =
  "macOS: `curl -fsSL https://raw.githubusercontent.com/makekosmos/cortex/main/desktop/install-macos.sh | bash`";

const LOGIN_RE = /^[A-Za-z0-9-]+(?:\[bot\])?$/;

function defaultGetJson(apiPath) {
  const result = spawnSync("gh", ["api", apiPath], { encoding: "utf8", env: process.env });
  if (result.status !== 0) return null;
  try {
    return JSON.parse(result.stdout);
  } catch {
    return null;
  }
}

/** Map full SHA → GitHub login (or null) by paging the commits API from `head`. */
export function lookupCommitLogins({ repository, shas, head, getJson }) {
  const wanted = new Set(shas);
  const found = {};
  if (!repository || wanted.size === 0) return found;
  const fetchJson = getJson ?? defaultGetJson;
  if (!getJson && !process.env.GH_TOKEN && !process.env.GITHUB_TOKEN) return found;
  for (let page = 1; page <= 20 && Object.keys(found).length < wanted.size; page += 1) {
    const data = fetchJson(`repos/${repository}/commits?sha=${head}&per_page=100&page=${page}`);
    if (!Array.isArray(data) || data.length === 0) break;
    for (const item of data) {
      if (wanted.has(item.sha)) found[item.sha] = item.author?.login ?? null;
    }
    if (data.length < 100) break;
  }
  return found;
}

function formatCommitLine(commit, repository, login) {
  const short = commit.sha.slice(0, 7);
  const shaText = repository
    ? `[${short}](https://github.com/${repository}/commit/${commit.sha})`
    : short;
  const who = login && LOGIN_RE.test(login) ? `@${login}` : commit.author;
  return `- ${shaText} — ${commit.title} — ${who}`;
}

export function buildReleaseNotes({
  version,
  fromCommit,
  toCommit,
  run = gitRun,
  repository,
  getJson,
} = {}) {
  const header = `Mundus ${version} installers + manifest.\n\n${MACOS_INSTALL_NOTE}`;
  const result = run("git", [
    "log",
    "--no-merges",
    "--format=%H%x1f%s%x1f%an",
    `${fromCommit}..${toCommit}`,
  ]);
  if (result.status !== 0)
    die(
      `git log ${fromCommit}..${toCommit} failed (${result.status}): ${result.stderr?.trim() || "unknown git error"}`,
    );
  const commits = result.stdout
    .split("\n")
    .map((line) => line.trim())
    .filter(Boolean)
    .map((line) => {
      const [sha = "", title = "", author = ""] = line.split("\x1f");
      return { sha, title, author: author.trim() };
    });
  const repo = repository || process.env.GITHUB_REPOSITORY;
  const logins = lookupCommitLogins({
    repository: repo,
    shas: commits.map((commit) => commit.sha),
    head: toCommit,
    getJson,
  });
  const body = commits.length
    ? commits.map((commit) => formatCommitLine(commit, repo, logins[commit.sha])).join("\n")
    : "No non-merge commits.";
  return `${header}\n\n${body}`;
}

/**
 * Points the feed at the release just published. The pointer carries the one
 * document and nothing else: its `platforms.*.url` already names the installer
 * in the versioned release, so the updater follows it there instead of
 * downloading a second copy of every build.
 *
 * Run after the versioned upload, on both platforms: the Windows job creates
 * the document and the macOS job merges its entry in, so whichever finishes
 * last leaves the pointer describing the complete release.
 */
function refreshFeedPointer({ repository, version, outputDir, dryRun }) {
  const dir = path.join(outputDir, "feed-pointer");
  mkdirSync(dir, { recursive: true });
  console.log(`[publish-release] feed pointer: ${FEED_POINTER_TAG} -> v${version} (${repository})`);
  if (dryRun) {
    console.log(
      `[publish-release] dry run: would copy v${version} ${RELEASE_MANIFEST_FILE} to ${FEED_POINTER_TAG}`,
    );
    return;
  }
  const download = spawnSync(
    "gh",
    [
      "release",
      "download",
      `v${version}`,
      "--repo",
      repository,
      "--pattern",
      RELEASE_MANIFEST_FILE,
      "--dir",
      dir,
      "--clobber",
    ],
    { cwd: ROOT, stdio: "inherit", windowsHide: true, env: process.env },
  );
  if (download.status !== 0)
    die(`gh release download failed for v${version} ${RELEASE_MANIFEST_FILE}`);
  const manifestPath = path.join(dir, RELEASE_MANIFEST_FILE);
  if (!existsSync(manifestPath)) die(`gh release download produced no ${manifestPath}`);

  const pointer = spawnSync("gh", ["release", "view", FEED_POINTER_TAG, "--repo", repository], {
    cwd: ROOT,
    stdio: "ignore",
    windowsHide: true,
    env: process.env,
  });
  if (pointer.status === 0) {
    ghRelease(
      ["release", "upload", FEED_POINTER_TAG, manifestPath, "--repo", repository, "--clobber"],
      false,
    );
    return;
  }
  ghRelease(
    [
      "release",
      "create",
      FEED_POINTER_TAG,
      manifestPath,
      "--repo",
      repository,
      "--title",
      "Mundus — сборки для обновления",
      "--notes",
      "Указатель ленты обновлений: здесь лежит manifest.json последней сборки Mundus. " +
        "Сама сборка — в релизе с её версией; этот релиз не для скачивания вручную.",
      "--prerelease",
      "--latest=false",
    ],
    false,
  );
}

function ghRelease(args, dryRun) {
  console.log(`[publish-release] plan: gh ${args.join(" ")}`);
  if (dryRun) return;
  const result = spawnSync("gh", args, {
    cwd: ROOT,
    stdio: "inherit",
    windowsHide: true,
    env: process.env,
  });
  if (result.status !== 0) die(`gh ${args[0]} ${args[1]} failed`);
}

export async function main() {
  const dryRun = process.argv.includes("--dry-run");
  const local = process.argv.includes("--local") || process.env.MUNDUS_RELEASE_LOCAL === "1";
  const args = requireArgs(
    process.argv.filter((argument) => argument !== "--dry-run" && argument !== "--local"),
    ["platform", "receipt"],
  );
  const platform = args.platform;
  if (platform !== "win" && platform !== "mac") die(`Unknown platform "${platform}"`);
  if (args["also-bridge-repo"] !== undefined)
    die("--also-bridge-repo was removed: makekosmos/desktop is deleted (KOS-316)");

  const { repo: repository } = releaseTarget(platform);
  const receiptPath = path.resolve(args.receipt);
  const receipt = await readReceipt(receiptPath);
  // --local / MUNDUS_RELEASE_LOCAL: mac nightly builds off plan.sha with a
  // locally bumped pin (dirty tree, detached HEAD). Win release on main
  // never sets this.
  // The clean-tree check already ran before the build; do not repeat it here.
  const preflight = await runReleasePreflight({ platform, local, requireCleanSource: false });
  const { bom, currentCommit: commit, version } = preflight;
  if (!bom) die(`publish requires a BOM for platform ${platform}`);
  assertReceiptMatchesBom(receipt, {
    platform,
    version,
    currentCommit: commit,
    bom,
  });
  const outputDir = path.dirname(receiptPath);
  // manifest.json is the source of truth: its entry must describe this
  // commit's installer, and the BOM it encodes must be the one derived from
  // HEAD.
  const localManifest = verifyLocalReleaseManifest(outputDir, version, platform);
  const entry = localManifest.platforms[platform];
  if (entry.commit !== commit)
    die(`${RELEASE_MANIFEST_FILE} was built from another commit than HEAD`);
  const expected = createReleaseManifest({ bom, installer: entry, releasedAt: entry.released_at });
  if (!manifestBytes(expected).equals(manifestBytes(localManifest)))
    die(`${RELEASE_MANIFEST_FILE} does not match the BOM derived from HEAD`);

  // Provenance / receipt are not part of the published asset set (KOS-349).
  assertExactArtifactSet(receipt, [installerFileName(platform, version), RELEASE_MANIFEST_FILE]);
  await verifyReceiptArtifacts(receipt, outputDir);

  const alreadyExists = dryRun ? false : releaseExists(repository, version);
  if (platform !== MANIFEST_CREATOR_PLATFORM && !alreadyExists && !dryRun)
    die(
      `${platform} publish requires cortex release v${version} to exist first (created by the Windows publish job)`,
    );
  let manifestPath;
  if (alreadyExists) {
    // Merge into the release's manifest so neither platform drops the
    // other's entry; macOS never rewrites the Windows-owned fields.
    const merged = mergeReleaseManifest(
      fetchReleaseManifest(repository, version),
      localManifest,
      platform,
    );
    const mergeDir = path.join(outputDir, "publish-manifest");
    mkdirSync(mergeDir, { recursive: true });
    manifestPath = path.join(mergeDir, RELEASE_MANIFEST_FILE);
    writeFileSync(manifestPath, manifestBytes(merged));
    console.log(
      `[publish-release] merged ${RELEASE_MANIFEST_FILE} platforms: ${Object.keys(merged.platforms).sort().join(", ")}`,
    );
  } else if (dryRun && platform !== MANIFEST_CREATOR_PLATFORM) {
    console.log(
      `[publish-release] dry run: would merge platforms.${platform} into the v${version} ${RELEASE_MANIFEST_FILE}`,
    );
  }
  const files = publishAssetPaths({
    platform,
    version,
    outputDir,
    manifestPath,
  });
  console.log(
    `[publish-release] verified local artifacts; uploading ${files.map((f) => path.basename(f)).join(", ")}`,
  );
  console.log(
    `[publish-release] plan: gh release ${alreadyExists ? "upload" : "create"} v${version} --repo ${repository}`,
  );

  // Release notes are built only on the Windows create path: the body lists
  // every non-merge commit since the previous published release's source
  // commit — the same baseline release-plan.mjs plans against, which on the
  // publish job is still the latest published stable release.
  let releaseNotes = null;
  const trial = isNightlyVersion(version);
  if (platform === MANIFEST_CREATOR_PLATFORM && !alreadyExists) {
    if (dryRun) {
      // Dry-run has no GH_TOKEN: never call `gh` for the baseline.
      console.log(
        `[publish-release] dry run: would generate release notes for v${version} from previous published baseline`,
      );
    } else {
      const baseline = previousReleaseBaseline({ repo: repository });
      releaseNotes = buildReleaseNotes({ version, fromCommit: baseline.commit, toCommit: commit, repository });
    }
  }

  if (dryRun) return;

  if (platform === "mac") {
    // Mac never creates the GitHub release or tag — that is Windows' job —
    // so the two cannot race on refs/tags/vX. The nightly mac job waits for
    // the release (and its manifest.json) to exist, then attaches the DMG and
    // the merged manifest.
    ghRelease(
      ["release", "upload", `v${version}`, ...files, "--repo", repository, "--clobber"],
      false,
    );
  } else if (alreadyExists) {
    // Retry after a partial publish (or a future mac-first create): attach
    // Windows assets without recreating the release.
    ghRelease(
      ["release", "upload", `v${version}`, ...files, "--repo", repository, "--clobber"],
      false,
    );
  } else {
    duplicateRelease(repository, version);
    // A nightly is a trial build: it is never the release a person downloads
    // on purpose, so it is a prerelease and never takes the latest badge. The
    // stable release — a manual run — is the one that does.
    const channelFlags = isNightlyVersion(version)
      ? ["--prerelease", "--latest=false"]
      : ["--latest"];
    ghRelease(
      [
        "release",
        "create",
        `v${version}`,
        ...files,
        "--repo",
        repository,
        "--title",
        `Mundus ${version}`,
        "--notes",
        // A nightly says what it is on the release page itself.
        trial
          ? `Пробная ночная сборка, собранная из \`${commit.slice(0, 12)}\`.\n\n` +
            "Это не стабильный выпуск. Стабильный выпуск выходит отдельно, " +
            `по ручному запуску.\n\n${releaseNotes}`
          : releaseNotes,
        ...channelFlags,
      ],
      false,
    );
  }

  refreshFeedPointer({ repository, version, outputDir, dryRun });

  const verify = spawnSync(
    process.execPath,
    [
      path.join(ROOT, "scripts", "verify-release-channel.mjs"),
      "--platform",
      platform,
      "--version",
      version,
      "--repo",
      repository,
    ],
    { cwd: ROOT, stdio: "inherit", windowsHide: true },
  );
  if (verify.status !== 0) die(`verify-release-channel failed for ${repository} v${version}`);
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  main().catch((error) => {
    console.error(
      `[publish-release] FATAL: ${error instanceof Error ? error.message : String(error)}`,
    );
    process.exitCode = 1;
  });
}
