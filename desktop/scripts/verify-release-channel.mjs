#!/usr/bin/env node
// Verifies that a published GitHub release's manifest.json (KOS-350) is
// consistent with the actual uploaded installer for one platform, and that the
// updater's feed resolves to it.
//
// The feed is the rolling pointer release (`FEED_POINTER_TAG`, the address
// `runtime/src/updater/feed.rs` `DEFAULT_FEED_BASE` reads), never
// `releases/latest`: a component release took the latest badge once and left
// the product without a document. A stable release must additionally *be*
// Latest. A nightly must not own that badge, and is checked for that — but
// a missing Latest (no stable release yet) is a pass: a nightly never
// publishes to that feed, so the check must not wait for Latest to appear.
//
// Background: the updater verifies the sha512 from the feed against the
// downloaded installer before applying the update. If the release was
// published in multiple non-atomic passes (e.g. the installer was re-uploaded
// without regenerating the feed), the checksums desync and every client gets
// "sha512 checksum mismatch" — auto-update is dead for that release. This
// happened on v0.5.3 (installer from build B, feed from build A).
//
// Usage:
//   node scripts/verify-release-channel.mjs                  # win, version from the pinned release version
//   node scripts/verify-release-channel.mjs 0.5.3            # win, explicit version (positional, backward-compat)
//   node scripts/verify-release-channel.mjs --platform win
//   node scripts/verify-release-channel.mjs --platform mac   # cortex / platforms.mac
//   node scripts/verify-release-channel.mjs --platform linux # cortex / platforms.linux
//   node scripts/verify-release-channel.mjs --version 0.5.3
//   node scripts/verify-release-channel.mjs --repo owner/name   # bridge-run override
//
// Version resolution order:
//   1. --version flag
//   2. positional argument (backward-compat)
//   3. readReleaseVersion (MUNDUS_BUILD_VERSION, else the committed pin)
//   linux has no committed pin (KOS-233): it resolves from MUNDUS_BUILD_VERSION
//   (the publish job exports it) or a linux pin key if one ever appears.
//
// Repo and manifest come from release-repos.mjs (win → makekosmos/cortex
// platforms.win, mac → platforms.mac). --repo overrides the repo.
// Omitting --platform stays on win, which is what publish-release.mjs calls.
//
// Exit codes:
//   0  — all checks PASS
//   1  — one or more checks FAIL
//
// Retry behaviour (for post-publish use):
//   manifest.json is polled until it carries this platform's entry and the
//   expected version, up to MANIFEST_READY_DEADLINE_MS
//   (verify-manifest-retry.mjs, cache-busted): a CDN edge can serve a
//   pre-merge copy for minutes after the other platform's upload — a stale
//   manifest used to die() instantly (KOS-377). A real mismatch still
//   fails, just after the bound.

import { createHash } from "node:crypto";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { parseReleaseManifest } from "./release-manifest.mjs";
import { platformManifestFile, releaseTagForVersion } from "./nightly-plan.mjs";
import {
  isNightlyVersion,
  readReleaseVersion,
  readUnpinnedChannelVersion,
} from "./release-version.mjs";
import { resolveVerifyTarget } from "./verify-release-target.mjs";
import { fetchManifestUntilReady } from "./verify-manifest-retry.mjs";

const __filename = fileURLToPath(import.meta.url);

// ─── Configuration ────────────────────────────────────────────────────────────

const LOG_PREFIX = "[verify:channel]";
/// The rolling release the updater's feed reads. Keep in step with
/// `desktop/scripts/publish-release.mjs` (which refreshes it) and
/// `runtime/src/updater/feed.rs` (`DEFAULT_FEED_BASE`).
const FEED_POINTER_TAG = "nightly";

// ─── Helpers ──────────────────────────────────────────────────────────────────

function log(...args) {
  console.log(LOG_PREFIX, ...args);
}

function warn(...args) {
  console.warn(LOG_PREFIX, "⚠ ", ...args);
}

function die(msg) {
  console.error(LOG_PREFIX, "FATAL:", msg);
  process.exit(1);
}

// ─── Download & hash ──────────────────────────────────────────────────────────

/**
 * Downloads a URL and computes its SHA-512 (base64) and byte length by
 * streaming the response body through a crypto.createHash.
 * Avoids holding the full ~120MB in memory at once.
 */
async function downloadAndHash(url) {
  const res = await fetch(url);
  if (!res.ok) {
    throw new Error(`HTTP ${res.status} ${res.statusText} — ${url}`);
  }

  const hash = createHash("sha512");
  let byteLength = 0;

  // Node 18+ fetch returns a Web Streams ReadableStream on .body
  const reader = res.body.getReader();
  while (true) {
    const { done, value } = await reader.read();
    if (done) break;
    hash.update(value);
    byteLength += value.byteLength;
  }

  return {
    sha512: hash.digest("base64"),
    size: byteLength,
  };
}

// A nightly must not own GitHub's Latest badge. A 404 (no stable release
// yet) is a pass — the nightly did not take the badge. Passing the nightly
// version into fetchManifestUntilReady would poll until Latest became that
// nightly, which is the opposite of this check.
export function assessLatestBadge(version, latest) {
  const nightly = isNightlyVersion(version);
  if (nightly) {
    if (latest?.absent) {
      return {
        pass: true,
        message: "latest is absent; this nightly did not take the badge",
      };
    }
    if (!latest?.ok) {
      return { pass: false, message: latest?.error ?? "failed to read latest" };
    }
    if (latest.version === version) {
      return {
        pass: false,
        message: `nightly v${version} took the latest badge from the product release`,
      };
    }
    return {
      pass: true,
      message: `latest still resolves to ${latest.version}, not this nightly`,
    };
  }
  if (latest?.absent || !latest?.ok) {
    return { pass: false, message: latest?.error ?? "latest is absent" };
  }
  return { pass: true, message: `latest manifest resolves to ${latest.version}` };
}

export async function readLatestBadge(url, { fetchImpl = fetch } = {}) {
  const res = await fetchImpl(url);
  if (res.status === 404) return { ok: false, absent: true };
  if (!res.ok) {
    const statusText = res.statusText ?? "";
    return {
      ok: false,
      error: `HTTP ${res.status} ${statusText} — ${url}`.trim(),
    };
  }
  try {
    const manifest = parseReleaseManifest(await res.text());
    return { ok: true, version: manifest.version, manifest };
  } catch (error) {
    return { ok: false, error: error instanceof Error ? error.message : String(error) };
  }
}

// Version for a verify-release-channel run. The pin and MUNDUS_BUILD_VERSION
// are owned by release-version.mjs, the same source the rest of the release
// pipeline uses. The linux server channel carries no committed pin (KOS-233:
// it rides the product version), so it resolves from MUNDUS_BUILD_VERSION —
// which the publish job exports — or a linux pin key if one ever appears,
// and fails closed with a clear message when neither exists.
export function resolveChannelVersion({ version, platform, root } = {}) {
  if (version) return version;
  if (platform === "linux") {
    let resolved = null;
    try {
      resolved = readUnpinnedChannelVersion({ platform, root });
    } catch (error) {
      const detail = error instanceof Error ? error.message : String(error);
      throw new Error(
        `Cannot determine version — pass --version <v> or fix the build version env (${detail})`,
      );
    }
    if (resolved !== null) return resolved;
    throw new Error(
      "Cannot determine version for linux — pass --version <v>, set MUNDUS_BUILD_VERSION, or add a linux entry to the release version pin",
    );
  }
  try {
    return readReleaseVersion({ platform, root });
  } catch (error) {
    const detail = error instanceof Error ? error.message : String(error);
    throw new Error(
      `Cannot determine version — pass --version <v> or bump the ${platform} release version (${detail})`,
    );
  }
}

// ─── Main verification logic ──────────────────────────────────────────────────

async function main() {
  let request;
  try {
    request = resolveVerifyTarget(process.argv);
  } catch (error) {
    die(error instanceof Error ? error.message : String(error));
  }
  const { platform, manifestFile } = request;
  const ownerRepo = request.repo;

  // ── 2. Determine version & publish config ────────────────────────────────
  let version;
  try {
    version = resolveChannelVersion({ version: request.version, platform });
  } catch (error) {
    die(error instanceof Error ? error.message : String(error));
  }

  const nightly = isNightlyVersion(version);
  const tag = releaseTagForVersion(version);
  const primaryManifestFile = nightly ? platformManifestFile(platform) : manifestFile;
  log(`Platform:     ${platform}`);
  log(`Verifying release ${tag} (${version}) on ${ownerRepo}`);
  log(`Manifest:     ${primaryManifestFile}`);
  log("");

  // ── 3. Download manifest (with retry for post-publish propagation lag)
  // KOS-350: manifest.json is the source of truth. Nightly builds verify the
  // per-platform manifest on the static rolling `nightly` release.
  const assetBaseUrl = `https://github.com/${ownerRepo}/releases/download/${tag}`;
  const manifestUrl = `${assetBaseUrl}/${primaryManifestFile}`;
  log(`Fetching ${manifestUrl} (retries until the ${platform} entry appears)...`);
  let manifest;
  try {
    manifest = (
      await fetchManifestUntilReady({
        url: manifestUrl,
        platform,
        version,
        log: (msg) => log(msg),
      })
    ).manifest;
  } catch (err) {
    die(
      `Failed to read ${primaryManifestFile} for ${tag}: ${err.message}\n\n` +
        `Fix: ensure the release ${tag} exists on ${ownerRepo} and ${primaryManifestFile} was published.`,
    );
  }

  // ── 4. Check version + platform entry ─────────────────────────────────────
  let anyHardFail = false;
  if (manifest.version !== version) {
    console.error(
      `${LOG_PREFIX} FAIL  version mismatch: ${manifestFile} says "${manifest.version}", expected "${version}"`,
    );
    anyHardFail = true;
  } else {
    log(`PASS  ${manifestFile} version matches: ${version}`);
  }
  log(`${manifestFile} platforms: ${Object.keys(manifest.platforms).sort().join(", ")}`);
  const entry = manifest.platforms[platform];
  if (!entry) die(`${manifestFile} has no ${platform} entry — cannot verify anything.`);
  if (manifest.source.repository !== ownerRepo)
    warn(
      `${manifestFile} source.repository is ${manifest.source.repository}, verifying ${ownerRepo}`,
    );
  log("");

  // ── 6. Installer bytes vs manifest entry ──────────────────────────────────
  const results = [];
  {
    const assetName = entry.file;
    const assetUrl = `${assetBaseUrl}/${assetName}`;
    log(`--- Checking: ${assetName} ---`);
    let actual;
    try {
      log(`  Downloading and hashing ${assetUrl}...`);
      actual = await downloadAndHash(assetUrl);
    } catch (err) {
      console.error(`${LOG_PREFIX} FAIL  ${assetName}: download failed — ${err.message}`);
      anyHardFail = true;
      results.push({ name: assetName, pass: false });
    }
    if (actual) {
      const issues = [];
      if (actual.sha512 !== entry.sha512)
        issues.push(
          `sha512 MISMATCH:\n      ${manifestFile}: ${entry.sha512}\n      actual:     ${actual.sha512}`,
        );
      if (actual.size !== entry.size)
        issues.push(
          `size MISMATCH:\n      ${manifestFile}: ${entry.size} bytes\n      actual:     ${actual.size} bytes`,
        );
      if (issues.length > 0) {
        anyHardFail = true;
        for (const issue of issues) console.error(`${LOG_PREFIX} FAIL  ${assetName}: ${issue}`);
      } else {
        log(`  PASS  sha512 ✓  size ${actual.size} bytes ✓`);
      }
      results.push({ name: assetName, pass: issues.length === 0 });
    }
  }

  // ── 7b. The updater's feed: …/releases/download/<pointer>/manifest.json ───
  const feedUrl = `https://github.com/${ownerRepo}/releases/download/${FEED_POINTER_TAG}/${manifestFile}`;
  log(`--- Checking feed ${feedUrl} ---`);
  try {
    const feed = (
      await fetchManifestUntilReady({
        url: feedUrl,
        platform,
        version,
        log: (msg) => log(msg),
      })
    ).manifest;
    if (feed.version === version) log(`  PASS  feed resolves to ${version}`);
    else warn(`feed resolves to ${feed.version}, not ${version}`);
    results.push({ name: `${FEED_POINTER_TAG}/${manifestFile}`, pass: true });
  } catch (err) {
    console.error(`${LOG_PREFIX} FAIL  feed ${manifestFile}: ${err.message}`);
    results.push({ name: `${FEED_POINTER_TAG}/${manifestFile}`, pass: false });
    anyHardFail = true;
  }

  // ── 7c. Latest: a stable release must own the badge, a nightly must not ───
  const latestUrl = `https://github.com/${ownerRepo}/releases/latest/download/${manifestFile}`;
  if (isNightlyVersion(version)) {
    log(`--- Checking latest ${latestUrl} (a nightly must not be Latest) ---`);
    const latest = await readLatestBadge(latestUrl);
    const check = assessLatestBadge(version, latest);
    if (check.pass) log(`  PASS  ${check.message}`);
    else {
      console.error(`${LOG_PREFIX} FAIL  latest ${manifestFile}: ${check.message}`);
      anyHardFail = true;
    }
    results.push({ name: `latest/${manifestFile}`, pass: check.pass });
  } else {
    log(`--- Checking latest ${latestUrl} ---`);
    try {
      const latest = (
        await fetchManifestUntilReady({
          url: latestUrl,
          platform,
          version,
          log: (msg) => log(msg),
        })
      ).manifest;
      if (latest.version === version) log(`  PASS  latest manifest resolves to ${version}`);
      else warn(`latest manifest resolves to ${latest.version}, not ${version} (older release?)`);
      results.push({ name: `latest/${manifestFile}`, pass: true });
    } catch (err) {
      console.error(`${LOG_PREFIX} FAIL  latest ${manifestFile}: ${err.message}`);
      results.push({ name: `latest/${manifestFile}`, pass: false });
      anyHardFail = true;
    }
  }

  // ── 9. Summary ────────────────────────────────────────────────────────────
  log("");
  log("════════════════════════════════════════");
  log(`Release: ${ownerRepo} ${tag}`);
  log("Results:");
  for (const r of results) {
    const status = r.pass ? "PASS" : "FAIL";
    log(`  ${status}  ${r.name}`);
  }

  if (anyHardFail) {
    log("════════════════════════════════════════");
    console.error(`${LOG_PREFIX} OVERALL: FAIL`);
    console.error("");
    console.error(`${LOG_PREFIX} HOW TO FIX:`);
    console.error(
      `${LOG_PREFIX}   The only safe fix is to publish a fresh version with a single atomic run.`,
    );
    console.error(`${LOG_PREFIX}   1. NEVER re-upload individual assets to an existing release.`);
    console.error(
      `${LOG_PREFIX}   2. Bump a new patch version (e.g. ${version} → ${bumpPatch(version)}).`,
    );
    if (platform === "win") {
      console.error(`${LOG_PREFIX}   3. Run one clean build+publish:  pnpm run build`);
      console.error(
        `${LOG_PREFIX}      (which ends with: node scripts/build-desktop.mjs --platform win)`,
      );
      console.error(
        `${LOG_PREFIX}   4. That produces an atomic set: installer + ${manifestFile} from the same build.`,
      );
    } else if (platform === "linux") {
      console.error(
        `${LOG_PREFIX}   3. Re-run the Linux server publish for ${tag}: it re-merges platforms.linux into ${manifestFile} and re-uploads its artifacts.`,
      );
      console.error(
        `${LOG_PREFIX}      The Windows installer build does not produce this channel.`,
      );
    } else {
      console.error(
        `${LOG_PREFIX}   3. Re-run the macOS publish for ${tag}: it re-merges platforms.mac into ${manifestFile} and re-uploads its artifacts.`,
      );
      console.error(
        `${LOG_PREFIX}      The Windows installer build does not produce this channel.`,
      );
    }
    console.error(
      `${LOG_PREFIX}   Alternatively: delete ALL assets from the broken release, then re-run the build.`,
    );
    process.exit(1);
  } else {
    log("════════════════════════════════════════");
    log(`OVERALL: PASS — all assets consistent with ${manifestFile}`);
    process.exit(0);
  }
}

function bumpPatch(version) {
  const parts = String(version).split(".");
  if (parts.length !== 3) return `${version}-fixed`;
  return `${parts[0]}.${parts[1]}.${parseInt(parts[2], 10) + 1}`;
}

const isMain = process.argv[1] && path.resolve(process.argv[1]) === path.resolve(__filename);
if (isMain) {
  main().catch((e) => {
    console.error(`${LOG_PREFIX} Unhandled error:`, e?.stack ?? String(e));
    process.exit(1);
  });
}
