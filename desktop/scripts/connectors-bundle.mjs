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
