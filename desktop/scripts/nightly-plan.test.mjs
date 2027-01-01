import assert from "node:assert/strict";
import { test } from "node:test";
import {
  classifyMundusFile,
  mergeNightlyState,
  nextNightlyNumber,
  parseRequestedPlatforms,
  platformManifestFile,
  releaseTagForVersion,
  selectNightlyPlatforms,
} from "./nightly-plan.mjs";

const BASE = "a".repeat(40);
const WIN_SHA = "b".repeat(40);
const HEAD = "c".repeat(40);

test("classifyMundusFile routes platform-specific, desktop-only, shared, and ignored paths", () => {
  assert.deepEqual(classifyMundusFile("README.md"), []);
  assert.deepEqual(classifyMundusFile("docs/profiling/bench.md"), []);
  assert.deepEqual(classifyMundusFile("core/crates/store/src/foo_tests.rs"), []);
  assert.deepEqual(classifyMundusFile("desktop/build/installer.nsi"), ["win"]);
  assert.deepEqual(classifyMundusFile("desktop/scripts/defender-gate.mjs"), ["win"]);
  assert.deepEqual(classifyMundusFile("desktop/scripts/package-macos-dmg.mjs"), ["mac"]);
  assert.deepEqual(classifyMundusFile("manager/macos/TrayHelper.swift"), ["mac"]);
  assert.deepEqual(classifyMundusFile("desktop/scripts/build-server-tarball.mjs"), ["linux"]);
  assert.deepEqual(classifyMundusFile("manager/ui/App.tsx"), ["win", "mac"]);
  assert.deepEqual(classifyMundusFile("core/crates/store/src/snapshot.rs"), [
    "win",
    "mac",
    "linux",
  ]);
});

test("selectNightlyPlatforms diffs each platform from its own last nightly SHA", () => {
  const state = {
    schema: "mundus-nightly-state",
    schema_version: 1,
    base: "0.13.0",
    number: 3,
    platforms: {
      win: {
        sha: WIN_SHA,
        version: "0.13.0-nightly.3",
        assets: ["Mundus-Setup-0.13.0-nightly.3.exe"],
      },
      mac: { sha: HEAD, version: "0.13.0-nightly.3", assets: ["Mundus-0.13.0-nightly.3.dmg"] },
      linux: {
        sha: HEAD,
        version: "0.13.0-nightly.3",
        assets: ["mundus-server-0.13.0-nightly.3-linux-x86_64.tar.gz"],
      },
    },
  };
  const selected = selectNightlyPlatforms({
    requested: "auto",
    state,
    fallbackCommit: BASE,
    head: HEAD,
    changedFilesSince: (from) => (from === WIN_SHA ? ["desktop/build/installer.nsi"] : []),
  });
  assert.deepEqual(selected, ["win"]);

  assert.deepEqual(
    selectNightlyPlatforms({
      requested: "mac",
      state,
      fallbackCommit: BASE,
      head: HEAD,
      changedFilesSince: () => [],
    }),
    ["mac"],
  );
  assert.deepEqual(parseRequestedPlatforms("all"), ["win", "mac", "linux"]);
  assert.throws(() => parseRequestedPlatforms("android"), /unknown --platforms/);
});

test("nextNightlyNumber uses both nightly-state.json and legacy git tags without creating tags", () => {
  assert.equal(nextNightlyNumber("0.13.0", null, []), "0.13.0-nightly.1");
  assert.equal(
    nextNightlyNumber("0.13.0", { base: "0.13.0", number: 6 }, ["v0.13.0-nightly.2"]),
    "0.13.0-nightly.7",
  );
  assert.equal(nextNightlyNumber("0.13.1", { base: "0.13.0", number: 6 }, []), "0.13.1-nightly.1");
});

test("mergeNightlyState preserves untouched platforms and reports only superseded assets", () => {
  const first = mergeNightlyState(null, {
    version: "0.13.0-nightly.1",
    platform: "win",
    sha: WIN_SHA,
    assets: ["Mundus-Setup-0.13.0-nightly.1.exe"],
  });
  assert.deepEqual(first.staleAssets, []);
  const second = mergeNightlyState(first.state, {
    version: "0.13.0-nightly.1",
    platform: "mac",
    sha: WIN_SHA,
    assets: ["Mundus-0.13.0-nightly.1.dmg"],
  });
  assert.deepEqual(second.staleAssets, []);
  const third = mergeNightlyState(second.state, {
    version: "0.13.0-nightly.2",
    platform: "mac",
    sha: HEAD,
    assets: ["Mundus-0.13.0-nightly.2.dmg"],
  });
  assert.deepEqual(third.staleAssets, ["Mundus-0.13.0-nightly.1.dmg"]);
  assert.equal(third.state.platforms.win.version, "0.13.0-nightly.1");
  assert.equal(third.state.platforms.mac.version, "0.13.0-nightly.2");
  assert.equal(third.state.number, 2);
});

test("releaseTagForVersion and platformManifestFile keep stable tags and rolling nightly separate", () => {
  assert.equal(releaseTagForVersion("0.12.3"), "v0.12.3");
  assert.equal(releaseTagForVersion("0.12.4-nightly.1"), "nightly");
  assert.equal(platformManifestFile("win"), "manifest-win.json");
  assert.equal(platformManifestFile("mac"), "manifest-mac.json");
  assert.equal(platformManifestFile("linux"), "manifest-linux.json");
});
