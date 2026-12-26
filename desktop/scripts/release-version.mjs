// The single owner of desktop/release-versions.json on the script side: every
// Node script reads and writes the release version through this module, and a
// contract test fails on any other mention of the file under scripts/ or in
// Rust outside runtime/crates/pe-version-info.
//
// Shape: `{ "win": "x.y.z", "mac": "x.y.z" }`. One product, one version
// (KOS-233): both pins carry the Mundus product version. They are still two
// publish channels. `planRelease` reads only `win`, and a Windows nightly
// mac publish is a separate nightly job that must not gate Windows (KOS-349).
// `release-plan.mjs set` (no `--platform`) moves `mac` with `win` when the
// key is already present, and does not invent it when it is absent. `mac` is
// what the macOS cortex publish ships (KOS-349); 0.5.1 was only the last
// makekosmos/desktop-mac tag before that repo was deleted, not a second product.
// The "win" key is what the nightly workflow, `runtime/crates/pe-version-info`
// (product_version, used by runtime/build.rs and manager/build.rs) and
// older checkouts read by name. Packaged builds inject it as
// MUNDUS_PRODUCT_VERSION via release-build-env.mjs.
//
// Library API:
//   readReleaseVersion({ root, platform = "win" } = {})
//       → "x.y.z" for that channel (semver-validated), or the version the
//         current run carries instead of the pin (`MUNDUS_BUILD_VERSION`)
//   writeReleaseVersion(version, { root, platform = "win" } = {})
//       → updates that one key and preserves the other
//
// `root` is the repository root; it defaults to this checkout's root and
// exists for tests that work on a temp repo.

import { existsSync, readFileSync, writeFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const REPO_ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..", "..");
// The committed pin is a stable release version: `X.Y.Z`.
const STABLE_VERSION = /^\d+\.\d+\.\d+$/;
// A build may carry its own version instead of the pin. A nightly numbers
// itself `X.Y.Z-nightly.N` beside the next stable version and never writes the
// pin, so the pipeline has to accept both shapes wherever it reads a version.
const BUILD_VERSION = /^\d+\.\d+\.\d+(?:-nightly\.(?:0|[1-9]\d*))?$/;

// Key order is contractual for diffs: win, then mac.
export const RELEASE_PLATFORMS = ["win", "mac"];

function versionsPath(root) {
  return path.join(root ?? REPO_ROOT, "desktop", "release-versions.json");
}

// The file is machine-written, so surrounding whitespace is rejected rather
// than trimmed — a tag or installer name must never carry it silently.
function assertStableVersion(version, context) {
  if (
    Object.prototype.toString.call(version) !== "[object String]" ||
    !STABLE_VERSION.test(version)
  )
    throw new Error(
      `${context} must be a MAJOR.MINOR.PATCH version, got ${JSON.stringify(version)}`,
    );
  return version;
}

function assertBuildVersion(version, context) {
  if (Object.prototype.toString.call(version) !== "[object String]" || !BUILD_VERSION.test(version))
    throw new Error(
      `${context} must be a MAJOR.MINOR.PATCH version, optionally -nightly.N, got ${JSON.stringify(version)}`,
    );
  return version;
}

/** True when this version is a nightly build (`X.Y.Z-nightly.N`). */
export function isNightlyVersion(version) {
  return String(version ?? "").includes("-nightly.");
}

function assertPlatform(platform) {
  if (!RELEASE_PLATFORMS.includes(platform))
    throw new Error(`Unknown platform "${platform ?? ""}"`);
  return platform;
}

function readParsed(file) {
  let parsed;
  try {
    parsed = JSON.parse(readFileSync(file, "utf8"));
  } catch (error) {
    throw new Error(`cannot read ${file}: ${error.message}`);
  }
  // JSON.parse accepts arrays and null; only a plain object is a version map.
  if (Object.prototype.toString.call(parsed) !== "[object Object]")
    throw new Error(`cannot read ${file}: expected an object`);
  return parsed;
}

/** True when the pin file already has this channel. Does not invent a key. */
export function releasePlatformPresent({ root, platform }) {
  assertPlatform(platform);
  const file = versionsPath(root);
  if (!existsSync(file)) return false;
  return Object.hasOwn(readParsed(file), platform);
}

/** Read one channel from desktop/release-versions.json. Defaults to win. */
export function readReleaseVersion({ root, platform = "win" } = {}) {
  assertPlatform(platform);
  // A run that plans its own version overrides the pin for every reader of
  // this module (BOM, receipt, manifest, NSIS, pe-version-info):
  // `MUNDUS_BUILD_VERSION`. The installer smoke uses it to build strictly
  // newer than the latest published release without committing a bump
  // (KOS-322); a nightly uses it to carry `X.Y.Z-nightly.N` without writing
  // the pin at all. Nothing ever writes this value to the file, so it cannot
  // leak into the committed product version.
  const build = process.env.MUNDUS_BUILD_VERSION;
  if (build !== undefined) return assertBuildVersion(build, "MUNDUS_BUILD_VERSION");
  const file = versionsPath(root);
  const parsed = readParsed(file);
  return assertStableVersion(parsed[platform], `release-versions.json ${platform}`);
}

/**
 * Version for a release channel that carries no committed pin of its own —
 * the linux headless server (KOS-233: the server carries the product
 * version, so the pin file gains no linux key and `planRelease` never
 * writes one). Resolution order: `MUNDUS_BUILD_VERSION` (the release job
 * env — the same override every other reader of this module honors), then
 * the platform's key IF one is already present in the pin file (never
 * invented here). Returns null when neither exists; the caller fails closed
 * with its own message. Unlike readReleaseVersion this accepts any platform
 * name and never throws on an absent key.
 */
export function readUnpinnedChannelVersion({ root, platform } = {}) {
  const build = process.env.MUNDUS_BUILD_VERSION;
  if (build !== undefined) return assertBuildVersion(build, "MUNDUS_BUILD_VERSION");
  const file = versionsPath(root);
  if (!existsSync(file)) return null;
  const parsed = readParsed(file);
  if (!Object.hasOwn(parsed, platform)) return null;
  return assertStableVersion(parsed[platform], `release-versions.json ${platform}`);
}

/**
 * Update one channel. A missing file gains only that key — a Windows write
 * must not invent a mac version. An existing sibling key is preserved as-is
 * after validation, so the nightly win bump cannot drop or rewrite mac.
 */
export function writeReleaseVersion(version, { root, platform = "win" } = {}) {
  assertPlatform(platform);
  assertStableVersion(version, "release version");
  const file = versionsPath(root);
  const parsed = existsSync(file) ? readParsed(file) : {};
  for (const key of Object.keys(parsed)) {
    if (!RELEASE_PLATFORMS.includes(key))
      throw new Error(`release-versions.json has unknown key ${JSON.stringify(key)}`);
    if (key !== platform) assertStableVersion(parsed[key], `release-versions.json ${key}`);
  }
  parsed[platform] = version;
  const ordered = {};
  for (const key of RELEASE_PLATFORMS) {
    if (Object.hasOwn(parsed, key)) ordered[key] = parsed[key];
  }
  writeFileSync(file, JSON.stringify(ordered, null, 2) + "\n", "utf8");
}
