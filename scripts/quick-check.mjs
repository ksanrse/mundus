#!/usr/bin/env node
// KOS-332: narrow agent iteration. Maps changed files to cargo crates and runs
// only `cargo check -p <crate>` plus `cargo nextest run -p <crate> [filter]`
// instead of the workspace-wide gate. Path classes that need no cargo —
// js-connectors and docs — run their node checks instead (the same commands
// the planner's narrow gate runs). The full gate (`pnpm run check` /
// pre-push) stays the source of truth — clippy --workspace, the fixture
// integration tests and staging run only there (KOS-270).
//
// Usage:
//   node scripts/quick-check.mjs                # files changed vs HEAD
//   node scripts/quick-check.mjs <filter>...    # extra args go to nextest
//   node scripts/quick-check.mjs --check-only   # cargo check, no nextest
//   node scripts/quick-check.mjs --files <path>...  # explicit file list
import { spawnSync } from "node:child_process";
import { mkdirSync } from "node:fs";
import { resolve } from "node:path";
import { CONNECTOR_TEST_ARGS } from "./check-plan-commands.mjs";
import { pathClass } from "./check-plan-paths.mjs";

const cortex = resolve(import.meta.dirname, "..");

// Longest prefix first: runtime/crates/* must win over runtime/.
const CRATE_MAP = [
  { prefix: "runtime/crates/engine-base/", packages: ["engine-base", "engine"] },
  { prefix: "runtime/crates/engine-indexes/", packages: ["engine-indexes", "engine"] },
  { prefix: "runtime/crates/pe-version-info/", packages: ["pe-version-info"] },
  { prefix: "core/crates/domain/", packages: ["domain"] },
  { prefix: "core/crates/store/", packages: ["store"] },
  { prefix: "core/crates/sync/", packages: ["sync"] },
  { prefix: "core/crates/net/", packages: ["net"] },
  { prefix: "core/crates/kernel/", packages: ["kernel"] },
  { prefix: "runtime/", packages: ["engine"] },
  { prefix: "manager/", packages: [], manager: true },
];

function changedFiles() {
  const result = spawnSync("git", ["status", "--porcelain=v1", "-z"], {
    cwd: cortex,
    encoding: "utf8",
  });
  if (result.status !== 0) {
    console.error(result.stderr || "git status failed");
    process.exit(1);
  }
  return result.stdout
    .split("\0")
    .filter(Boolean)
    .map((entry) => entry.slice(3))
    .filter((p) => p.length > 0);
}

function cratesFor(files) {
  const packages = new Set();
  let manager = false;
  for (const file of files) {
    const rule = CRATE_MAP.find((r) => file.startsWith(r.prefix));
    if (!rule) continue;
    for (const p of rule.packages) packages.add(p);
    if (rule.manager) manager = true;
  }
  return { packages: [...packages], manager };
}

function run(args, cwd = cortex) {
  const result = spawnSync("cargo", args, { cwd, stdio: "inherit" });
  if (result.error) throw result.error;
  if (result.status !== 0) process.exit(result.status ?? 1);
}

function runNode(args) {
  const result = spawnSync(process.execPath, args, { cwd: cortex, stdio: "inherit" });
  if (result.error) throw result.error;
  if (result.status !== 0) process.exit(result.status ?? 1);
}

const argv = process.argv.slice(2);
const checkOnly = argv.includes("--check-only");
const filesFlag = argv.indexOf("--files");
const files =
  filesFlag === -1
    ? changedFiles()
    : argv
        .slice(filesFlag + 1)
        .map((f) => (f.startsWith("/") ? f.slice(cortex.length + 1) : f))
        .map((f) => f.replaceAll("\\", "/"));
// Filters are positional args before --files.
const filterArgs = [];
for (let i = 0; i < argv.length; i++) {
  if (argv[i] === "--check-only" || argv[i] === "--files") break;
  filterArgs.push(argv[i]);
}

const { packages, manager } = cratesFor(files);

// The path classes that need no cargo run their node checks here — the same
// commands the planner's narrow gate runs (check-plan-commands.mjs).
const classes = new Set(files.map((file) => pathClass(file)));
if (classes.has("js-connectors")) {
  // scripts/hevy-import.test.mjs keeps its lock fixtures under target/, which
  // only a cargo build would otherwise create.
  mkdirSync(resolve(cortex, "target"), { recursive: true });
  runNode(CONNECTOR_TEST_ARGS);
}
if (classes.has("docs")) {
  runNode(["scripts/check-doc-paths.mjs"]);
  runNode(["scripts/check-doc-unicode.mjs"]);
}

if (!packages.length && !manager) {
  console.log(
    classes.has("js-connectors") || classes.has("docs")
      ? "quick-check: no cargo crates affected; the node checks for the changed path classes ran"
      : "quick-check: no cargo crates affected by changed files",
  );
  process.exit(0);
}

// The engine gate builds with the shipped feature set only — the old package
// and markdown-bridge fixture features are gone.
const ENGINE_FEATURES = [];

const PACKAGE_FEATURES = {
  engine: ENGINE_FEATURES,
};

for (const pkg of packages) {
  const features = PACKAGE_FEATURES[pkg] ?? [];
  run(["check", "-p", pkg, "--all-targets", ...features]);
}
if (manager) {
  run(["check", "--manifest-path", "manager/Cargo.toml", "--all-targets"]);
}

if (!checkOnly) {
  for (const pkg of packages) {
    const features = PACKAGE_FEATURES[pkg] ?? [];
    run(["nextest", "run", "-p", pkg, ...features, ...filterArgs]);
  }
  if (manager) {
    run(["nextest", "run", "--manifest-path", "manager/Cargo.toml", ...filterArgs]);
  }
}
