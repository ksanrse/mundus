#!/usr/bin/env node

import { existsSync } from "node:fs";
import { readdir, readFile } from "node:fs/promises";
import path from "node:path";
import process from "node:process";
import { fileURLToPath } from "node:url";

const rootIndex = process.argv.indexOf("--root");
const ROOT =
  rootIndex === -1
    ? path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..")
    : path.resolve(process.argv[rootIndex + 1]);
const WARN_LIMIT = 300;
const FAIL_LIMIT = 500;
const SOURCE_EXTENSIONS = new Set([".cjs", ".js", ".jsx", ".mjs", ".rs", ".ts", ".tsx", ".vue"]);
const GRANDFATHERED = new Set([
  // Files above FAIL_LIMIT that predate it. Additions here require an
  // intentional review; drop an entry once its file is back under the limit.
  "runtime/src/agents/app_server.rs",
  "runtime/src/agents/definitions.rs",
  "runtime/src/agents/tests.rs",
  "runtime/src/bin/ark-markdown-bridge.rs",
  "runtime/src/engine_control.rs",
  "runtime/src/focus.rs",
  "runtime/src/main.rs",
  "runtime/src/usage_tracker/mod.rs",
  "runtime/src/usage_tracker/windows_capture.rs",
  "runtime/tests/it/ark_markdown_bridge_worker.rs",
]);
const IGNORED = new Set([
  ".git",
  ".tmp",
  "build",
  "coverage",
  "dist",
  "dist-electron",
  "node_modules",
  "release",
  "target",
  "tools",
  // Vendored third-party crate sources are not our code.
  "vendor",
  // What `nsh` generates into a UI bundle's directory: typings, compiled
  // output and the test runners. Regenerated on every run, never edited.
  ".nsh",
]);

// `nsh` writes these beside `App.tsx`: compiled bundles, not sources.
const GENERATED_FILES = new Set(["bundle.js", "bundle.js.map", "bundle.nshc"]);

async function collect(dir, files = []) {
  for (const entry of await readdir(dir, { withFileTypes: true })) {
    if (entry.isDirectory() && !IGNORED.has(entry.name)) {
      const child = path.join(dir, entry.name);
      // Nested checkouts (worktrees, sibling repos under this tree) are other
      // people's sources: never count them here.
      if (!existsSync(path.join(child, ".git"))) await collect(child, files);
    } else if (
      entry.isFile() &&
      SOURCE_EXTENSIONS.has(path.extname(entry.name)) &&
      !GENERATED_FILES.has(entry.name)
    ) {
      files.push(path.join(dir, entry.name));
    }
  }
  return files;
}

function partNumberedName(relative) {
  return relative.split("/").some((segment) => /(?:^|[._-])part[_-]?\d/i.test(segment));
}

function lineCount(text) {
  const lines = text.split(/\r?\n/);
  return lines.at(-1) === "" ? lines.length - 1 : lines.length;
}

const violations = [];
const warnings = [];
const debt = [];
const partViolations = [];
const includeViolations = [];
for (const file of await collect(ROOT)) {
  const source = await readFile(file, "utf8");
  const lines = lineCount(source);
  const relative = path.relative(ROOT, file).replaceAll("\\", "/");
  if (path.extname(file) === ".rs" && /\binclude!\s*\(/.test(source)) {
    includeViolations.push(
      `${relative}: Rust source fragments must be ordinary modules, not include!()`,
    );
  }
  if (partNumberedName(relative)) {
    partViolations.push(
      `${relative}: mechanical part-numbered source filename; move it into a semantic module (for example, db/load.rs or db/load/records.rs)`,
    );
  }
  if (lines > FAIL_LIMIT) {
    if (GRANDFATHERED.has(relative)) debt.push(`${relative}: ${lines} lines`);
    else violations.push(`${relative}: ${lines} lines (max ${FAIL_LIMIT})`);
  } else if (lines > WARN_LIMIT) {
    warnings.push(`${relative}: ${lines} lines (aim for ${WARN_LIMIT})`);
  }
}

if (violations.length || partViolations.length || includeViolations.length) {
  if (violations.length) console.error(`source size check failed (${violations.length} file(s))`);
  if (violations.length) console.error(violations.sort().join("\n"));
  if (includeViolations.length) {
    console.error(`include! source-fragment check failed (${includeViolations.length} file(s))`);
    console.error(includeViolations.sort().join("\n"));
  }
  if (partViolations.length) {
    console.error(`part-numbered source check failed (${partViolations.length} file(s))`);
    console.error(partViolations.sort().join("\n"));
  }
  process.exit(1);
}

if (warnings.length) {
  console.warn(`source size warning: ${warnings.length} file(s) over ${WARN_LIMIT} lines`);
  console.warn(warnings.sort().join("\n"));
}
console.log(
  `source size check passed (${debt.length} grandfathered file(s) over ${FAIL_LIMIT} lines)`,
);
if (debt.length) console.log(`baseline debt:\n${debt.sort().join("\n")}`);
