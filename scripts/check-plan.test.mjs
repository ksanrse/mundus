import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import test from "node:test";

const script = fileURLToPath(new URL("./check-plan.mjs", import.meta.url));
const root = fileURLToPath(new URL("../", import.meta.url));

function invoke(args, options = {}) {
  return spawnSync(process.execPath, [script, ...args], {
    encoding: "utf8",
    ...options,
  });
}

function plan(...args) {
  const result = invoke(args);
  assert.equal(result.status, 0, result.stderr);
  return { json: JSON.parse(result.stdout), stderr: result.stderr };
}

test("desktop scripts select format", () => {
  const result = plan("--mode", "worktree", "--files", "desktop/scripts/engine-distribution.mjs");
  assert.deepEqual(result.json.checks, ["format"]);
  assert.equal(result.json.full, false);
  assert.match(result.stderr, /desktop\/scripts\/engine-distribution\.mjs/);
});

test("server packaging files select the desktop-contracts gate that runs them", () => {
  for (const file of [
    "desktop/install-linux.sh",
    "desktop/install-linux.test.mjs",
    "desktop/server/mundus-server.service",
    "desktop/install-windows-server.ps1",
    "desktop/install-windows-server.test.mjs",
    "desktop/install-windows-server.fixture.test.mjs",
  ])
    assert.deepEqual(plan("--files", file).json.checks, ["desktop-contracts", "format"], file);
});

test("Rust, native, and packaging files expand conservatively", () => {
  assert.deepEqual(plan("--files", "runtime/src/lib.rs").json.checks, [
    "rustfmt",
    "clippy",
    "test:rust",
    "runtime-staging",
  ]);
  assert.deepEqual(plan("--files", "manager/src/app.rs").json.checks, ["manager"]);
});

test("core subtree maps crates to rust checks and prose to the doc checks", () => {
  assert.deepEqual(plan("--files", "core/crates/kernel/src/lib.rs").json.checks, [
    "mundus-core-db-writers",
    "rustfmt",
    "clippy",
    "test:rust",
  ]);
  assert.deepEqual(plan("--files", "core/docs/plan.md").json.checks, [
    "doc-paths",
    "doc-unicode",
    "format",
  ]);
  assert.equal(plan("--files", "core/Cargo.toml").json.full, true);
  assert.equal(plan("--files", "core/ark/packages/ark/package.json").json.full, true);
});

test("Mundus Core writer census runs when its scanner, baseline, or tests change", () => {
  for (const file of [
    "scripts/audit-db-writers.mjs",
    "scripts/audit-db-writers.test.mjs",
    "scripts/rust-source-scan.mjs",
    "scripts/db-writers.allow.json",
  ])
    assert.ok(plan("--files", file).json.checks.includes("mundus-core-db-writers"), file);
});

test("the Manager maps to its standalone crate gate", () => {
  assert.deepEqual(plan("--files", "manager/src/app.rs").json.checks, ["manager"]);
  assert.equal(plan("--files", "manager/Cargo.toml").json.full, true);
});

test("shared, lockfile, build, workflow, and unknown files fail closed", () => {
  for (const file of [
    "shared/ipc.ts",
    "bun.lock",
    "runtime/Cargo.toml",
    "desktop/package.json",
    "packages/nested/pnpm-lock.yaml",
    "runtime/rust-toolchain.toml",
    "desktop/scripts/build.mjs",
    ".github/workflows/ci.yml",
    "scripts/new-tool.mjs",
    "packages/new-contract.ts",
  ]) {
    const result = plan("--files", file).json;
    assert.equal(result.full, true, file);
    assert.deepEqual(result.checks, ["full"], file);
  }
});

test("deleted shared or build files still fail closed", async () => {
  const { createPlan } = await import("./check-plan.mjs");
  for (const path of ["shared/ipc.ts", "desktop/scripts/build.mjs"]) {
    const result = createPlan({ mode: "worktree", files: [{ path, status: "D" }] });
    assert.equal(result.full, true, path);
  }
});

test("documentation selects the doc checks; isolated assets stay a no-op", () => {
  for (const file of [
    "CHANGELOG.md",
    "docs/checks.md",
    "desktop/DEV.md",
    "runtime/help.md",
    "connectors/README.md",
    "core/docs/plan.md",
  ]) {
    const result = plan("--files", file).json;
    assert.equal(result.full, false, file);
    assert.deepEqual(result.checks, ["doc-paths", "doc-unicode", "format"], file);
    assert.equal(result.scope, "docs", file);
  }
  const asset = plan("--files", "desktop/assets/icon.png").json;
  assert.deepEqual(asset.checks, []);
  for (const file of [
    "tools/notes.txt",
    "runtime/native/CMakeLists.txt",
    "shared/requirements.txt",
  ])
    assert.equal(plan("--files", file).json.full, true, file);
  for (const file of ["shared/icon.svg", "packages/foo/logo.png"])
    assert.equal(plan("--files", file).json.full, true, file);
});

test("README.md is a contract doc read by package-manager and toolchain tests", () => {
  assert.deepEqual(plan("--files", "README.md").json.checks, [
    "package-manager",
    "toolchain",
    "doc-paths",
    "doc-unicode",
    "format",
  ]);
});

test("--files-stdin reads the changed paths from stdin, one per line", () => {
  const result = invoke(["--files-stdin"], {
    input: "connectors/hevy/workout.mjs\nconnectors/registry.json\n",
  });
  assert.equal(result.status, 0, result.stderr);
  const json = JSON.parse(result.stdout);
  assert.equal(json.scope, "js-connectors");
  assert.deepEqual(json.changed, ["connectors/hevy/workout.mjs", "connectors/registry.json"]);
  assert.equal(JSON.parse(invoke(["--files-stdin"], { input: "" }).stdout).scope, "fast");
});

test("explicit full always selects every check", () => {
  const result = plan("--full").json;
  assert.equal(result.full, true);
  assert.deepEqual(result.checks, ["full"]);
});

test("unknown planner modes fail closed", async () => {
  const { createPlan } = await import("./check-plan.mjs");
  for (const mode of ["ci", "nonexistent"]) {
    assert.equal(createPlan({ mode }).full, true, mode);
  }
});

test("pre-push input parses every record; a malformed line fails the parse", async () => {
  const { parseNameStatus, parsePushInput } = await import("./check-plan.mjs");
  assert.deepEqual(parsePushInput("refs/heads/feature abc refs/heads/main def\n"), [
    { localRef: "refs/heads/feature", localSha: "abc", remoteRef: "refs/heads/main" },
  ]);
  // A new remote ref is a normal record: the remote sha is simply all zeros.
  const zero = "0".repeat(40);
  assert.deepEqual(
    parsePushInput(`refs/heads/t abc refs/heads/t ${zero}\nrefs/tags/v1 abc refs/tags/v1 ${zero}\n`)
      .length,
    2,
  );
  // A deletion keeps its zero local sha; the caller decides it pushes no code.
  assert.equal(parsePushInput(`refs/heads/t ${zero} refs/heads/t abc\n`)[0].localSha, zero);
  assert.deepEqual(parsePushInput(""), []);
  assert.equal(parsePushInput("one\ntwo\n"), null);
  assert.equal(parsePushInput("refs/heads/t abc refs/heads/t def extra\n"), null);
  assert.deepEqual(parseNameStatus("R100\0old/path.ts\0new/path.ts\0"), [
    { path: "old/path.ts", status: "R" },
    { path: "new/path.ts", status: "R" },
  ]);
  assert.deepEqual(parseNameStatus("C100\0old/path.ts\0copy/path.ts\0"), [
    { path: "old/path.ts", status: "C" },
    { path: "copy/path.ts", status: "C" },
  ]);
  for (const status of ["T", "U", "X", "Z"])
    assert.equal(parseNameStatus(`${status}\0file\0`), null);
});

test("command failures aggregate instead of stopping after the first selected group", async () => {
  const { executePlan } = await import("./check-plan.mjs");
  const seen = [];
  const status = executePlan(
    { full: false, checks: ["desktop-contracts", "manager"], changed: [], reasons: [] },
    (command) => {
      seen.push(command.name);
      return command.name === "desktop-contracts" ? 1 : 0;
    },
  );
  assert.equal(status, 1);
  assert.deepEqual(seen, [
    "brand",
    "live-data",
    "test-flakiness",
    "test-skips",
    "desktop-contracts",
    "manager",
  ]);
});

test("the full gate runs the same steps `just check` is made of", async () => {
  const { executePlan } = await import("./check-plan.mjs");
  const justfile = readFileSync(`${root}justfile`, "utf8");
  assert.match(
    justfile,
    /^check:\n    node scripts\/check-plan\.mjs --full --run$/m,
    "check must run the planner's full plan so both share one gate definition",
  );
  const seen = [];
  const status = executePlan(
    { mode: "worktree", full: true, checks: ["full"], changed: [], reasons: [] },
    (command) => {
      seen.push(command.name);
      return 0;
    },
  );
  assert.equal(status, 0);
  assert.deepEqual(seen, [
    "fast",
    "clippy",
    "test:static",
    "test:rust",
    "manager",
    "runtime-staging",
    "doc-paths",
  ]);
});

test("the full gate aggregates failures instead of stopping at the first", async () => {
  const { executePlan } = await import("./check-plan.mjs");
  const seen = [];
  const status = executePlan(
    { mode: "worktree", full: true, checks: ["full"], changed: [], reasons: [] },
    (command) => {
      seen.push(command.name);
      return command.name === "clippy" ? 1 : 0;
    },
  );
  assert.equal(status, 1);
  assert.deepEqual(seen, [
    "fast",
    "clippy",
    "test:static",
    "test:rust",
    "manager",
    "runtime-staging",
    "doc-paths",
  ]);
});

test("pre-commit retains the existing source-size safeguard through the planner", async () => {
  const { executePlan } = await import("./check-plan.mjs");
  const seen = [];
  assert.equal(
    executePlan(
      { mode: "pre-commit", full: false, checks: [], changed: [], reasons: [] },
      (command) => {
        seen.push(command.name);
        return 0;
      },
    ),
    0,
  );
  assert.deepEqual(seen, ["brand", "live-data", "test-flakiness", "test-skips", "source-size"]);
});

test("hook entrypoints keep the planner gate", () => {
  const hooks = readFileSync(`${root}hk.pkl`, "utf8");
  assert.match(hooks, /check-plan\.mjs --mode pre-commit --run/);
  assert.match(hooks, /check-plan\.mjs --mode pre-push --run/);
  // The full gate is the `check` hook, so `hk check --all` and a push differ
  // only in what the planner selects.
  assert.match(hooks, /\["check"\][\s\S]*just check/);
});

test("checkEnv strips git hook variables from spawned check commands", async () => {
  const { checkEnv } = await import("./check-plan-commands.mjs");
  const saved = process.env.GIT_DIR;
  process.env.GIT_DIR = "leaked-by-git";
  try {
    const env = checkEnv();
    assert.equal(env.GIT_DIR, undefined);
    assert.equal(env.GIT_WORK_TREE, undefined);
    assert.equal(env.PATH, process.env.PATH);
  } finally {
    if (saved === undefined) delete process.env.GIT_DIR;
    else process.env.GIT_DIR = saved;
  }
});
