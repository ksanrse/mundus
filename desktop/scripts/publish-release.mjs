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
import {
  fetchNightlyState,
  mergeNightlyState,
  NIGHTLY_STATE_FILE,
  platformManifestFile,
} from "./nightly-plan.mjs";
import { buildReleaseNotes } from "./release-notes.mjs";
import { serverTarballStem } from "./build-server-tarball.mjs";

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

function runGh(cmd, args) {
  const result = spawnSync(cmd, args, {
    cwd: ROOT,
    encoding: "utf8",
    stdio: ["ignore", "pipe", "pipe"],
    windowsHide: true,
    env: process.env,
  });
  if (result.error) throw result.error;
  return result;
}

/** True when gh release view succeeds for `tag`. */
export function releaseTagExists(repository, tag, run = spawnSync) {
  const result = run("gh", ["release", "view", tag, "--repo", repository], {
    cwd: ROOT,
    encoding: "utf8",
    stdio: ["ignore", "pipe", "pipe"],
    windowsHide: true,
    env: process.env,
  });
  if (result.error) throw result.error;
  return result.status === 0;
}

/** True when gh release view succeeds for v${version}. */
export function releaseExists(repository, version, run = spawnSync) {
  return releaseTagExists(repository, `v${version}`, run);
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
  if (platform === "mac") return dmgName(version);
  if (platform === "linux") return `${serverTarballStem(version)}.tar.gz`;
  return installerName(version);
}

/**
 * manifest.json already attached to release `tag`, or null when the
 * release has none yet. Fails closed on any gh/API error.
 */
export function fetchReleaseManifestByTag(repository, tag, run = spawnSync) {
  const options = {
    cwd: ROOT,
    encoding: "utf8",
    stdio: ["ignore", "pipe", "pipe"],
    windowsHide: true,
    env: process.env,
  };
  const view = run("gh", ["api", `repos/${repository}/releases/tags/${tag}`], options);
  if (view.error) throw view.error;
  if (view.status !== 0)
    die(`cannot read release ${tag} assets: ${view.stderr?.trim() || "gh api failed"}`);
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
    die(`cannot download ${RELEASE_MANIFEST_FILE} of ${tag}: ${raw.stderr?.trim()}`);
  return parseReleaseManifest(raw.stdout);
}

/**
 * manifest.json already attached to release v<version>, or null when the
 * release has none yet. Fails closed on any gh/API error.
 */
export function fetchReleaseManifest(repository, version, run = spawnSync) {
  return fetchReleaseManifestByTag(repository, `v${version}`, run);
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
function refreshFeedPointer({ repository, version, platform, localManifest, outputDir, dryRun }) {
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
  const platformManifestPath = path.join(dir, platformManifestFile(platform));
  writeFileSync(platformManifestPath, manifestBytes(localManifest));
  const pointerFiles = [manifestPath, platformManifestPath];

  const pointer = spawnSync("gh", ["release", "view", FEED_POINTER_TAG, "--repo", repository], {
    cwd: ROOT,
    stdio: "ignore",
    windowsHide: true,
    env: process.env,
  });
  if (pointer.status === 0) {
    ghRelease(
      ["release", "upload", FEED_POINTER_TAG, ...pointerFiles, "--repo", repository, "--clobber"],
      false,
    );
    return;
  }
  ghRelease(
    [
      "release",
      "create",
      FEED_POINTER_TAG,
      ...pointerFiles,
      "--repo",
      repository,
      "--title",
      "Mundus — сборки для обновления",
      "--notes",
      "Скользящий релиз ночных сборок и указатель ленты обновлений Mundus.",
      "--prerelease",
      "--latest=false",
    ],
    false,
  );
}

function publishRollingNightly({
  repository,
  platform,
  version,
  commit,
  localManifest,
  outputDir,
  dryRun,
}) {
  const installerPath = path.join(outputDir, installerFileName(platform, version));
  if (!existsSync(installerPath)) die(`missing publish artifact: ${installerPath}`);
  const alreadyExists = dryRun ? false : releaseTagExists(repository, FEED_POINTER_TAG);
  const stageDir = path.join(outputDir, "publish-nightly");
  mkdirSync(stageDir, { recursive: true });
  const platformManifestPath = path.join(stageDir, platformManifestFile(platform));
  writeFileSync(platformManifestPath, manifestBytes(localManifest));

  const remoteManifest = alreadyExists
    ? fetchReleaseManifestByTag(repository, FEED_POINTER_TAG)
    : null;
  const merged = mergeReleaseManifest(remoteManifest, localManifest, platform);
  const manifestPath = path.join(stageDir, RELEASE_MANIFEST_FILE);
  writeFileSync(manifestPath, manifestBytes(merged));

  const prevState = alreadyExists ? fetchNightlyState(runGh, repository) : null;
  const { state, staleAssets } = mergeNightlyState(prevState, {
    version,
    platform,
    sha: commit,
    assets: [path.basename(installerPath)],
  });
  const statePath = path.join(stageDir, NIGHTLY_STATE_FILE);
  writeFileSync(statePath, `${JSON.stringify(state, null, 2)}\n`);

  const files = [installerPath, platformManifestPath, manifestPath, statePath];
  console.log(
    `[publish-release] verified local nightly artifacts; uploading ${files.map((f) => path.basename(f)).join(", ")} to ${FEED_POINTER_TAG}`,
  );
  if (dryRun) return;

  if (alreadyExists) {
    ghRelease(
      ["release", "upload", FEED_POINTER_TAG, ...files, "--repo", repository, "--clobber"],
      false,
    );
  } else {
    ghRelease(
      [
        "release",
        "create",
        FEED_POINTER_TAG,
        ...files,
        "--repo",
        repository,
        "--title",
        "Mundus Nightly",
        "--notes",
        `Rolling nightly build (\`${version}\`, commit \`${commit.slice(0, 12)}\`).\n\n` +
          "This single prerelease updates in place only for platforms with changes. " +
          "Stable releases are published separately as vX.Y.Z.",
        "--prerelease",
        "--latest=false",
      ],
      false,
    );
  }

  for (const stale of staleAssets) {
    const del = runGh("gh", [
      "release",
      "delete-asset",
      FEED_POINTER_TAG,
      stale,
      "--repo",
      repository,
      "--yes",
    ]);
    if (del.status === 0) {
      console.log(`[publish-release] removed superseded nightly asset: ${stale}`);
    }
  }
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
  if (platform !== "win" && platform !== "mac" && platform !== "linux")
    die(`Unknown platform "${platform}"`);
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

  if (isNightlyVersion(version)) {
    publishRollingNightly({
      repository,
      platform,
      version,
      commit,
      localManifest,
      outputDir,
      dryRun,
    });
    if (dryRun) return;
  } else {
    const alreadyExists = dryRun ? false : releaseExists(repository, version);
    if (platform !== MANIFEST_CREATOR_PLATFORM && !alreadyExists && !dryRun)
      die(
        `${platform} publish requires cortex release v${version} to exist first (created by the Windows publish job)`,
      );
    let manifestPath;
    if (alreadyExists) {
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
    const files = publishAssetPaths({ platform, version, outputDir, manifestPath });
    console.log(
      `[publish-release] verified local artifacts; uploading ${files.map((f) => path.basename(f)).join(", ")}`,
    );
    console.log(
      `[publish-release] plan: gh release ${alreadyExists ? "upload" : "create"} v${version} --repo ${repository}`,
    );

    let releaseNotes = null;
    if (platform === MANIFEST_CREATOR_PLATFORM && !alreadyExists) {
      if (dryRun) {
        console.log(
          `[publish-release] dry run: would generate release notes for v${version} from previous published baseline`,
        );
      } else {
        const baseline = previousReleaseBaseline({ repo: repository });
        releaseNotes = buildReleaseNotes({
          version,
          fromCommit: baseline.commit,
          toCommit: commit,
          repository,
        });
      }
    }

    if (dryRun) return;

    if (platform === "mac" || platform === "linux" || alreadyExists) {
      ghRelease(
        ["release", "upload", `v${version}`, ...files, "--repo", repository, "--clobber"],
        false,
      );
    } else {
      duplicateRelease(repository, version);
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
          releaseNotes,
          "--latest",
        ],
        false,
      );
    }

    refreshFeedPointer({ repository, version, platform, localManifest, outputDir, dryRun });
  }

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
