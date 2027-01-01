import assert from "node:assert/strict";
import { mkdir, mkdtemp, readdir, readFile, rm, writeFile } from "node:fs/promises";
import os from "node:os";
import path from "node:path";
import { spawnSync } from "node:child_process";
import { test } from "node:test";

const scripts = path.join(import.meta.dirname);

test("release builds materialize runtime before preflight", async () => {
  // The build order lives in the justfile recipe, line by line; the test reads
  // the recipe rather than any script table, because there is no manifest.
  const justfile = await readFile(path.join(scripts, "..", "..", "justfile"), "utf8");
  const recipe = (name) => {
    const body = new RegExp(`^${name}:\\n((?:[ \\t]+.*\\n)+)`, "m").exec(justfile);
    assert.ok(body, `justfile recipe ${name}`);
    return body[1].split("\n").filter(Boolean);
  };
  const at = (lines, script) => lines.findIndex((line) => line.includes(script));
  const build = recipe("build");
  const packageDir = recipe("package-dir");
  for (const lines of [build, packageDir])
    assert.ok(at(lines, "build-backend.mjs") < at(lines, "release-preflight.mjs"));
  // Swift helpers run on the release `build` chain and no-op off macOS.
  // package-dir stays the Windows staging recipe and does not grow a mac step.
  assert.ok(at(build, "build-macos-native.mjs") > at(build, "release-preflight.mjs"));
  assert.ok(at(build, "build-macos-native.mjs") < at(build, "build-package-components.mjs"));
  assert.equal(
    packageDir.some((line) => line.includes("build-macos-native.mjs")),
    false,
  );
  // Preflight must run before the Manager build — both markers
  // must actually be present for the comparison to mean anything.
  const component = await readFile(path.join(scripts, "build-package-components.mjs"), "utf8");
  const pre = component.indexOf("release-preflight");
  const manager = component.indexOf("packageManager(");
  assert.ok(pre >= 0 && manager >= 0 && pre < manager);
});

test("release build rejects a stale --bom flag before invoking makensis", async () => {
  const dir = await mkdtemp(path.join(os.tmpdir(), "mundus-preflight-"));
  const marker = path.join(dir, "builder-called");
  const result = spawnSync(
    process.execPath,
    [path.join(scripts, "build-desktop.mjs"), "--platform", "win", "--bom", "bom.json", "--local"],
    {
      cwd: path.join(scripts, ".."),
      encoding: "utf8",
      env: { ...process.env, MUNDUS_NSIS_DIR: marker },
    },
  );
  assert.notEqual(result.status, 0);
  assert.match(result.stderr, /Unknown argument "--bom"/);
  await assert.rejects(readFile(marker));
});

test("publish does not re-check a clean worktree after the build", async () => {
  const publish = await readFile(path.join(scripts, "publish-release.mjs"), "utf8");
  assert.match(publish, /requireCleanSource:\s*false/);
});

test("publish is a receipt consumer and never invokes build or package", async () => {
  const publish = (await readFile(path.join(scripts, "publish-release.mjs"), "utf8")).replaceAll(
    "\r\n",
    "\n",
  );
  assert.doesNotMatch(publish, /electron-builder|build-package-components|bun run build/);
  assert.match(publish, /verifyReceiptArtifacts/);
  assert.match(publish, /assertExactArtifactSet/);
  assert.match(publish, /assertReceiptMatchesBom/);
  assert.match(publish, /"release",\n        "create"/);
  assert.ok(publish.indexOf("if (dryRun) return") < publish.lastIndexOf("duplicateRelease("));
  const createAt = publish.indexOf('"release",\n        "create"');
  assert.ok(publish.indexOf("if (dryRun) return") < createAt);
  assert.ok(createAt < publish.lastIndexOf("verify-release-channel.mjs"));
});

// The only publish target is makekosmos/cortex; the KOS-304 bridge flag is
// gone and must fail fast rather than silently publish cortex-only.
test("publish targets: the removed --also-bridge-repo flag dies", async () => {
  const publish = await readFile(path.join(scripts, "publish-release.mjs"), "utf8");
  assert.match(publish, /also-bridge-repo.*removed/s);
});

// The duplicate-release probe runs before the release create so an existing
// tag fails before anything is published.
test("the duplicate-release probe runs before the create", async () => {
  const publish = await readFile(path.join(scripts, "publish-release.mjs"), "utf8");
  const probes = publish.indexOf("duplicateRelease(repository, version)");
  const create = publish.indexOf('"release",\n        "create"');
  assert.ok(probes >= 0 && create > probes);
});

// The nightly job must authenticate with only its own GITHUB_TOKEN: no
// Actions secrets, no credential-helper PAT plumbing, and contents: write on
// the release job for the tag push and release creation.
test("the nightly workflow carries no PAT secrets", async () => {
  const workflow = await readFile(
    path.join(scripts, "..", "..", ".github", "workflows", "nightly-release.yml"),
    "utf8",
  );
  assert.doesNotMatch(workflow, /secrets\./);
  assert.doesNotMatch(workflow, /credential\.helper|persist-credentials:\s*false/);
  assert.match(workflow, /permissions:\s*\n\s*contents: write/);
  assert.match(workflow, /github\.token/);
});

test("duplicate release guard fails closed", async () => {
  const { duplicateRelease } = await import("./publish-release.mjs");
  const missing = () => ({ status: 1, stdout: "", stderr: "release not found" });
  assert.doesNotThrow(() => duplicateRelease("makekosmos/cortex", "1.2.3", missing));
  assert.throws(
    () => duplicateRelease("makekosmos/cortex", "1.2.3", () => ({ status: 0 })),
    /already exists/,
  );
  assert.throws(
    () =>
      duplicateRelease("makekosmos/cortex", "1.2.3", () => ({
        status: 1,
        stdout: "",
        stderr: "authentication failed",
      })),
    /failed closed/,
  );
});

test("receipt validation rejects mutation and stale inputs", async () => {
  const { createReceipt, verifyReceiptArtifacts, assertReceiptMatchesBom, normalizeArtifactPath } =
    await import("./release-receipt.mjs");
  const dir = await mkdtemp(path.join(os.tmpdir(), "mundus-receipt-"));
  const artifact = path.join(dir, "installer.exe");
  await writeFile(artifact, "good");
  const bom = {
    digest: "a".repeat(64),
    value: {
      id: "mundus-desktop-1.2.3-win",
      source: {
        toolchain: { node: "1.0.0", rust: "1.0.0", target: "x" },
      },
      compatibility: { engine_api: "1.0.0" },
    },
  };
  const current = { platform: "win", version: "1.2.3", currentCommit: "1".repeat(40), bom };
  const receipt = await createReceipt({ ...current, outputDir: dir, files: [artifact] });
  assert.equal((await verifyReceiptArtifacts(receipt, dir)).length, 1);
  assert.doesNotThrow(() => assertReceiptMatchesBom(receipt, current));
  for (const stale of [
    { ...current, version: "1.2.4" },
    { ...current, currentCommit: "2".repeat(40) },
    { ...current, bom: { ...bom, digest: "b".repeat(64) } },
  ])
    assert.throws(() => assertReceiptMatchesBom(receipt, stale), /stale/);
  receipt.inputs.pins.toolchain.node = "9.9.9";
  assert.throws(() => assertReceiptMatchesBom(receipt, current), /stale/);
  receipt.inputs.pins.toolchain.node = "1.0.0";
  await writeFile(artifact, "mutated");
  await assert.rejects(() => verifyReceiptArtifacts(receipt, dir), /hash|size|mutation/i);
  assert.throws(() => normalizeArtifactPath("./installer.exe"), /canonical/i);
  assert.throws(() => normalizeArtifactPath("installer/../installer.exe"), /canonical/i);
  assert.throws(() => normalizeArtifactPath("installer\\alias.exe"), /canonical/i);
});

test("publish uploads installer + manifest.json and never provenance/receipt (KOS-350)", async () => {
  const publish = await readFile(path.join(scripts, "publish-release.mjs"), "utf8");
  assert.match(publish, /publishAssetPaths/);
  assert.doesNotMatch(publish, /release-provenance\.json/);
  assert.match(publish, /RELEASE_MANIFEST_FILE/);
  assert.match(publish, /mergeReleaseManifest/);
  assert.match(publish, /"release", "upload"/);
});

async function publishDir(platform, names) {
  const dir = await mkdtemp(path.join(os.tmpdir(), `mundus-publish-${platform}-`));
  for (const name of names) await writeFile(path.join(dir, name), name);
  return dir;
}

test("publish set is the installer + manifest.json, nothing else", async () => {
  const { publishAssetPaths } = await import("./publish-release.mjs");
  const names = (files) => files.map((file) => path.basename(file));
  const win = await publishDir("win", ["Mundus-Setup-1.2.3.exe", "manifest.json", "extra.json"]);
  assert.deepEqual(
    names(publishAssetPaths({ platform: "win", version: "1.2.3", outputDir: win })),
    ["Mundus-Setup-1.2.3.exe", "manifest.json"],
  );
  const mac = await publishDir("mac", ["Mundus-1.2.3.dmg", "manifest.json"]);
  const merged = path.join(mac, "publish-manifest", "manifest.json");
  await mkdir(path.dirname(merged));
  await writeFile(merged, "{}");
  const macArgs = { platform: "mac", version: "1.2.3", outputDir: mac };
  const macFiles = publishAssetPaths({ ...macArgs, manifestPath: merged });
  assert.deepEqual(names(macFiles), ["Mundus-1.2.3.dmg", "manifest.json"]);
  assert.equal(macFiles[1], merged);
  await rm(path.join(mac, "Mundus-1.2.3.dmg"));
  assert.throws(() => publishAssetPaths(macArgs), /missing publish artifact/);
  const linux = await publishDir("linux", [
    "mundus-server-1.2.3-linux-x86_64.tar.gz",
    "manifest.json",
  ]);
  assert.deepEqual(
    names(publishAssetPaths({ platform: "linux", version: "1.2.3", outputDir: linux })),
    ["mundus-server-1.2.3-linux-x86_64.tar.gz", "manifest.json"],
  );
  await rm(win, { recursive: true, force: true });
  await rm(mac, { recursive: true, force: true });
  await rm(linux, { recursive: true, force: true });
});

test("fetchReleaseManifest returns null without the asset and fails closed on gh errors", async () => {
  const { fetchReleaseManifest } = await import("./publish-release.mjs");
  const view = (assets) => ({ status: 0, stdout: JSON.stringify({ assets }), stderr: "" });
  assert.equal(
    fetchReleaseManifest("makekosmos/cortex", "1.2.3", () =>
      view([{ name: "Mundus-1.2.3.dmg", id: 1 }]),
    ),
    null,
  );
  assert.throws(
    () =>
      fetchReleaseManifest("makekosmos/cortex", "1.2.3", () => ({
        status: 1,
        stdout: "",
        stderr: "HTTP 500",
      })),
    /cannot read release/,
  );
  const calls = [];
  const run = (cmd, args) => {
    calls.push(args.join(" "));
    if (args.includes("Accept: application/octet-stream"))
      return { status: 0, stdout: "{}", stderr: "" };
    return view([{ name: "manifest.json", id: 42 }]);
  };
  assert.throws(() => fetchReleaseManifest("makekosmos/cortex", "1.2.3", run), /schema/);
  assert.ok(calls.some((line) => line.endsWith("releases/assets/42")));
});

test("RELEASE_REPOS.mac points at cortex, not desktop-mac (KOS-349)", async () => {
  const { RELEASE_REPOS, releaseTarget } = await import("./release-repos.mjs");
  assert.equal(RELEASE_REPOS.win, "makekosmos/cortex");
  assert.equal(RELEASE_REPOS.mac, "makekosmos/cortex");
  assert.equal(RELEASE_REPOS.linux, "makekosmos/cortex");
  assert.equal(releaseTarget("mac").manifestFile, "manifest.json");
  assert.equal(releaseTarget("linux").manifestFile, "manifest.json");
  assert.notEqual(RELEASE_REPOS.mac, "makekosmos/desktop-mac");
});

test("nightly mac job does not gate the Windows release job (KOS-349)", async () => {
  const workflow = await readFile(
    path.join(scripts, "..", "..", ".github", "workflows", "nightly-release.yml"),
    "utf8",
  );
  assert.match(workflow, /release-mac:/);
  assert.match(workflow, /needs: \[plan\]/);
  // Windows release must not need release-mac.
  const winBlock = workflow.split("release-mac:")[0];
  assert.match(winBlock, /needs: \[plan, smoke\]/);
  assert.doesNotMatch(winBlock, /release-mac/);
});

// package-macos-dmg.mjs copies desktop/.tmp/native/macos/engine-menu-bar with
// no guard, so the job that stages the bundle must have compiled the Swift
// helper first. The 12 December nightly died at staging (FATAL: ENOENT
// engine-menu-bar) because the step ran `just build-native`, which builds only
// the Engine and Manager; `just build-mac` is the recipe that also runs
// build-macos-native.mjs.
test("nightly mac job builds the Swift tray helper its bundle requires", async () => {
  const workflow = await readFile(
    path.join(scripts, "..", "..", ".github", "workflows", "nightly-release.yml"),
    "utf8",
  );
  const buildStep = workflow.split("release-mac:")[1].split("publish-mac:")[0];
  assert.match(buildStep, /just build-mac\b/);
  assert.doesNotMatch(buildStep, /just build-native\b/);
});

// The mac build/publish split: the macOS runner only builds the DMG and
// uploads desktop/release/*; a Linux publish-mac job starts after `release`
// (needs replaces the old in-job manifest.json poll, KOS-349/KOS-350) and
// runs the publish — so the Mac never idles waiting on Windows.
test("nightly mac publish runs on Linux after the Windows release (KOS-350)", async () => {
  const workflow = await readFile(
    path.join(scripts, "..", "..", ".github", "workflows", "nightly-release.yml"),
    "utf8",
  );
  const macBlock = workflow.split("release-mac:")[1];
  assert.match(macBlock, /upload-artifact/);
  assert.doesNotMatch(macBlock.split("publish-mac:")[0], /run:.*publish-release/);
  const publishBlock = workflow.split("publish-mac:")[1];
  assert.match(publishBlock, /needs: \[plan, release, release-mac\]/);
  assert.match(publishBlock, /runs-on: ubuntu-latest/);
  assert.match(publishBlock, /name: release-mac/);
  assert.match(publishBlock, /publish-release\.mjs --platform mac/);
});

// The Linux server publish mirrors the mac publish pattern: a cheap Linux
// runner starts after `release` (Windows created the release + manifest.json)
// and after `release-linux-server` (the tarball + manifest + receipt handoff),
// then merges platforms.linux into the release manifest.
test("nightly Linux server publish runs after the Windows release (KOS-350)", async () => {
  const workflow = await readFile(
    path.join(scripts, "..", "..", ".github", "workflows", "nightly-release.yml"),
    "utf8",
  );
  const publishBlock = workflow.split("publish-linux-server:")[1];
  assert.ok(publishBlock, "publish-linux-server job exists");
  assert.match(publishBlock, /needs: \[plan, release, release-linux-server, publish-mac\]/);
  assert.match(publishBlock, /runs-on: ubuntu-latest/);
  assert.match(publishBlock, /name: release-linux-server/);
  assert.match(publishBlock, /publish-release\.mjs --platform linux/);
  assert.match(publishBlock, /just verify-channel-linux/);
  // The build job uploads the tarball + manifest + receipt for the handoff.
  const buildBlock = workflow.split("release-linux-server:")[1].split("publish-linux-server:")[0];
  assert.match(buildBlock, /desktop\/release\/manifest\.json/);
  assert.match(buildBlock, /desktop\/release\/release-receipt\.v2\.json/);
});

// Publishing replaces manifest.json in the release, so two publish jobs side by
// side lose one of the writes (v0.12.3: HTTP 404 on Linux). Order them, without
// letting one platform's failure take the other's publish with it.
test("publish jobs never write the release at the same time", async () => {
  const workflow = (
    await readFile(
      path.join(scripts, "..", "..", ".github", "workflows", "nightly-release.yml"),
      "utf8",
    )
  ).replaceAll("\r\n", "\n");
  const [, ...parts] = workflow.split("\njobs:\n")[1].split(/^ {2}([\w-]+):\n/m);
  const jobs = new Map();
  for (let i = 0; i < parts.length; i += 2) jobs.set(parts[i], parts[i + 1]);
  const needs = (id) => /^ {4}needs: \[?([^\]\n]*)\]?$/m.exec(jobs.get(id))?.[1].split(", ") ?? [];
  const after = (id, other) => needs(id).some((need) => need === other || after(need, other));
  const writers = [...jobs.keys()].filter((id) =>
    /publish-release\.mjs(?![^\n]*--dry-run)/.test(jobs.get(id)),
  );
  assert.deepEqual(writers, ["release", "publish-mac", "publish-linux-server"]);
  for (const [i, first] of writers.entries())
    for (const second of writers.slice(i + 1))
      assert.ok(after(second, first), `${second} must run after ${first}`);

  const condition = /^ {4}if: >-\n((?: {6}.*\n)+)/m.exec(jobs.get("publish-linux-server"))[1];
  const runs = new Function(
    "needs",
    "cancelled",
    `return ${condition.replace(/needs\.([\w-]+)/g, 'needs["$1"]')};`,
  );
  const linux = (results, cancelled = false) =>
    runs(
      {
        plan: { outputs: { release: "true" } },
        release: { result: "success" },
        "release-linux-server": { result: "success" },
        "publish-mac": { result: "success" },
        ...results,
      },
      () => cancelled,
    );
  for (const result of ["success", "failure", "skipped"])
    assert.equal(linux({ "publish-mac": { result } }), true, `publish-mac ${result}`);
  assert.equal(linux({ release: { result: "failure" } }), false);
  assert.equal(linux({ "release-linux-server": { result: "failure" } }), false);
  assert.equal(linux({}, true), false);
});

// A runner image carries no `just`, so a job that invokes a recipe must install
// it first; otherwise the step dies with exit 127 (command not found). publish-mac
// ran `just verify-channel-mac` with only setup-node and stayed red every night
// after the assets were already published — the release was fine, the check
// could not start. The guard is per job, not per file: one job's setup-just
// does not reach another job on a different runner.
test("every job that runs a just recipe installs just", async () => {
  const dir = path.join(scripts, "..", "..", ".github", "workflows");
  const files = (await readdir(dir)).filter((name) => name.endsWith(".yml"));
  assert.ok(files.length > 0, "expected workflows to check");
  let checked = 0;
  for (const file of files) {
    // Comments name recipes (`just verify-channel-mac`) without invoking them.
    const workflow = (await readFile(path.join(dir, file), "utf8")).replace(/^\s*#.*$/gm, "");
    const body = workflow.split(/^jobs:$/m)[1];
    if (!body) continue;
    // Job names are the only keys at two-space indentation inside `jobs:`.
    for (const job of body.split(/^  (?=[a-z0-9-]+:$)/m)) {
      if (!/(?:^|\s)just\s+[a-z]/.test(job)) continue;
      checked += 1;
      const name = job.slice(0, job.indexOf(":"));
      assert.match(
        job,
        /extractions\/setup-just/,
        `${file} job ${name} runs a just recipe without installing just`,
      );
    }
  }
  assert.ok(checked > 0, "expected at least one job to run a just recipe");
});

// Smoke builds a detached SHA; `just build` runs release-preflight, which
// refuses any ref other than branch `main`. Nightly reuses that smoke-built
// `win-release` bundle instead of compiling the Windows installer twice.
test("installer-smoke emit_release checks out main and nightly reuses win-release", async () => {
  const workflowsDir = path.join(scripts, "..", "..", ".github", "workflows");
  const smoke = await readFile(path.join(workflowsDir, "installer-smoke.yml"), "utf8");
  assert.match(smoke, /emit_release:/);
  assert.match(smoke, /git checkout -B main[\s\S]*?just build/);
  assert.match(smoke, /verify-build-info\.mjs official/);
  assert.match(
    smoke,
    /name: win-release[\s\S]*?desktop\/release\/[\s\S]*?desktop\/\.tmp\/engine\.next\/engine-manifest\.json[\s\S]*?include-hidden-files: true/,
  );

  const nightly = await readFile(path.join(workflowsDir, "nightly-release.yml"), "utf8");
  const smokeCall = nightly.split("\n  smoke:\n")[1].split("\n  release:\n")[0];
  assert.match(smokeCall, /emit_release:.*channel == 'nightly'/);
  const winRelease = nightly.split("\n  release:\n")[1].split("\n  release-mac:\n")[0];
  assert.match(winRelease, /name: win-release\s+path: desktop\n/);
  assert.match(winRelease, /Build installer[\s\S]*?channel != 'nightly'/);

  const macRelease = nightly.split("\n  release-mac:\n")[1].split("\n  publish-mac:\n")[0];
  assert.match(macRelease, /runs-on:.*own-mac.*macos-15/);
  assert.match(nightly, /own-runner-guard:[\s\S]*?JOB: release-mac/);
});
