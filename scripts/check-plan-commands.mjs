import { spawnSync } from "node:child_process";
import { nextestFilter } from "./check-plan-rust.mjs";

// The connector gate: plain node tests, never cargo. Node's own test runner
// expands the glob (there is no shell anywhere), so a new connector's
// *.test.mjs is picked up without editing this list.
// scripts/hevy-import.test.mjs exercises the connectors from the Engine side
// and lives outside connectors/, so it is listed explicitly; so is
// scripts/build-connectors.test.mjs, the independent build script's own
// suite, which also lives outside connectors/.
export const CONNECTOR_TEST_ARGS = [
  "--test",
  "connectors/**/*.test.mjs",
  "scripts/hevy-import.test.mjs",
  "scripts/build-connectors.test.mjs",
];

// Every check the planner may select, and the command that runs it. Multi-step
// gates are justfile recipes, so a hook and a human run the same command and
// the two lists cannot drift; single-file scans run `node` and the Rust gates
// run `cargo` directly.
const COMMANDS_BY_CHECK = {
  fast: ["just", ["check-fast"]],
  "core-pin": ["node", ["scripts/check-core-pin.mjs"]],
  toolchain: ["node", ["scripts/check-toolchain.mjs"]],
  "test-skips": ["node", ["scripts/check-test-skips.mjs"]],
  "source-size": ["node", ["scripts/check-source-size.mjs"]],
  "package-manager": ["just", ["test-package-manager"]],
  "release-bom": ["just", ["test-release-bom"]],
  "desktop-contracts": ["just", ["test-desktop-contracts"]],
  "mundus-core-db-writers": ["just", ["test-db-writers"]],
  rustfmt: ["cargo", ["fmt", "--all", "--", "--check"]],
  clippy: ["cargo", ["clippy", "--workspace", "--all-targets", "--", "-D", "warnings"]],
  "test:rust": ["just", ["test-rust"]],
  // The test file resolves its paths from import.meta.url, so node runs it
  // from the repository root without a recipe of its own.
  "runtime-staging": ["node", ["--test", "desktop/scripts/runtime-staging.test.mjs"]],
  manager: ["just", ["check-manager"]],
  connectors: ["node", CONNECTOR_TEST_ARGS],
  "bundle-freshness": ["node", ["scripts/check-bundle-freshness.mjs"]],
  "test:static": ["just", ["test-static"]],
  format: ["node", ["scripts/check-format.mjs"]],
  "doc-paths": ["node", ["scripts/check-doc-paths.mjs"]],
  "doc-unicode": ["node", ["scripts/check-doc-unicode.mjs"]],
  skills: ["node", ["scripts/check-skills.mjs"]],
};

// The full gate, defined once: `just check` is `check-plan --full --run`, and
// a fail-closed plan executes the same list — the two cannot drift.
const FULL_GATE = ["fast", "clippy", "test:static", "test:rust", "manager", "runtime-staging"];

// Docs go stale silently: every full gate run re-checks the file paths that
// docs and AGENTS.md cite (scripts/check-doc-paths.mjs).
const FULL_CONTRACT_CHECKS = ["doc-paths"];

function commandFor(check) {
  const [command, args] = COMMANDS_BY_CHECK[check];
  return { name: check, command, args };
}

// scripts/hevy-import.test.mjs keeps its engine-lock fixtures under target/,
// which only exists after a cargo build; the narrow connectors gate runs no
// cargo, so it creates the (gitignored) directory first.
const CONNECTOR_PREPARE = {
  name: "connectors:prepare",
  command: "node",
  args: ["-e", "require('node:fs').mkdirSync('target', { recursive: true })"],
};

// A narrow plan runs only the affected crates and their dependants. The whole
// workspace is still built, so the filter costs no second compilation.
function rustTests(packages) {
  if (!packages?.length) return commandFor("test:rust");
  return {
    name: "test:rust",
    command: "node",
    args: ["runtime/scripts/test-lib.mjs", "--workspace", "-E", nextestFilter(packages)],
  };
}

// CI runs none of these (README, "Local only"), so a narrow push still does.
// The scans take seconds; the Node suites run only when their area changed.
function localOnly(plan, selected) {
  const commands = ["source-size", "layout", "core-pin", "format"].map((name) => ({
    name,
    command: "node",
    args: [`scripts/check-${name}.mjs`],
  }));
  if (plan.checks.includes("test:rust"))
    commands.push({ name: "kernel-storage", command: "just", args: ["test-kernel-storage"] });
  if (plan.changed.some((path) => path.startsWith("desktop/")))
    commands.push(commandFor("test:static"));
  return commands.filter((command) => !selected.some((other) => other.name === command.name));
}

function commandsFor(plan) {
  if (plan.full) return [...FULL_GATE, ...FULL_CONTRACT_CHECKS].map(commandFor);
  // The fast gate already includes the brand and source-size scans.
  if (plan.checks.includes("fast")) return [commandFor("fast")];
  const commands = [];
  // The brand-rename gate is a fast git-grep scan; a stray legacy name can
  // appear in any file, so it runs on every hook invocation.
  commands.push({ name: "brand", command: "node", args: ["scripts/check-brand.mjs"] });
  // A new raw database open or lock reader can appear in any source file.
  commands.push({ name: "live-data", command: "node", args: ["scripts/check-live-data.mjs"] });
  // And a new sleep, fixed port or environment change in any test.
  commands.push({
    name: "test-flakiness",
    command: "node",
    args: ["scripts/check-test-flakiness.mjs"],
  });
  // Same always-on scan as brand: a reintroduced test-skip pattern can hide
  // in any .rs file, so the scan runs on every hook invocation (KOS-282).
  if (!plan.checks.includes("test-skips"))
    commands.push({
      name: "test-skips",
      command: "node",
      args: ["scripts/check-test-skips.mjs"],
    });
  if (plan.mode === "pre-commit")
    commands.push({
      name: "source-size",
      command: "node",
      args: ["scripts/check-source-size.mjs"],
    });
  for (const check of plan.checks) {
    if (check === "connectors") commands.push(CONNECTOR_PREPARE);
    if (check === "test:rust") commands.push(rustTests(plan.rustPackages));
    else if (COMMANDS_BY_CHECK[check]) commands.push(commandFor(check));
  }
  if (plan.mode === "pre-push") commands.push(...localOnly(plan, commands));
  return commands;
}

// Git exports GIT_DIR/GIT_WORK_TREE and friends into hook processes. Inside a
// linked worktree that leaks the current worktree's gitdir into every check we
// spawn — e.g. host e2e fixtures shell out to `git` in sibling app checkouts
// and would silently operate on the wrong repository. Scrub git's hook env so
// each command re-discovers the repository from its own cwd.
const GIT_HOOK_ENV_KEYS = [
  "GIT_DIR",
  "GIT_WORK_TREE",
  "GIT_COMMON_DIR",
  "GIT_INDEX_FILE",
  "GIT_OBJECT_DIRECTORY",
  "GIT_ALTERNATE_OBJECT_DIRECTORIES",
  "GIT_CEILING_DIRECTORIES",
  "GIT_PREFIX",
];

export function checkEnv() {
  const env = { ...process.env };
  for (const key of GIT_HOOK_ENV_KEYS) delete env[key];
  return env;
}

// No shell anywhere: every command is a real executable plus an argument
// vector, so paths with spaces and Windows' argument quoting stay out of it.
export function runCommand(command) {
  const result = spawnSync(command.command, command.args, {
    cwd: process.cwd(),
    env: checkEnv(),
    encoding: "utf8",
    stdio: ["inherit", "pipe", "pipe"],
    windowsHide: true,
  });
  if (result.error) process.stderr.write(`${command.name}: ${result.error.message}\n`);
  if (result.stdout) process.stderr.write(result.stdout);
  if (result.stderr) process.stderr.write(result.stderr);
  return result.error || result.status === null ? 1 : result.status;
}

export function executePlan(plan, runner = runCommand) {
  let failed = false;
  for (const command of commandsFor(plan)) if (runner(command) !== 0) failed = true;
  return failed ? 1 : 0;
}
