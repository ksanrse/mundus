// Smart static nightly planner and rolling-state helpers for Mundus.
//
// Keeps one rolling `nightly` GitHub Release instead of creating a new
// `vX.Y.Z-nightly.N` tag/release on every build, and selects only the
// platforms whose shipped inputs changed since that platform's last nightly.

import { isNightlyVersion } from "./release-version.mjs";

export const NIGHTLY_RELEASE_TAG = "nightly";
export const NIGHTLY_STATE_FILE = "nightly-state.json";
export const NIGHTLY_PLATFORMS = ["win", "mac", "linux"];

const NIGHTLY_VERSION_RE =
  /^((?:0|[1-9]\d*)\.(?:0|[1-9]\d*)\.(?:0|[1-9]\d*))-nightly\.(0|[1-9]\d*)$/;

const NON_SHIPPED_PREFIXES = [
  "docs/",
  "changelog/",
  ".vscode/",
  ".claude/",
  "scripts/own-runner/",
  "scripts/check-",
];

const NON_SHIPPED_FILES = new Set([
  ".gitignore",
  ".gitattributes",
  "AGENTS.md",
  "CLAUDE.md",
  "README.md",
  "CHANGELOG.md",
  "CHANGELOG.ru.md",
  "hk.pkl",
  ".github/workflows/ci.yml",
  ".github/workflows/installer-smoke.yml",
]);

export function platformManifestFile(platform) {
  if (!NIGHTLY_PLATFORMS.includes(platform)) {
    throw new Error(`Unknown nightly platform "${platform}"`);
  }
  return `manifest-${platform}.json`;
}

export function releaseTagForVersion(version) {
  return isNightlyVersion(version) ? NIGHTLY_RELEASE_TAG : `v${version}`;
}

export function parseRequestedPlatforms(requested = "auto") {
  const value = String(requested || "auto")
    .trim()
    .toLowerCase();
  if (value === "auto") return "auto";
  if (value === "all") return [...NIGHTLY_PLATFORMS];
  const parts = value
    .split(",")
    .map((part) => part.trim())
    .filter(Boolean);
  if (parts.length === 0) return "auto";
  for (const part of parts) {
    if (!NIGHTLY_PLATFORMS.includes(part)) {
      throw new Error(
        `unknown --platforms value ${JSON.stringify(requested)} — expected auto, all, win, mac, or linux`,
      );
    }
  }
  return NIGHTLY_PLATFORMS.filter((platform) => parts.includes(platform));
}

export function classifyMundusFile(filePath) {
  const normalized = String(filePath).replace(/\\/g, "/").replace(/^\.\//, "");
  if (!normalized) return [];
  if (NON_SHIPPED_FILES.has(normalized)) return [];
  if (NON_SHIPPED_PREFIXES.some((prefix) => normalized.startsWith(prefix))) return [];
  if (normalized.endsWith(".md")) return [];
  if (
    normalized.includes(".test.") ||
    normalized.endsWith("_tests.rs") ||
    normalized.includes("/tests/")
  ) {
    return [];
  }

  // Windows-only installer, packaging, and OS-specific code.
  if (
    normalized.startsWith("desktop/build/") ||
    normalized.startsWith("desktop/install-windows") ||
    normalized.startsWith("desktop/scripts/ensure-nsis") ||
    normalized.startsWith("desktop/scripts/defender-gate") ||
    normalized.startsWith("desktop/scripts/stamp-exe") ||
    normalized.startsWith("desktop/scripts/build-server-zip-windows") ||
    normalized.endsWith(".nsi") ||
    normalized.endsWith(".ps1") ||
    /\/windows(?:\/|_|\.)/.test(normalized)
  ) {
    return ["win"];
  }

  // macOS-only DMG packaging, Swift helpers, and OS-specific code.
  if (
    normalized.startsWith("desktop/scripts/package-macos") ||
    normalized.startsWith("desktop/scripts/macos-") ||
    normalized.includes("macos-dmg") ||
    normalized.endsWith(".swift") ||
    /\/macos(?:\/|_|\.)/.test(normalized)
  ) {
    return ["mac"];
  }

  // Linux-server-only packaging and install scripts.
  if (
    normalized.startsWith("desktop/install-linux") ||
    normalized.startsWith("desktop/scripts/build-server-tarball")
  ) {
    return ["linux"];
  }

  // Desktop Manager & icons ship only on Windows and macOS (not headless Linux server).
  if (
    normalized.startsWith("manager/") ||
    normalized.startsWith("assets/app-icon/") ||
    normalized.startsWith("desktop/scripts/build-desktop")
  ) {
    return ["win", "mac"];
  }

  // Shared core, runtime, connectors, manifests, toolchains, and release workflow: fail-open.
  return [...NIGHTLY_PLATFORMS];
}

export function selectNightlyPlatforms({
  requested = "auto",
  state = null,
  fallbackCommit,
  head,
  changedFilesSince,
}) {
  const parsed = parseRequestedPlatforms(requested);
  if (parsed !== "auto") return parsed;

  const cache = new Map();
  const filesFor = (base) => {
    if (!cache.has(base)) {
      cache.set(base, base === head ? [] : changedFilesSince(base, head));
    }
    return cache.get(base);
  };

  const selected = [];
  for (const platform of NIGHTLY_PLATFORMS) {
    const platformSha = state?.platforms?.[platform]?.sha;
    const base =
      typeof platformSha === "string" && /^[0-9a-f]{40}$/.test(platformSha)
        ? platformSha
        : fallbackCommit;
    if (!base || base === head) continue;
    const files = filesFor(base);
    if (files.some((file) => classifyMundusFile(file).includes(platform))) {
      selected.push(platform);
    }
  }
  return selected;
}

export function nextNightlyNumber(base, state, tags = []) {
  let highest = 0;
  for (const tag of tags) {
    const cleaned = String(tag).trim().replace(/^v/, "");
    const match = NIGHTLY_VERSION_RE.exec(cleaned);
    if (match && match[1] === base) highest = Math.max(highest, Number(match[2]));
  }
  if (state && state.base === base && Number.isSafeInteger(state.number) && state.number > 0) {
    highest = Math.max(highest, state.number);
  }
  return `${base}-nightly.${highest + 1}`;
}

export function parseNightlyNumber(version) {
  const match = NIGHTLY_VERSION_RE.exec(String(version).trim());
  if (!match) return null;
  return { base: match[1], number: Number(match[2]) };
}

export function fetchNightlyState(run, repo) {
  const view = run("gh", ["api", `repos/${repo}/releases/tags/${NIGHTLY_RELEASE_TAG}`]);
  if (view.status !== 0) return null;
  let release;
  try {
    release = JSON.parse(view.stdout);
  } catch {
    return null;
  }
  const asset = (release.assets ?? []).find(({ name }) => name === NIGHTLY_STATE_FILE);
  if (!asset) return null;
  const raw = run("gh", [
    "api",
    "-H",
    "Accept: application/octet-stream",
    `repos/${repo}/releases/assets/${asset.id}`,
  ]);
  if (raw.status !== 0) return null;
  try {
    const parsed = JSON.parse(raw.stdout);
    return parsed && typeof parsed === "object" ? parsed : null;
  } catch {
    return null;
  }
}

export function mergeNightlyState(prevState, { version, platform, sha, assets }) {
  const parsed = parseNightlyNumber(version);
  if (!parsed) throw new Error(`not a nightly version: ${version}`);
  const prevPlatforms =
    prevState && typeof prevState.platforms === "object" && prevState.platforms !== null
      ? structuredClone(prevState.platforms)
      : {};
  const previousAssets = Array.isArray(prevPlatforms[platform]?.assets)
    ? prevPlatforms[platform].assets
    : [];
  const nextAssets = [...new Set(assets)];
  const staleAssets = previousAssets.filter((name) => !nextAssets.includes(name));
  const highestNumber =
    prevState?.base === parsed.base && Number.isSafeInteger(prevState.number)
      ? Math.max(prevState.number, parsed.number)
      : parsed.number;

  prevPlatforms[platform] = {
    sha,
    version,
    assets: nextAssets,
  };

  return {
    state: {
      schema: "mundus-nightly-state",
      schema_version: 1,
      base: parsed.base,
      number: highestNumber,
      platforms: prevPlatforms,
    },
    staleAssets,
  };
}
