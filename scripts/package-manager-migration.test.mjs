import assert from "node:assert/strict";
import { existsSync, readFileSync, readdirSync } from "node:fs";
import path from "node:path";
import { test } from "node:test";

const root = path.resolve(import.meta.dirname, "..");
const read = (file) => readFileSync(path.join(root, file), "utf8");

// The commands live in the justfile, the hooks in hk.pkl, the formatter in
// Bun, and the scripts run on Node. No package manager means nothing to
// install: `just check` needs `node`, `bun`, `just` and `cargo`, and a fresh
// clone gates on the tree it already has.
//
// `manager/ui/` keeps its own manifest: the pages are built with the `nsh`
// toolchain in that directory, which is outside the repository's command
// surface (manager/README.md).
const GONE = [
  "package.json",
  "package-lock.json",
  "pnpm-lock.yaml",
  "pnpm-workspace.yaml",
  "yarn.lock",
  "bun.lock",
  "bun.lockb",
  "lefthook.yml",
  ".oxlintrc.json",
  "node_modules",
  "desktop/package.json",
  "desktop/package-lock.json",
  "desktop/pnpm-lock.yaml",
  "desktop/pnpm-workspace.yaml",
  "desktop/node_modules",
  "tools/oxlint",
  "desktop/scripts/build-app-icons.mjs",
];

test("the repository carries no package manager and no dependency tree", () => {
  for (const file of GONE) assert.equal(existsSync(path.join(root, file)), false, file);
});

test("just and hk are the only command surfaces", () => {
  const justfile = read("justfile");
  for (const recipe of ["check", "check-affected", "check-fast", "fmt", "test", "dev", "build"])
    assert.match(justfile, new RegExp(`^${recipe}:`, "m"), `justfile recipe ${recipe}`);
  const hooks = read("hk.pkl");
  for (const hook of ["pre-commit", "pre-push", "check"])
    assert.match(hooks, new RegExp(`"${hook}"`));
  assert.match(hooks, /scripts\/check-plan\.mjs/);
});

test("no command, hook or workflow needs pnpm", () => {
  const files = [
    "justfile",
    "hk.pkl",
    "README.md",
    "AGENTS.md",
    "desktop/DEV.md",
    "docs/linux-dev.md",
    "docs/dictation-dev.md",
    "manager/README.md",
    "scripts/check-plan-commands.mjs",
    "scripts/check-format.mjs",
    "scripts/linux-smoke.mjs",
    "scripts/check-layout.mjs",
  ];
  for (const file of files) assert.doesNotMatch(read(file), /\bpnpm\b|corepack/, file);
  const workflows = readdirSync(path.join(root, ".github", "workflows"));
  for (const workflow of workflows)
    assert.doesNotMatch(
      read(path.join(".github", "workflows", workflow)),
      /\bpnpm\b|corepack/,
      workflow,
    );
});

test("the formatter is Bun's own, and Bun runs nothing else", () => {
  const checkFormat = read("scripts/check-format.mjs");
  assert.match(checkFormat, /spawnSync\("bun", \["fmt"/);
  for (const file of ["scripts/check-format.mjs", "justfile"])
    assert.doesNotMatch(read(file), /\boxfmt\b|\boxlint\b|node_modules/, file);
  // The scripts still run on Node: Bun is a formatter here, not a runtime.
  assert.match(read("justfile"), /node scripts\/check-plan\.mjs/);
});

test("the release BOM records the toolchain the build needs", () => {
  const bom = read("desktop/scripts/release-bom.mjs");
  assert.doesNotMatch(bom, /\bpnpm\b|package\.json/);
  assert.match(bom, /toolchain\.json node/);
  assert.match(bom, /toolchain\.json rust/);
  // The Rust gates are named once, in the planner's command map, and the
  // justfile keeps the recipes a human types.
  const planner = read("scripts/check-plan-commands.mjs");
  assert.match(planner, /\["cargo", \["fmt", "--all", "--", "--check"\]\]/);
  assert.match(
    planner,
    /\["cargo", \["clippy", "--workspace", "--all-targets", "--", "-D", "warnings"\]\]/,
  );
  assert.match(planner, /"test:rust": \["just", \["test-rust"\]\]/);
  assert.match(read("justfile"), /^test-rust:/m);
});
