// Stable product baseline: published vX.Y.Z releases and build-version
// comparison (stable or X.Y.Z-nightly.N). Shared by the planner and the
// installer-smoke upgrade job.

import { RELEASE_MANIFEST_FILE } from "./release-manifest.mjs";

const STABLE_TAG = /^v(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)$/;
const STABLE_VERSION = /^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)$/;

export function parseStableVersion(value) {
  const match = STABLE_VERSION.exec(String(value ?? "").trim());
  if (!match)
    throw new Error(`expected a stable MAJOR.MINOR.PATCH version, got ${JSON.stringify(value)}`);
  return { major: Number(match[1]), minor: Number(match[2]), patch: Number(match[3]) };
}

export function compareStableVersions(a, b) {
  for (const key of ["major", "minor", "patch"]) if (a[key] !== b[key]) return a[key] - b[key];
  return 0;
}

// Optional leading `v`. Nightlies compare as themselves, not as PE FileVersion.
export function parseBuildVersion(value) {
  const raw = String(value ?? "")
    .trim()
    .replace(/^v/, "");
  const match = /^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)(?:-nightly\.(0|[1-9]\d*))?$/.exec(raw);
  if (!match)
    throw new Error(
      `expected a MAJOR.MINOR.PATCH version, optionally -nightly.N, got ${JSON.stringify(value)}`,
    );
  return {
    major: Number(match[1]),
    minor: Number(match[2]),
    patch: Number(match[3]),
    nightly: match[4] === undefined ? null : Number(match[4]),
  };
}

export function compareBuildVersions(a, b) {
  const left = parseBuildVersion(a);
  const right = parseBuildVersion(b);
  for (const key of ["major", "minor", "patch"])
    if (left[key] !== right[key]) return left[key] - right[key];
  // Same X.Y.Z: a stable release is newer than any nightly of that version.
  const leftNightly = left.nightly === null ? Number.POSITIVE_INFINITY : left.nightly;
  const rightNightly = right.nightly === null ? Number.POSITIVE_INFINITY : right.nightly;
  return leftNightly - rightNightly;
}

export function isNewerBuildVersion(a, b) {
  return compareBuildVersions(a, b) > 0;
}

// Newest published (not draft, not prerelease) stable release by semver, not
// date. Skips `dictation-v*` and the rolling `nightly` pointer.
export function publishedStableReleases(releases) {
  const found = [];
  for (const release of releases) {
    if (release.draft || release.prerelease) continue;
    const match = STABLE_TAG.exec(String(release.tag_name ?? ""));
    if (!match) continue;
    const assets = release.assets ?? [];
    found.push({
      tag: release.tag_name,
      version: `${match[1]}.${match[2]}.${match[3]}`,
      manifestAssetId: assets.find((asset) => asset.name === RELEASE_MANIFEST_FILE)?.id,
    });
  }
  found.sort((a, b) =>
    compareStableVersions(parseStableVersion(b.version), parseStableVersion(a.version)),
  );
  return found;
}

export function latestPublishedRelease(releases) {
  return publishedStableReleases(releases)[0] ?? null;
}
