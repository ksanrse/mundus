// Stage the official connector packages bundle for a shipment.
//
// Layout contract (fixed with the node-side pre-install worker):
//   <bundleDir>/catalog.json          per-package id, version, sha256 digests
//   <bundleDir>/dist/<id>/...         payload + connector.json + integrity.json
//
// The bundle is produced by the independent connector build
// (scripts/build-connectors.mjs — node/bun only, no native rebuild), run
// here so every shipment carries a bundle that matches its own checkout with
// zero manual steps. The build fails closed when a connector lacks a valid
// source connectors/<id>/connector.json; that failure propagates here with
// its message intact — a shipment without the trusted packages is a build
// bug, never a silent skip. SOURCE_DATE_EPOCH is forwarded so the bundle
// bytes stay reproducible under the shipment's pinned epoch.
//
// Node resolution at bring-up (implemented node-side): the env var
// MUNDUS_CONNECTORS_BUNDLE_DIR overrides the bundle root; the default is
// <exe_dir>/connectors-bundle. Installers may set the env explicitly (the
// Linux user unit and the Windows server task action pin it).

import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import {
  chmodSync,
  cpSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  readdirSync,
  rmSync,
} from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { fail } from "./release-utils.mjs";

export const BUNDLE_DIR_NAME = "connectors-bundle";

/**
 * Run the connector build for `root` and stage the bundle tree at
 * `bundleDir` (replaced wholesale). Returns the parsed catalog.
 * Fails closed with a clear message when the build script is absent, the
 * build fails, or the output is not a usable bundle.
 */
export function stageConnectorsBundle({ root, bundleDir, sourceDateEpoch, log = () => {} }) {
  const buildScript = path.join(root, "scripts", "build-connectors.mjs");
  if (!existsSync(buildScript)) {
    fail(`connector bundle: ${buildScript} not found — cannot build the official packages`);
  }
  const out = mkdtempSync(path.join(os.tmpdir(), "mundus-connectors-build-"));
  try {
    const env = { ...process.env };
    if (sourceDateEpoch !== undefined) env.SOURCE_DATE_EPOCH = String(sourceDateEpoch);
    log(`node scripts/build-connectors.mjs --root <checkout> (bundle for ${bundleDir})`);
    const build = spawnSync(process.execPath, [buildScript, "--root", root, "--out", out], {
      encoding: "utf8",
      env,
      maxBuffer: 64 * 1024 * 1024,
    });
    if (build.error) fail(`connector bundle: build failed to start: ${build.error.message}`);
    if (build.status !== 0) {
      const tail = `${build.stdout ?? ""}\n${build.stderr ?? ""}`
        .trim()
        .split("\n")
        .slice(-10)
        .join("\n");
      fail(`connector bundle: the connector build failed closed:\n${tail}`);
    }
    const catalogFile = path.join(out, "catalog.json");
    if (!existsSync(catalogFile)) {
      fail(`connector bundle: the build emitted no catalog.json at ${catalogFile}`);
    }
    const catalog = JSON.parse(readFileSync(catalogFile, "utf8"));
    if (!Array.isArray(catalog.connectors) || catalog.connectors.length === 0) {
      fail("connector bundle: the catalog holds no connectors");
    }
    rmSync(bundleDir, { recursive: true, force: true });
    mkdirSync(path.join(bundleDir, "dist"), { recursive: true });
    for (const connector of catalog.connectors) {
      const from = path.join(out, connector.id);
      if (!existsSync(path.join(from, "connector.json"))) {
        fail(`connector bundle: dist/${connector.id}/connector.json missing after the build`);
      }
      cpSync(from, path.join(bundleDir, "dist", connector.id), { recursive: true });
    }
    cpSync(catalogFile, path.join(bundleDir, "catalog.json"));
    // Fixed modes so the packed bytes do not depend on the packing umask.
    const fixModes = (dir) => {
      chmodSync(dir, 0o755);
      for (const entry of readdirSync(dir, { withFileTypes: true })) {
        const full = path.join(dir, entry.name);
        if (entry.isDirectory()) fixModes(full);
        else chmodSync(full, 0o644);
      }
    };
    fixModes(bundleDir);
    return catalog;
  } finally {
    rmSync(out, { recursive: true, force: true });
  }
}

const MANIFEST_FIELDS = ["id", "name", "version", "entry", "entrySha256", "permissions"];

const sha256File = (file) => createHash("sha256").update(readFileSync(file)).digest("hex");

/**
 * Verify a staged bundle directory fail-closed: `catalog.json` parses with a
 * non-empty connectors list, and every package carries a six-field
 * `connector.json` whose `entrySha256` pins the entry file bytes plus an
 * `integrity.json` whose per-file hashes and digest verify. Returns the
 * parsed catalog; throws (via fail) on any gap — a shipment without a
 * verifiable bundle is a build bug, never a silent skip. Used by the
 * packagers before producing an artifact and by the release workflow
 * before publishing one.
 */
export function verifyStagedBundle(bundleDir) {
  const catalogFile = path.join(bundleDir, "catalog.json");
  if (!existsSync(catalogFile)) fail(`staged bundle: no catalog.json at ${catalogFile}`);
  let catalog;
  try {
    catalog = JSON.parse(readFileSync(catalogFile, "utf8"));
  } catch (error) {
    fail(`staged bundle: catalog.json does not parse: ${error.message}`);
  }
  if (!Array.isArray(catalog.connectors) || catalog.connectors.length === 0) {
    fail("staged bundle: the catalog holds no connectors");
  }
  for (const connector of catalog.connectors) {
    const where = `dist/${connector.id}`;
    const pkgDir = path.join(bundleDir, "dist", connector.id);
    const manifestFile = path.join(pkgDir, "connector.json");
    if (!existsSync(manifestFile)) fail(`staged bundle: ${where}/connector.json missing`);
    let manifest;
    try {
      manifest = JSON.parse(readFileSync(manifestFile, "utf8"));
    } catch (error) {
      fail(`staged bundle: ${where}/connector.json does not parse: ${error.message}`);
    }
    if (Object.keys(manifest).join(",") !== MANIFEST_FIELDS.join(",")) {
      fail(
        `staged bundle: ${where}/connector.json fields [${Object.keys(manifest)}] ` +
          `!= the Rust shape [${MANIFEST_FIELDS}]`,
      );
    }
    const entryFile = path.join(pkgDir, manifest.entry);
    if (!existsSync(entryFile)) fail(`staged bundle: ${where}/${manifest.entry} missing`);
    if (sha256File(entryFile) !== manifest.entrySha256) {
      fail(`staged bundle: ${where}/${manifest.entry} sha256 does not match entrySha256`);
    }
    const integrityFile = path.join(pkgDir, "integrity.json");
    if (!existsSync(integrityFile)) fail(`staged bundle: ${where}/integrity.json missing`);
    let integrity;
    try {
      integrity = JSON.parse(readFileSync(integrityFile, "utf8"));
    } catch (error) {
      fail(`staged bundle: ${where}/integrity.json does not parse: ${error.message}`);
    }
    for (const [name, hash] of Object.entries(integrity.files ?? {})) {
      const file = path.join(pkgDir, name);
      if (!existsSync(file))
        fail(`staged bundle: ${where}/${name} listed in integrity.json is missing`);
      if (sha256File(file) !== hash) fail(`staged bundle: ${where}/${name} hash mismatch`);
    }
    const digest = createHash("sha256")
      .update(
        Object.entries(integrity.files ?? {})
          .map(([name, hash]) => `${hash}  ${name}\n`)
          .join(""),
      )
      .digest("hex");
    if (digest !== integrity.digest) fail(`staged bundle: ${where} integrity digest mismatch`);
  }
  return catalog;
}

// CLI: node desktop/scripts/connectors-bundle.mjs --verify <bundleDir>
// Used by the release workflow to fail the release when a staged shipment
// carries no verifiable connectors bundle.
if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const [flag, dir] = process.argv.slice(2);
  if (flag === "--verify" && dir) {
    try {
      const catalog = verifyStagedBundle(path.resolve(dir));
      console.log(
        `connectors-bundle: verified ${catalog.connectors.length} package(s) at ${path.resolve(dir)}`,
      );
    } catch (error) {
      console.error(`connectors-bundle: ${error instanceof Error ? error.message : error}`);
      process.exit(1);
    }
  } else {
    console.error("usage: node desktop/scripts/connectors-bundle.mjs --verify <bundleDir>");
    process.exit(2);
  }
}
