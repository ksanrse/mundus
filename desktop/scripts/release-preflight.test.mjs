import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { readFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import path from "node:path";
import { test } from "node:test";
import {
  assertBuildingFromMain,
  assertVersionIsPublishable,
  ensureCleanSource,
  resolvePreflightArgs,
  runReleasePreflight,
} from "./release-preflight.mjs";

test("resolvePreflightArgs reads --platform and never another flag token", () => {
  assert.equal(resolvePreflightArgs(["--platform", "win"], {}).platform, "win");
  assert.equal(resolvePreflightArgs(["--local"], {}).platform, undefined);
});

test("missing --platform is rejected as unknown platform", async () => {
  const { platform } = resolvePreflightArgs(["--local"], {});
  await assert.rejects(() => runReleasePreflight({ platform, local: true }), /Unknown platform/);
});

test("the release BOM is derived, never passed in", async () => {
  const source = await readFile(path.join(import.meta.dirname, "release-preflight.mjs"), "utf8");
  assert.match(source, /deriveReleaseBom\(/);
  assert.doesNotMatch(source, /--bom|RELEASE_BOM|bomPath/);
});

test("resolvePreflightArgs recognizes --local and MUNDUS_RELEASE_LOCAL (KOS-233)", () => {
  assert.equal(resolvePreflightArgs(["--platform", "win", "--local"], {}).local, true);
  assert.equal(
    resolvePreflightArgs(["--platform", "win"], { MUNDUS_RELEASE_LOCAL: "1" }).local,
    true,
  );
  assert.equal(resolvePreflightArgs(["--platform", "win"], {}).local, false);
});

test("assertBuildingFromMain rejects any branch other than main (KOS-233)", () => {
  assert.throws(
    () => assertBuildingFromMain("/repo", () => "kos-233-single-channel"),
    /must run from main HEAD \(current branch: kos-233-single-channel\)/,
  );
  assert.doesNotThrow(() => assertBuildingFromMain("/repo", () => "main"));
});

test("assertVersionIsPublishable requires a strictly newer version than the latest tag (KOS-233)", async () => {
  const fetchImpl = async () => ({ ok: true, json: async () => [{ tag_name: "v0.9.38" }] });
  await assert.rejects(
    () => assertVersionIsPublishable({ platform: "win", version: "0.9.38", fetchImpl }),
    /must be greater than the latest published 0\.9\.38/,
  );
  await assert.rejects(
    () => assertVersionIsPublishable({ platform: "win", version: "0.9.37", fetchImpl }),
    /must be greater than the latest published/,
  );
  await assert.doesNotReject(() =>
    assertVersionIsPublishable({ platform: "win", version: "0.9.39", fetchImpl }),
  );
});

// A release repo that exists but has never published has no baseline to beat,
// so any version is publishable. Only the list endpoint can tell this apart
// from a missing repo (which stays a hard error).
test("assertVersionIsPublishable passes when the repo has no releases yet", async () => {
  const fetchImpl = async (url) => {
    assert.equal(url, "https://api.github.com/repos/makekosmos/cortex/releases?per_page=100");
    return { ok: true, json: async () => [] };
  };
  await assert.doesNotReject(() =>
    assertVersionIsPublishable({ platform: "win", version: "0.10.1", fetchImpl }),
  );
});

test("mac publishability consults cortex and allows the same product version (KOS-349)", async () => {
  const seen = [];
  const fetchImpl = async (url) => {
    seen.push(url);
    return { ok: true, json: async () => [{ tag_name: "v0.10.4" }] };
  };
  await assert.doesNotReject(() =>
    assertVersionIsPublishable({ platform: "mac", version: "0.10.4", fetchImpl }),
  );
  await assert.rejects(
    () => assertVersionIsPublishable({ platform: "mac", version: "0.10.3", fetchImpl }),
    /must be greater than or equal to the latest published 0\.10\.4 on makekosmos\/cortex/,
  );
  assert.deepEqual(seen, [
    "https://api.github.com/repos/makekosmos/cortex/releases?per_page=100",
    "https://api.github.com/repos/makekosmos/cortex/releases?per_page=100",
  ]);
});

test("linux server publishability allows the same product version like mac (KOS-233)", async () => {
  const fetchImpl = async () => ({ ok: true, json: async () => [{ tag_name: "v0.10.4" }] });
  await assert.doesNotReject(() =>
    assertVersionIsPublishable({ platform: "linux", version: "0.10.4", fetchImpl }),
  );
  await assert.rejects(
    () => assertVersionIsPublishable({ platform: "linux", version: "0.10.3", fetchImpl }),
    /must be greater than or equal to the latest published 0\.10\.4 on makekosmos\/cortex/,
  );
});

test("mac preflight derives a BOM and skips the Windows engine check", async () => {
  const source = await readFile(path.join(import.meta.dirname, "release-preflight.mjs"), "utf8");
  assert.match(source, /if \(platform === "win"\) verifyEngineArtifact/);
  assert.doesNotMatch(source, /if \(platform === "mac"\) return/);
});

test("assertVersionIsPublishable surfaces a clear error when the check is unreachable (KOS-233)", async () => {
  const fetchImpl = async () => ({ ok: false, status: 503 });
  await assert.rejects(
    () => assertVersionIsPublishable({ platform: "win", version: "9.9.9", fetchImpl }),
    /pass --local/,
  );
});

test("ensureCleanSource includes git status when the tree is dirty", () => {
  const dir = mkdtempSync(path.join(tmpdir(), "clean-source-"));
  try {
    execFileSync("git", ["init"], { cwd: dir });
    execFileSync("git", ["config", "user.name", "test"], { cwd: dir });
    execFileSync("git", ["config", "user.email", "t@example.invalid"], { cwd: dir });
    execFileSync("git", ["config", "commit.gpgsign", "false"], { cwd: dir });
    execFileSync("git", ["config", "core.hooksPath", "/dev/null"], { cwd: dir });
    writeFileSync(path.join(dir, "README"), "ok\n");
    execFileSync("git", ["add", "README"], { cwd: dir });
    execFileSync("git", ["commit", "-m", "init"], { cwd: dir });
    assert.doesNotThrow(() => ensureCleanSource(dir));
    writeFileSync(path.join(dir, "README"), "dirty\n");
    assert.throws(
      () => ensureCleanSource(dir),
      /release builds require a clean tracked and source worktree\n[\s\S]*README/,
    );
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("preflight still requires a clean worktree unless told otherwise", async () => {
  const source = await readFile(path.join(import.meta.dirname, "release-preflight.mjs"), "utf8");
  assert.match(source, /if \(!local && requireCleanSource\) ensureCleanSource\(\)/);
  assert.match(source, /requireCleanSource = true/);
});
