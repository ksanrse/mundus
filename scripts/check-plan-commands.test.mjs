import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { existsSync, writeFileSync } from "node:fs";
import { mkdtemp } from "node:fs/promises";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import test from "node:test";

const root = fileURLToPath(new URL("../", import.meta.url));

test("executor commands are node, cargo or just, never a shell-resolved shim", async () => {
  const { createPlan, executePlan } = await import("./check-plan.mjs");
  const seen = [];
  for (const plan of [
    createPlan({ mode: "worktree", full: true }),
    createPlan({ mode: "pre-commit", files: ["desktop/scripts/engine-distribution.mjs"] }),
    createPlan({ mode: "worktree", files: ["runtime/src/lib.rs"] }),
    createPlan({ mode: "worktree", files: ["manager/src/app.rs"] }),
  ])
    executePlan(plan, (command) => (seen.push(command), 0));
  assert.ok(seen.length > 0);
  for (const command of seen) {
    assert.doesNotMatch(command.command, /\.(?:cmd|bat)$/i, command.name);
    assert.ok(
      ["node", "cargo", "just", process.execPath].includes(command.command),
      `${command.name} uses unexpected runner ${command.command}`,
    );
  }
});

test("selective checks emit just recipes and Rust stays on cargo", async () => {
  const { createPlan, executePlan } = await import("./check-plan.mjs");
  const run = (files) => {
    const seen = [];
    executePlan(createPlan({ mode: "worktree", files }), (command) => seen.push(command.name));
    return seen;
  };
  assert.deepEqual(run(["desktop/scripts/engine-distribution.mjs"]), [
    "brand",
    "live-data",
    "test-flakiness",
    "test-skips",
    "format",
  ]);
  assert.deepEqual(run(["README.md"]), [
    "brand",
    "live-data",
    "test-flakiness",
    "test-skips",
    "package-manager",
    "toolchain",
    "doc-paths",
    "doc-unicode",
    "format",
  ]);
  assert.deepEqual(run(["runtime/src/lib.rs"]), [
    "brand",
    "live-data",
    "test-flakiness",
    "test-skips",
    "rustfmt",
    "clippy",
    "test:rust",
    "runtime-staging",
  ]);
  assert.deepEqual(run(["core/crates/kernel/src/service.rs"]), [
    "brand",
    "live-data",
    "test-flakiness",
    "test-skips",
    "mundus-core-db-writers",
    "rustfmt",
    "clippy",
    "test:rust",
  ]);
  assert.deepEqual(run(["manager/src/app.rs"]), [
    "brand",
    "live-data",
    "test-flakiness",
    "test-skips",
    "manager",
  ]);
  assert.deepEqual(run(["manager/ui/App.tsx"]), [
    "brand",
    "live-data",
    "test-flakiness",
    "test-skips",
    "manager",
    "bundle-freshness",
  ]);
});

test("pre-commit emits the source-size safeguard", async () => {
  const { executePlan } = await import("./check-plan.mjs");
  const seen = [];
  executePlan(
    { mode: "pre-commit", full: false, checks: [], changed: [], reasons: [] },
    (command) => (seen.push(`${command.command} ${command.args.join(" ")}`), 0),
  );
  assert.deepEqual(seen, [
    "node scripts/check-brand.mjs",
    "node scripts/check-live-data.mjs",
    "node scripts/check-test-flakiness.mjs",
    "node scripts/check-test-skips.mjs",
    "node scripts/check-source-size.mjs",
  ]);
});

test("Mundus Core writer census runs the classified test and baseline command", async () => {
  const { createPlan, executePlan } = await import("./check-plan.mjs");
  const seen = [];
  executePlan(createPlan({ files: ["core/crates/kernel/src/service.rs"] }), (command) => {
    seen.push(command);
    return 0;
  });
  const census = seen.find(({ name }) => name === "mundus-core-db-writers");
  assert.deepEqual(census, {
    name: "mundus-core-db-writers",
    command: "just",
    args: ["test-db-writers"],
  });
});

test("format runs the formatter script and never a package entrypoint", async () => {
  const { createPlan, executePlan } = await import("./check-plan.mjs");
  const seen = [];
  executePlan(
    createPlan({ mode: "worktree", files: ["desktop/scripts/with space/script.mjs"] }),
    (command) => (seen.push(command), 0),
  );
  const format = seen.find((command) => command.name === "format");
  assert.deepEqual(format, {
    name: "format",
    command: "node",
    args: ["scripts/check-format.mjs"],
  });
  assert.equal(
    seen.some((command) => command.name === "lint"),
    false,
    "there is no JS linter to run",
  );
});

test("spawn failures are written to stderr and return non-zero", async () => {
  const { runCommand } = await import("./check-plan-commands.mjs");
  const writes = [];
  const original = process.stderr.write;
  process.stderr.write = (chunk) => (writes.push(String(chunk)), true);
  let status;
  try {
    status = runCommand({ name: "missing-tool", command: "cortex-missing-tool-kos91", args: [] });
  } finally {
    process.stderr.write = original;
  }
  assert.equal(status, 1);
  assert.match(writes.join(""), /missing-tool:.*ENOENT/i);
});

test("pathClass sorts every path into exactly one class", async () => {
  const { pathClass } = await import("./check-plan-paths.mjs");
  const cases = {
    "runtime/src/lib.rs": "rust",
    "core/crates/kernel/src/lib.rs": "rust",
    "manager/src/app.rs": "rust",
    "Cargo.lock": "rust",
    "runtime/Cargo.toml": "rust",
    "connectors/hevy/workout.mjs": "js-connectors",
    "connectors/registry.json": "js-connectors",
    "connectors/lib/engine-rpc.mjs": "js-connectors",
    "scripts/build-connectors.mjs": "js-connectors",
    "docs/checks.md": "docs",
    "README.md": "docs",
    "runtime/help.md": "docs",
    "core/docs/plan.md": "docs",
    "connectors/hevy/icon.png": "other",
    "connectors/hevy/package.json": "other",
    "scripts/hevy-import.mjs": "other",
    "manager/ui/App.tsx": "other",
    "desktop/scripts/build.mjs": "other",
    "AGENTS.md": "docs",
    "manager/README.md": "docs",
    ".agents/skills/mundus-ui/SKILL.md": "docs",
    ".github/workflows/requeue-stranded-jobs.yml": "workflows",
    ".github/workflows/ci.yml": "other",
    ".github/workflows/nightly-release.yml": "other",
    ".github/workflows/installer-smoke.yml": "other",
    ".github/workflows/new.yml": "other",
    "tools/notes.txt": "other",
    "runtime/native/CMakeLists.txt": "other",
  };
  for (const [file, expected] of Object.entries(cases))
    assert.equal(pathClass(file), expected, file);
});

test("scope: a connectors-only change takes the js-connectors fast path, never cargo", async () => {
  const { createPlan, executePlan } = await import("./check-plan.mjs");
  const files = [
    "connectors/hevy/workout.mjs",
    "connectors/registry.json",
    "scripts/build-connectors.mjs",
  ];
  const result = createPlan({ mode: "worktree", files });
  assert.equal(result.full, false);
  assert.deepEqual(result.classes, ["js-connectors"]);
  assert.equal(result.scope, "js-connectors");
  assert.deepEqual(result.checks, ["connectors", "bundle-freshness", "format"]);
  const seen = [];
  executePlan(createPlan({ mode: "worktree", files }), (command) => (seen.push(command), 0));
  assert.ok(seen.length > 0);
  for (const command of seen) {
    assert.notEqual(command.command, "cargo", command.name);
    assert.ok(!command.args.join(" ").includes("cargo"), command.name);
  }
  const connectors = seen.find((command) => command.name === "connectors");
  assert.deepEqual(connectors.args, [
    "--test",
    "connectors/**/*.test.mjs",
    "scripts/hevy-import.test.mjs",
    "scripts/build-connectors.test.mjs",
  ]);
  // A dependency manifest under connectors/ still fails closed.
  assert.equal(
    createPlan({ mode: "worktree", files: ["connectors/hevy/package.json"] }).full,
    true,
  );
});

test("scope: a docs-only change selects the doc checks and the docs fast path", async () => {
  const { createPlan } = await import("./check-plan.mjs");
  const result = createPlan({ mode: "worktree", files: ["docs/checks.md", "docs/product.md"] });
  assert.equal(result.full, false);
  assert.deepEqual(result.classes, ["docs"]);
  assert.equal(result.scope, "docs");
  assert.deepEqual(result.checks, ["doc-paths", "doc-unicode", "format"]);
});

test("scope: Markdown outside docs/ takes the docs fast path and keeps its readers", async () => {
  const { createPlan } = await import("./check-plan.mjs");
  const cases = {
    "AGENTS.md": ["package-manager", "doc-paths", "doc-unicode", "format"],
    "manager/README.md": ["package-manager", "doc-paths", "doc-unicode", "format"],
    ".agents/skills/mundus-ui/SKILL.md": ["doc-paths", "doc-unicode", "skills", "format"],
  };
  for (const [file, checks] of Object.entries(cases)) {
    const result = createPlan({ mode: "worktree", files: [file] });
    assert.equal(result.scope, "docs", file);
    assert.deepEqual(result.checks, checks, file);
  }
  const mixed = createPlan({ mode: "worktree", files: ["AGENTS.md", "runtime/src/lib.rs"] });
  assert.equal(mixed.scope, "full");
});

test("scope: only a listed light workflow skips the full gate", async () => {
  const { createPlan } = await import("./check-plan.mjs");
  const light = ".github/workflows/requeue-stranded-jobs.yml";
  assert.equal(createPlan({ mode: "worktree", files: [light] }).scope, "workflows");
  for (const files of [
    [light, ".github/workflows/ci.yml"],
    [light, "runtime/src/lib.rs"],
  ])
    assert.equal(createPlan({ mode: "worktree", files }).scope, "full", files.join());
});

test("scope: a runtime change escalates to the full gate", async () => {
  const { createPlan } = await import("./check-plan.mjs");
  const result = createPlan({ mode: "worktree", files: ["runtime/src/lib.rs"] });
  assert.deepEqual(result.classes, ["rust"]);
  assert.equal(result.scope, "full");
  assert.deepEqual(result.checks, ["rustfmt", "clippy", "test:rust", "runtime-staging"]);
});

test("scope: mixed connectors and runtime changes escalate to full", async () => {
  const { createPlan } = await import("./check-plan.mjs");
  const result = createPlan({
    mode: "worktree",
    files: ["connectors/hevy/workout.mjs", "runtime/src/lib.rs"],
  });
  assert.deepEqual(result.classes, ["js-connectors", "rust"]);
  assert.equal(result.scope, "full");
});

test("scope: an unknown file fails closed to the full gate", async () => {
  const { createPlan } = await import("./check-plan.mjs");
  const result = createPlan({ mode: "worktree", files: ["scripts/new-tool.mjs"] });
  assert.equal(result.full, true);
  assert.equal(result.scope, "full");
  assert.deepEqual(result.checks, ["full"]);
});

test("scope: an empty change takes the fast gate", async () => {
  const { createPlan } = await import("./check-plan.mjs");
  const result = createPlan({ mode: "worktree", files: [] });
  assert.equal(result.full, false);
  assert.equal(result.scope, "fast");
  assert.deepEqual(result.classes, []);
  assert.deepEqual(result.checks, []);
});
