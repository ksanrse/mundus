// The ConnectorManifest shape, mirrored from the Rust authority
// (runtime/crates/mundus-connectors/src/manifest.rs) so the independent
// connector build can fail closed on a package the Rust installer would
// refuse — without compiling any Rust. Keep this file in sync with
// manifest.rs validate(); the authoritative parse test lives in the
// conn-runtime E2E.

import { existsSync, readFileSync } from "node:fs";
import path from "node:path";
import process from "node:process";

// The official semver.org expression — mirrors semver::Version::parse, the
// check ConnectorManifest::validate runs on the version field.
export const SEMVER_RE =
  /^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)(?:-((?:0|[1-9]\d*|\d*[a-zA-Z-][0-9a-zA-Z-]*)(?:\.(?:0|[1-9]\d*|\d*[a-zA-Z-][0-9a-zA-Z-]*))*))?(?:\+([0-9a-zA-Z-]+(?:\.[0-9a-zA-Z-]+)*))?$/;

/** builtAt pinned by SOURCE_DATE_EPOCH when set, so packs stay reproducible. */
export function builtAt() {
  const epoch = process.env.SOURCE_DATE_EPOCH;
  if (epoch === undefined || epoch === "") return new Date().toISOString();
  const seconds = Number(epoch);
  if (!Number.isSafeInteger(seconds) || seconds < 0) {
    throw new Error(
      `SOURCE_DATE_EPOCH must be a non-negative integer, got ${JSON.stringify(epoch)}`,
    );
  }
  return new Date(seconds * 1000).toISOString();
}

// --- The ConnectorManifest field rules (mirror manifest.rs exactly) ---

function validId(id) {
  return (
    typeof id === "string" &&
    id.length > 0 &&
    [...id].every(
      (c) =>
        (c >= "a" && c <= "z") || (c >= "0" && c <= "9") || c === "." || c === "_" || c === "-",
    )
  );
}

function validEntryFileName(name) {
  return (
    typeof name === "string" &&
    name.length > 0 &&
    name !== "." &&
    name !== ".." &&
    !name.includes("/") &&
    !name.includes("\\")
  );
}

function validSha256Hex(hex) {
  return typeof hex === "string" && hex.length === 64 && [...hex].every((c) => /[0-9a-f]/.test(c));
}

/**
 * Shape problems of a candidate ConnectorManifest, mirroring the Rust
 * validate(). `requireEntrySha256` is false for the SOURCE manifest (the
 * build computes entrySha256) and true for the BUILT connector.json.
 * Unknown fields are ignored, exactly like serde.
 */
export function manifestShapeProblems(manifest, { requireEntrySha256 }) {
  if (!manifest || typeof manifest !== "object" || Array.isArray(manifest)) {
    return ["is not a JSON object"];
  }
  const problems = [];
  if (!validId(manifest.id)) {
    problems.push('field "id" must be non-empty lowercase [a-z0-9._-] and a single path component');
  }
  if (typeof manifest.name !== "string" || manifest.name.length === 0) {
    problems.push('field "name" must be non-empty');
  }
  if (typeof manifest.version !== "string" || !SEMVER_RE.test(manifest.version)) {
    problems.push(`field "version" ${JSON.stringify(manifest.version)} is not semver`);
  }
  if (!validEntryFileName(manifest.entry)) {
    problems.push('field "entry" must be a single file name, no path separators');
  }
  if (requireEntrySha256 && !validSha256Hex(manifest.entrySha256)) {
    problems.push('field "entrySha256" must be 64 lowercase hex characters');
  }
  const permissions = manifest.permissions ?? [];
  if (!Array.isArray(permissions) || permissions.some((p) => typeof p !== "string" || p === "")) {
    problems.push('field "permissions" must be an array of non-empty strings');
  }
  return problems;
}

/** The source package manifest of record: connectors/<id>/connector.json. */
export function readSourceManifest(root, id) {
  const relative = `connectors/${id}/connector.json`;
  const file = path.join(root, relative);
  if (!existsSync(file)) {
    throw new Error(
      `connector ${id}: missing source manifest ${relative} ` +
        "(the package manifest of record; connectors/registry.json is the store catalog)",
    );
  }
  let manifest;
  try {
    manifest = JSON.parse(readFileSync(file, "utf8"));
  } catch (error) {
    throw new Error(`connector ${id}: ${relative} does not parse: ${error.message}`);
  }
  const problems = manifestShapeProblems(manifest, { requireEntrySha256: false });
  if (manifest && typeof manifest === "object" && manifest.id !== id) {
    problems.push(
      `field "id" ${JSON.stringify(manifest.id)} does not match the registry id ${JSON.stringify(id)}`,
    );
  }
  if (problems.length > 0) {
    throw new Error(`connector ${id}: invalid source ${relative}:\n  ${problems.join("\n  ")}`);
  }
  return manifest;
}
