import assert from "node:assert/strict";
import { existsSync, mkdtempSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import os from "node:os";
import path from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";
import {
  effectiveCargoTargetDir,
  acquireBuildLock,
  cleanBuildIntermediates,
  RUNTIME_BINARIES,
  stageRuntimeBinaries,
} from "./runtime-staging.mjs";
import { MUNDUS_CORE_SOURCE, MUNDUS_CORE_SOURCE_DIR } from "./kernel-source.mjs";

const shellRoot = fileURLToPath(new URL("..", import.meta.url));
const cortexRoot = path.resolve(shellRoot, "..");

test("non-default Cargo runtime is the one mapped into the Windows package", () => {
  assert.deepEqual(RUNTIME_BINARIES, ["mundus-engine"]);
  assert.equal(existsSync(path.join(cortexRoot, "core", ".git")), false);
  assert.equal(MUNDUS_CORE_SOURCE, "core/crates/kernel");
  assert.equal(MUNDUS_CORE_SOURCE_DIR, path.join(cortexRoot, "core", "crates", "kernel"));

  const root = mkdtempSync(path.join(os.tmpdir(), "mundus-runtime-stage-"));
  try {
    const configured = path.join(root, "alternate-cargo-target");
    const releaseDir = path.join(configured, "release");
    const stageDir = path.join(root, "stage");
    mkdirSync(releaseDir, { recursive: true });
    for (const binary of RUNTIME_BINARIES) {
      writeFileSync(path.join(releaseDir, `${binary}.exe`), `fresh:${binary}`);
    }

    assert.equal(effectiveCargoTargetDir(shellRoot, cortexRoot, configured), configured);
    stageRuntimeBinaries(releaseDir, stageDir, "win32");

    const backendBuild = readFileSync(path.join(shellRoot, "scripts", "build-backend.mjs"), "utf8");
    const desktopBuild = readFileSync(path.join(shellRoot, "scripts", "build-desktop.mjs"), "utf8");
    assert.match(backendBuild, /let engineVersion = null/);
    assert.match(backendBuild, /if \(engineVersion\) console\.log/);
    // KOS-233: Engine is always built from this same tree/commit, never a
    // separate `MUNDUS_ENGINE_RELEASE` line downloaded from a publish step.
    assert.doesNotMatch(backendBuild, /MUNDUS_ENGINE_RELEASE/);
    assert.doesNotMatch(backendBuild, /engine-version\.json/);
    // The NSIS staging in build-desktop.mjs maps the unpacked engine payload
    // (manifest + exe) into resources/engine/ (KOS-306).
    assert.match(desktopBuild, /engine-manifest\.json/);
    assert.match(desktopBuild, /mundus-engine\.exe/);
    assert.doesNotMatch(desktopBuild, /Mundus-Engine\.zip/);
    assert.equal(
      readFileSync(path.join(stageDir, "mundus-engine.exe"), "utf8"),
      "fresh:mundus-engine",
    );
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
});

test("build retention clears only disposable next outputs and protects active builds", () => {
  const root = mkdtempSync(path.join(os.tmpdir(), "mundus-runtime-stage-"));
  try {
    mkdirSync(path.join(root, ".tmp", "runtime.next"), { recursive: true });
    mkdirSync(path.join(root, ".tmp", "engine.next"), { recursive: true });
    mkdirSync(path.join(root, ".tmp", "cli.next"), { recursive: true });
    writeFileSync(path.join(root, ".tmp", "runtime.next", "stale"), "stale");
    cleanBuildIntermediates(root);
    assert.equal(existsSync(path.join(root, ".tmp", "runtime.next")), false);
    assert.equal(existsSync(path.join(root, ".tmp", "cli.next")), false);
    const release = acquireBuildLock(root);
    assert.throws(() => acquireBuildLock(root), /build already active/);
    release();
    assert.equal(existsSync(path.join(root, ".tmp", "build.active.lock")), false);
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
});
