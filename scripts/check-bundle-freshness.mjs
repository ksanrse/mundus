#!/usr/bin/env node
// Keeps the committed manager/ui/bundle.js honest. The Manager embeds the
// bundle at compile time (include_str!), so a bundle built from older pages
// than the sources ships a stale window that looks like "nothing changed".
// This check rebuilds the pages in a temporary mirror of the layout they
// import from and fails when the result differs from the committed file.
//
// Without `nsh` on PATH there is nothing to rebuild with: the check says so
// and passes, the same way scripts/ui-bundle.mjs keeps the committed bundle
// on a toolchain-less checkout. CI runs without nsh, so the gate bites on
// machines that have the toolchain.

import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { cpSync, existsSync, mkdtempSync, readFileSync, rmSync } from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

const root = fileURLToPath(new URL("../", import.meta.url));
const UI = path.join(root, "manager", "ui");

// Roots the pages import from outside manager/ui, mirrored next to the copy
// so relative imports resolve the same way (pages/connectors.tsx reads
// connectors/registry.json). A new cross-boundary import from another root
// must be added here or the mirror build fails to resolve it.
const MIRRORED_ROOTS = ["connectors"];

const sha256 = (file) => createHash("sha256").update(readFileSync(file)).digest("hex");

const probe = spawnSync("nsh", ["--version"], { encoding: "utf8" });
if (probe.status !== 0) {
  console.log("bundle-freshness: no `nsh` on PATH; nothing to rebuild with, skipping");
  process.exit(0);
}

const committed = path.join(UI, "bundle.js");
if (!existsSync(committed)) {
  console.error("bundle-freshness: manager/ui/bundle.js is missing");
  process.exit(1);
}

const mirror = mkdtempSync(path.join(os.tmpdir(), "mundus-bundle-check-"));
try {
  cpSync(UI, path.join(mirror, "manager", "ui"), {
    recursive: true,
    filter: (source) => {
      const base = path.basename(source);
      return base !== ".nsh" && base !== "bundle.js";
    },
  });
  for (const dir of MIRRORED_ROOTS) {
    cpSync(path.join(root, dir), path.join(mirror, dir), { recursive: true });
  }

  const build = spawnSync("nsh", ["build", "."], {
    cwd: path.join(mirror, "manager", "ui"),
    encoding: "utf8",
  });
  const built = path.join(mirror, "manager", "ui", ".nsh", "out", "bundle.js");
  if (build.status !== 0 || !existsSync(built)) {
    console.error("bundle-freshness: the mirror build failed:");
    console.error(build.stdout ?? "");
    console.error(build.stderr ?? "");
    process.exit(1);
  }

  const fresh = sha256(built);
  const stale = sha256(committed);
  if (fresh !== stale) {
    console.error("bundle-freshness: manager/ui/bundle.js is stale against the pages.");
    console.error("  rebuild with `nsh build .` in manager/ui and commit the result.");
    console.error(`  committed ${stale}`);
    console.error(`  rebuilt   ${fresh}`);
    process.exit(1);
  }
  console.log("bundle-freshness: manager/ui/bundle.js matches a fresh nsh build");
} finally {
  rmSync(mirror, { recursive: true, force: true });
}
