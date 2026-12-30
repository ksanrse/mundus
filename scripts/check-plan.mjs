import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { coveredByCache, diskTree, recordPass } from "./check-plan-cache.mjs";
import { commitPlan } from "./check-plan-commit.mjs";
import { executePlan } from "./check-plan-commands.mjs";
import { filesForMode } from "./check-plan-files.mjs";
import {
  isDocumentation,
  isLightWorkflow,
  isProseTree,
  pathClass,
  planScope,
  proseKind,
} from "./check-plan-paths.mjs";
import { affectedPackages } from "./check-plan-rust.mjs";

// Documents that tests read as contracts, mapped to the checks that read
// them. check-plan.test.mjs scans test sources so a new reader cannot go
// unnoticed. Every documentation path additionally selects DOC_CHECKS below.
export const DOC_CONTRACTS = {
  // package-manager-migration.test.mjs: the command docs must name just.
  // check-toolchain.test.mjs: README badges must match toolchain.json.
  "README.md": ["package-manager", "toolchain", "doc-paths"],
  // check-doc-paths.test.mjs: the doc scan covers AGENTS.md and README.md, so
  // editing either has to re-run it.
  // package-manager-migration.test.mjs reads it as well.
  "AGENTS.md": ["package-manager", "doc-paths"],
  "manager/README.md": ["package-manager"],
};

export { executePlan } from "./check-plan-commands.mjs";
export { parseNameStatus } from "./check-plan-git.mjs";
export { parsePushInput } from "./check-plan-files.mjs";
export { pathClass, planScope } from "./check-plan-paths.mjs";

const CHECK_ORDER = [
  "brand",
  "test-skips",
  "core-pin",
  "package-manager",
  "toolchain",
  "release-bom",
  "desktop-contracts",
  "mundus-core-db-writers",
  "rustfmt",
  "clippy",
  "test:rust",
  "runtime-staging",
  "manager",
  "connectors",
  "bundle-freshness",
  "doc-paths",
  "doc-unicode",
  "skills",
  "format",
];
const ASSET_EXTENSIONS = /\.(?:png|jpe?g|gif|svg|webp|ico|avif)$/i;
// Documentation paths select the doc scans; the format check additionally
// guards changed prose against a UTF-8 BOM.
const DOC_CHECKS = ["doc-paths", "doc-unicode", "format"];
// Connectors are plain Node modules: their tests plus the bundle-freshness
// scan (manager/ui pages mirror connectors/registry.json) and the formatter.
// No cargo anywhere in this list.
const CONNECTOR_CHECKS = ["connectors", "bundle-freshness", "format"];

function failClosed(mode, reason, changed = []) {
  return {
    schemaVersion: 1,
    mode,
    full: true,
    scope: "full",
    classes: [],
    changed: [...new Set(changed.map((file) => file.path))],
    checks: ["full"],
    reasons: [reason],
  };
}

function classify(file) {
  const path = file.path;
  if (
    /^scripts\/(?:audit-db-writers(?:\.test)?|rust-source-scan)\.mjs$/.test(path) ||
    path === "scripts/db-writers.allow.json"
  )
    return ["mundus-core-db-writers", "format"];
  if (Object.hasOwn(DOC_CONTRACTS, path))
    return [...new Set([...DOC_CONTRACTS[path], ...DOC_CHECKS])];
  if (/^\.agents\/skills\/.*\.md$/i.test(path)) return [...DOC_CHECKS, "skills"];
  // Markdown anywhere and .txt in the trees that carry human-read docs selects the doc checks; a
  // .txt build input still fails closed. A .txt anywhere else is not a known
  // documentation path and falls through to the rules below.
  const kind = proseKind(path);
  if (kind && isProseTree(path)) return kind === "prose" ? DOC_CHECKS : "full";
  // Connectors are plain Node modules: connector tests, the bundle-freshness
  // scan and the formatter — never cargo. The rule sits before isFullInfluence
  // so scripts/build-connectors*.mjs stays in the fast class; dependency
  // manifests under connectors/ still fail closed via pathClass.
  if (pathClass(path) === "js-connectors") return CONNECTOR_CHECKS;
  // CI runs actionlint on it; locally only the pnpm scan reads workflows.
  if (isLightWorkflow(path)) return ["package-manager"];
  if (isFullInfluence(path)) return "full";
  if (isDocumentation(path)) return DOC_CHECKS;
  if (ASSET_EXTENSIONS.test(path)) return [];
  // The headless server packaging (installer scripts, scheduler units and
  // their static tests) is validated by the desktop-contracts suite that runs
  // them; the tarball build script itself fails closed via isFullInfluence.
  if (/^desktop\/(?:install-(?:linux|windows-server)\.|server\/)/.test(path))
    return ["desktop-contracts", "format"];
  if (/^desktop\//.test(path)) return ["format"];
  if (/^runtime\//.test(path)) return ["rustfmt", "clippy", "test:rust", "runtime-staging"];
  // core/ is the vendored upstream subtree: crate sources join the workspace
  // gates; its prose already selected the doc checks above and anything else
  // (tooling) is not built by Cortex checks. Manifests/lockfiles under core/
  // already failed closed via isFullInfluence above.
  // manager/src/op_names.rs includes the Engine's request names.
  if (/^core\/crates\/kernel\/src\/service\/definitions\//.test(path))
    return ["mundus-core-db-writers", "rustfmt", "clippy", "test:rust", "manager"];
  if (/^core\/crates\/kernel\/.*\.rs$/.test(path))
    return ["mundus-core-db-writers", "rustfmt", "clippy", "test:rust"];
  if (/^core\/crates\//.test(path)) return ["rustfmt", "clippy", "test:rust"];
  if (/^core\//.test(path)) return [];
  // The Manager is a standalone Cargo workspace (own [workspace] table), so
  // it stays out of the cortex `cargo fmt/clippy/test --workspace` sweep and
  // gets its own gate. Its Cargo.toml/Cargo.lock still fail closed via
  // isFullInfluence above. Its pages additionally carry the committed
  // bundle.js, which must match a fresh build of them.
  if (/^manager\/ui\//.test(path)) return ["manager", "bundle-freshness"];
  if (/^manager\//.test(path)) return ["manager"];
  return "full";
}

function isFullInfluence(path) {
  return (
    /(?:^|\/)(?:package\.json|(?:bun|pnpm|yarn)\.lock|package-lock\.json|Cargo\.(?:lock|toml)|dev-packages\.json|rust-toolchain(?:\.toml)?|\.tool-versions)$/.test(
      path,
    ) ||
    /^(?:\.github\/workflows\/|\.github\/actions\/)/.test(path) ||
    /^(?:justfile|hk\.pkl|bunfig\.toml|\.oxfmtrc\.|scripts\/check-plan\.)/.test(path) ||
    /(?:^|\/)(?:tsconfig(?:\.[^/]+)?\.json|vite\.config\.|webpack\.config\.|rollup\.config\.)/.test(
      path,
    ) ||
    /(?:^|\/)(?:build|release|toolchain|manifest|package|protocol|ipc|sdk|compat|alias)[^/]*\.(?:[cm]?[jt]sx?|vue|json|ya?ml|toml|rs)$/i.test(
      path,
    ) ||
    /^(?:packages|shared)\//.test(path) ||
    /(?:^|\/)(?:packages|shared|ipc|protocol|sdk|compat|aliases?)\//i.test(path)
  );
}

function orderedChecks(checks) {
  return CHECK_ORDER.filter((check) => checks.has(check));
}

export function createPlan({ mode = "worktree", full = false, files } = {}) {
  if (full) return failClosed(mode, "explicit full override");
  const discovered = files
    ? {
        files: files.map((file) => (file?.path ? file : { path: file, status: "A" })),
      }
    : filesForMode(mode);
  if (discovered.full) return failClosed(mode, discovered.full);
  const changed = discovered.files;
  if (changed.length === 0)
    return {
      schemaVersion: 1,
      mode,
      full: false,
      scope: "fast",
      classes: [],
      changed: [],
      checks: [],
      reasons: ["no changes"],
      trees: discovered.trees ?? [],
    };

  const checks = new Set();
  const reasons = [];
  for (const file of changed) {
    const result = classify(file);
    if (result === "full" || result.full) {
      const detail = result.full ? ` (${result.full})` : "";
      reasons.push(`${file.path} requires the full check${detail}`);
      return failClosed(mode, reasons.at(-1), changed);
    }
    for (const check of result) checks.add(check);
  }
  if (checks.size) reasons.push("selected checks cover each changed component");
  else reasons.push("documentation and isolated assets only");
  const ordered = orderedChecks(checks);
  // The coarse path-class model CI consumes: which classes the changed paths
  // fall into, and the gate scope they add up to. Only a single fast class
  // shared by every file narrows the scope; anything else is full.
  const classes = [...new Set(changed.map((file) => pathClass(file.path)))].sort();
  return {
    schemaVersion: 1,
    mode,
    full: false,
    scope: planScope(classes, changed.length),
    classes,
    // Display only: a push union can list one path with two revision pairs.
    changed: [...new Set(changed.map((file) => file.path))],
    checks: ordered,
    // The crates to test (with their dependants); null is the whole workspace.
    rustPackages: affectedPackages(changed.map((file) => file.path)),
    reasons,
    // The trees whose checks a pass would certify. Only pre-push sets them —
    // one per pushed commit — and the disk-keyed cache may only hit when every
    // pushed tree is the tree the checks ran on.
    trees: discovered.trees ?? [],
  };
}

function parseArgs(argv) {
  const options = { mode: "worktree", files: null, run: false, full: false, noCache: false };
  for (let index = 0; index < argv.length; index++) {
    const arg = argv[index];
    if (arg === "--full") options.full = true;
    else if (arg === "--run") options.run = true;
    else if (arg === "--no-cache") options.noCache = true;
    else if (arg === "--mode") options.mode = argv[++index];
    else if (arg.startsWith("--mode=")) options.mode = arg.slice(7);
    else if (arg === "--files") {
      options.files = [];
      while (argv[index + 1] && !argv[index + 1].startsWith("--"))
        options.files.push(argv[++index]);
    } else if (arg === "--files-stdin") {
      // CI feeds the changed-path list on stdin: one repository-relative path
      // per line, the same shape `git diff --name-only` prints.
      options.files = readFileSync(0, "utf8")
        .split(/\r?\n/)
        .map((line) => line.trim())
        .filter(Boolean);
    }
  }
  return options;
}

function main() {
  const options = parseArgs(process.argv.slice(2));
  // `--full` is an explicit request for the whole gate, even at commit time.
  const plan = options.full ? createPlan(options) : commitPlan(createPlan(options));
  process.stdout.write(`${JSON.stringify(plan)}\n`);
  process.stderr.write(
    `changed → ${plan.changed.length ? plan.changed.join(", ") : "none"}\nchecks → ${plan.checks.join(", ") || "none"}\nscope → ${plan.scope} (${plan.classes.join(", ") || "no classes"})\nreasons → ${plan.reasons.join("; ")}\n`,
  );
  if (options.run) process.exitCode = runPlan(plan, options);
}

// A plan whose checks already passed on the identical on-disk tree is not run
// again; a pre-push plan certifies the pushed commits' trees, so the disk
// cache applies only when every pushed tree is the disk tree. Results are
// recorded only when the checks left the tree unchanged — a file that appears
// mid-run (including during the 10+ minute `pnpm run check`, which is this
// same path via `--full --run`) means the entry certifies nothing and is not
// written. `--no-cache` and CHECK_PLAN_NO_CACHE=1 skip consulting the cache;
// recording still happens, because a verified pass is a fact either way.
export function runPlan(plan, options = {}, runner) {
  const cwd = process.cwd();
  const tree = diskTree(cwd);
  const pushedMismatch = tree && (plan.trees ?? []).some((pushed) => pushed !== tree);
  if (pushedMismatch)
    process.stderr.write(
      "note → the checks run on the working tree, which differs from the pushed commit(s); the pushed commits are covered by CI, not by this run\n",
    );
  const consult =
    !options.noCache &&
    process.env.CHECK_PLAN_NO_CACHE !== "1" &&
    tree &&
    plan.checks.length &&
    !pushedMismatch;
  if (consult && coveredByCache(cwd, tree, plan.checks)) {
    process.stderr.write(`cache → ${plan.checks.join(", ")} already passed on tree ${tree}\n`);
    return 0;
  }
  const status = executePlan(plan, runner);
  if (status === 0 && tree && diskTree(cwd) === tree) recordPass(cwd, tree, plan.checks);
  return status;
}

if (process.argv[1] && fileURLToPath(import.meta.url) === process.argv[1]) main();
