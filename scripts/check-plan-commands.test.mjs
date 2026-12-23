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
    "test-skips",
    "format",
  ]);
  assert.deepEqual(run(["README.md"]), ["brand", "test-skips", "package-manager", "toolchain"]);
  assert.deepEqual(run(["runtime/src/lib.rs"]), [
    "brand",
    "test-skips",
    "rustfmt",
    "clippy",
    "test:rust",
    "runtime-staging",
  ]);
  assert.deepEqual(run(["core/crates/kernel/src/service.rs"]), [
    "brand",
    "test-skips",
    "ark-db-writers",
    "rustfmt",
    "clippy",
    "test:rust",
  ]);
  assert.deepEqual(run(["manager/src/app.rs"]), ["brand", "test-skips", "manager"]);
  assert.deepEqual(run(["manager/ui/App.tsx"]), [
    "brand",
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
    "node scripts/check-test-skips.mjs",
    "node scripts/check-source-size.mjs",
  ]);
});

test("ARK writer census runs the classified test and baseline command", async () => {
  const { createPlan, executePlan } = await import("./check-plan.mjs");
  const seen = [];
  executePlan(createPlan({ files: ["core/crates/kernel/src/service.rs"] }), (command) => {
    seen.push(command);
    return 0;
  });
  const census = seen.find(({ name }) => name === "ark-db-writers");
  assert.deepEqual(census, {
    name: "ark-db-writers",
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
