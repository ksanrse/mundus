#!/usr/bin/env node
// Finalizes a Windows installer that installer-smoke already built and tested
// on the exact same commit and MUNDUS_BUILD_VERSION: runs full release
// preflight (clean tree on main, publishable version, BOM, engine-manifest
// version + source_commit match), emits manifest.json, and writes the local
// verification receipt consumed by publish-release.mjs.

import { existsSync } from "node:fs";
import path from "node:path";
import { installerName } from "./brand.mjs";
import { emitReleaseFeeds } from "./release-feeds.mjs";
import { runReleasePreflight, SHELL_ROOT } from "./release-preflight.mjs";
import { createReceipt, RELEASE_RECEIPT_FILE, writeReceipt } from "./release-receipt.mjs";

function die(message) {
  console.error(`[release-finalize-reused] FATAL: ${message}`);
  process.exit(1);
}

function log(...args) {
  console.log("[release-finalize-reused]", ...args);
}

async function main() {
  const { version, currentCommit, bom } = await runReleasePreflight({ platform: "win" });
  const releaseDir = path.join(SHELL_ROOT, "release");
  const installerFile = path.join(releaseDir, installerName(version));
  if (!existsSync(installerFile)) {
    die(`reused installer missing: ${installerFile}`);
  }
  log(`Reusing smoke-tested installer: ${installerFile}`);
  log(`Commit:  ${currentCommit}`);
  log(`Version: ${version}`);
  log(`BOM:     ${bom.value.id} (${bom.digest})`);

  const { files } = await emitReleaseFeeds({
    outputDir: releaseDir,
    platform: "win",
    version,
    bom,
    installerFile,
    log,
  });
  const receiptPath = path.join(releaseDir, RELEASE_RECEIPT_FILE);
  const receipt = await createReceipt({
    outputDir: releaseDir,
    platform: "win",
    version,
    currentCommit,
    bom,
    files,
  });
  await writeReceipt(receiptPath, receipt);
  log(`Verification receipt (local only): ${receiptPath}`);
}

main().catch((error) => die(error instanceof Error ? error.message : String(error)));
