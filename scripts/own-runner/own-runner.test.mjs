import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import {
  chmodSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readdirSync,
  readFileSync,
  rmSync,
  symlinkSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const unix = { skip: process.platform === "win32" && "the own runner is a macOS account" };

function scratch(t) {
  const root = mkdtempSync(join(tmpdir(), "own-runner-"));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  return root;
}

// The parent stands in for Runner.Worker: it runs the hook the way the runner
// does, then what a hostile workflow relies on, a step with `if: always()`.
function job(t, env, { repos = "o/r\n", hook = join(here, "job-gate.sh") } = {}) {
  const root = scratch(t);
  const home = join(root, "home");
  const workspace = join(home, "runners/o-r/_work/r/r");
  mkdirSync(workspace, { recursive: true });
  writeFileSync(join(workspace, "leftover"), "x");
  writeFileSync(join(root, "repos"), repos);
  const worker = join(root, "Runner.Worker");
  symlinkSync(process.execPath, worker);
  const marker = join(root, "always-step-ran");
  const script = `
    const { spawnSync } = require("node:child_process");
    const hook = spawnSync("bash", ["-e", ${JSON.stringify(hook)}], { encoding: "utf8" });
    require("node:fs").writeFileSync(${JSON.stringify(marker)}, hook.stdout + hook.stderr);`;
  const result = spawnSync(worker, ["-e", script], {
    encoding: "utf8",
    env: {
      PATH: "/usr/bin:/bin",
      HOME: home,
      OWN_RUNNER_CONFIG: root,
      OWN_RUNNER_FLUSH: "0",
      OWN_RUNNER_MIN_FREE_KB: "0",
      GITHUB_REPOSITORY: "o/r",
      GITHUB_EVENT_NAME: "push",
      GITHUB_REF: "refs/heads/main",
      GITHUB_WORKFLOW_REF: "o/r/.github/workflows/ci.yml@refs/heads/main",
      GITHUB_WORKSPACE: workspace,
      ...env,
    },
  });
  return {
    signal: result.signal,
    ran: existsSync(marker),
    cleaned: !existsSync(join(workspace, "leftover")),
  };
}

const accepted = { signal: null, ran: true, cleaned: true };
const refused = { signal: "SIGKILL", ran: false, cleaned: false };

test("a job of main is let through into a clean workspace", unix, (t) => {
  for (const event of ["push", "schedule", "workflow_dispatch"])
    assert.deepEqual(job(t, { GITHUB_EVENT_NAME: event }), accepted, event);
});

test("a pull request passes only when the owner opened it from this repository", unix, (t) => {
  const pull = (change = () => {}, env = {}) => {
    const event = {
      repository: { full_name: "o/r" },
      sender: { login: "o" },
      pull_request: {
        number: 7,
        user: { login: "o" },
        base: { ref: "main" },
        head: { repo: { full_name: "o/r" } },
      },
    };
    change(event);
    const path = join(scratch(t), "event.json");
    writeFileSync(path, JSON.stringify(event));
    return job(t, {
      GITHUB_EVENT_NAME: "pull_request",
      GITHUB_EVENT_PATH: path,
      GITHUB_REF: "refs/pull/7/merge",
      GITHUB_WORKFLOW_REF: "o/r/.github/workflows/ci.yml@refs/pull/7/merge",
      ...env,
    });
  };
  assert.deepEqual(pull(), accepted);
  for (const change of [
    (e) => (e.pull_request.head.repo.full_name = "fork/r"),
    (e) => (e.pull_request.head.repo = null),
    (e) => (e.pull_request.user.login = "dependabot[bot]"),
    (e) => (e.sender.login = "stranger"),
    (e) => (e.pull_request.base.ref = "other"),
    (e) => (e.pull_request.number = 8),
    (e) => (e.repository.full_name = "x/r"),
    (e) => delete e.pull_request,
  ])
    assert.deepEqual(pull(change), refused, String(change));
  assert.deepEqual(pull(undefined, { GITHUB_EVENT_PATH: "/nonexistent" }), refused);
  assert.deepEqual(pull(undefined, { GITHUB_EVENT_NAME: "pull_request_target" }), refused);
  assert.deepEqual(
    pull(undefined, { GITHUB_WORKFLOW_REF: "o/r/.github/workflows/ci.yml@refs/heads/x" }),
    refused,
  );
});

test("a nearly full disk refuses the job", unix, (t) => {
  assert.deepEqual(job(t, { OWN_RUNNER_MIN_FREE_KB: "99999999999999" }), refused);
});

test("anything else kills the worker before an always() step can run", unix, (t) => {
  const pull = "refs/pull/7/merge";
  for (const env of [
    { GITHUB_EVENT_NAME: "pull_request", GITHUB_REF: pull },
    // These report main as their ref while running code of someone else.
    { GITHUB_EVENT_NAME: "pull_request_target" },
    { GITHUB_EVENT_NAME: "workflow_run" },
    { GITHUB_EVENT_NAME: "issue_comment" },
    { GITHUB_REF: "refs/heads/feature" },
    { GITHUB_REF: "refs/tags/v1" },
    { GITHUB_WORKFLOW_REF: "o/r/.github/workflows/ci.yml@refs/heads/feature" },
    { GITHUB_REPOSITORY: "fork/r" },
    { GITHUB_REPOSITORY: "" },
  ])
    assert.deepEqual(job(t, env), refused, JSON.stringify(env));
});

test("a gate that fails for any other reason also kills the worker", unix, (t) => {
  assert.equal(job(t, {}, { repos: "" }).signal, "SIGKILL");
  assert.equal(job(t, { GITHUB_WORKSPACE: "/" }).signal, "SIGKILL");
});

function withGh(t, body) {
  const bin = scratch(t);
  writeFileSync(join(bin, "gh"), `#!/bin/sh\n${body}\n`);
  chmodSync(join(bin, "gh"), 0o755);
  return bin;
}

function pick(t, env, change = () => {}) {
  const event = {
    repository: { full_name: "o/r" },
    sender: { login: "o" },
    pull_request: {
      number: 7,
      user: { login: "o" },
      base: { ref: "main" },
      head: { repo: { full_name: "o/r" } },
    },
  };
  change(event);
  const path = join(scratch(t), "event.json");
  writeFileSync(path, JSON.stringify(event));
  return execFileSync("bash", [join(here, "pick.sh")], {
    env: {
      PATH: process.env.PATH,
      REPO: "o/r",
      LABEL: "own-mac",
      OWN_MAC: "on",
      GITHUB_EVENT_PATH: path,
      ...env,
    },
    encoding: "utf8",
  }).trim();
}

const home = "label=own-mac";
const github = "label=";
const pushed = { GITHUB_EVENT_NAME: "push", GITHUB_REF: "refs/heads/main" };
const pulled = { GITHUB_EVENT_NAME: "pull_request", GITHUB_REF: "refs/pull/7/merge" };

test("pick sends a push of main home only while OWN_MAC is on", unix, (t) => {
  assert.equal(pick(t, pushed), home);
  for (const value of ["", "off", "true"])
    assert.equal(pick(t, { ...pushed, OWN_MAC: value }), github, value);
  assert.equal(pick(t, { ...pushed, GITHUB_REF: "refs/heads/x" }), github);
});

test("pick sends home only the owner's own pull request", unix, (t) => {
  assert.equal(pick(t, pulled), home);
  const refusedBy = {
    "a fork": (e) => (e.pull_request.head.repo.full_name = "fork/r"),
    "a deleted head": (e) => (e.pull_request.head.repo = null),
    "another author": (e) => (e.pull_request.user.login = "dependabot[bot]"),
    "another sender": (e) => (e.sender.login = "stranger"),
    "another base": (e) => (e.pull_request.base.ref = "other"),
    "another number": (e) => (e.pull_request.number = 8),
    "another repository": (e) => (e.repository.full_name = "x/r"),
    "no pull request": (e) => delete e.pull_request,
  };
  for (const [name, change] of Object.entries(refusedBy))
    assert.equal(pick(t, pulled, change), github, name);
  for (const env of [
    { OWN_MAC: "off" },
    { GITHUB_REF: "refs/pull/7/head" },
    { GITHUB_EVENT_PATH: "/nonexistent" },
    { GITHUB_EVENT_NAME: "pull_request_target" },
    { GITHUB_EVENT_NAME: "issue_comment" },
  ])
    assert.equal(pick(t, { ...pulled, ...env }), github, JSON.stringify(env));
});

test("pick sends a manual run home only as a trial of main", unix, (t) => {
  const manual = { GITHUB_EVENT_NAME: "workflow_dispatch", GITHUB_REF: "refs/heads/main" };
  assert.equal(pick(t, { ...manual, TRIAL: "true", OWN_MAC: "" }), home);
  assert.equal(pick(t, manual), github);
  assert.equal(pick(t, { ...manual, TRIAL: "true", GITHUB_REF: "refs/heads/x" }), github);
});

test("the guard cancels only a stuck job with nothing else left to lose", unix, (t) => {
  const guard = (rows, extra = {}) => {
    const log = join(scratch(t), "cancelled");
    const bin = withGh(
      t,
      `if [ "$1" = run ]; then echo "$3" >'${log}'; exit 0; fi\nprintf '${rows}'`,
    );
    const env = {
      PATH: `${bin}:/usr/bin:/bin`,
      REPO: "o/r",
      RUN_ID: "5",
      JOB: "mac",
      LIMIT: "0",
      POLL: "0.05",
      ...extra,
    };
    spawnSync("bash", [join(here, "guard.sh")], { env: { ...env, POLL: "1" }, timeout: 4000 });
    return existsSync(log);
  };
  assert.equal(guard("mac\\tqueued\\n"), true);
  assert.equal(guard("mac\\tin_progress\\n"), false);
  assert.equal(guard("mac\\tqueued\\nrelease\\tin_progress\\n"), false);
});

const TOOLS =
  "git curl tar unzip shasum jq python3 swiftc xcrun codesign hdiutil sips iconutil tiffutil security xattr ditto spctl".split(
    " ",
  );

test("the installer's dry run changes nothing and uninstall mirrors it", unix, (t) => {
  if (process.platform !== "darwin") return;
  // Stand-ins for the system tools: the result must not depend on this Mac.
  const tools = scratch(t);
  for (const name of TOOLS) symlinkSync("/usr/bin/true", join(tools, name));
  const run = (args, path = tools) =>
    execFileSync("bash", [join(here, "mac.sh"), ...args], {
      env: {
        PATH: "/usr/bin:/bin",
        DRY_RUN: "1",
        SUDO_USER: "owner",
        OWNER_HOME: scratch(t),
        OWN_RUNNER_TOOL_PATH: path,
      },
      encoding: "utf8",
      stdio: "pipe",
    });
  const install = run(["install", "o/r"]);
  assert.match(install, /chmod \+a user:ownrunner deny/);
  assert.match(install, /check ownrunner cannot open .*Application Support\/Mundus/);
  assert.doesNotMatch(install, /-admin|admin group/);
  assert.match(run(["uninstall"]), /chmod -a user:ownrunner deny/);
  assert.throws(
    () => run(["install", "o/r"], scratch(t)),
    /missing on this Mac:.*jq.*python3.*metal/,
  );
});

// Swatinem/rust-cache cleans ~/.cargo/bin in its post-job cleanup when
// cache-bin is enabled (default), deleting rustup/cargo/rustc on ownrunner.
// Every job that can route to own-mac must restrict rust-cache to github-hosted.
test("workflows that target own-mac never run Swatinem/rust-cache on the own Mac", () => {
  const workflowsDir = join(here, "..", "..", ".github", "workflows");
  const files = readdirSync(workflowsDir).filter((name) => name.endsWith(".yml"));
  let checked = 0;
  for (const file of files) {
    const body = readFileSync(join(workflowsDir, file), "utf8").split(/^jobs:$/m)[1];
    if (!body) continue;
    for (const job of body.split(/^  (?=[a-z0-9-]+:$)/m)) {
      if (!/runs-on:[\s\S]*?(?:own-mac|outputs\.mac)/.test(job)) continue;
      if (!job.includes("Swatinem/rust-cache")) continue;
      checked += 1;
      const name = job.slice(0, job.indexOf(":"));
      const rustCacheStep = job.split("Swatinem/rust-cache")[1].split(/\n {6}- /)[0];
      assert.match(
        rustCacheStep,
        /if:.*runner\.environment == 'github-hosted'/,
        `${file} job ${name} must guard Swatinem/rust-cache with runner.environment == 'github-hosted'`,
      );
    }
  }
  assert.ok(checked >= 2, `expected at least 2 own-mac jobs checked, got ${checked}`);
});
