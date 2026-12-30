import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { existsSync } from "node:fs";
import { readFile } from "node:fs/promises";
import path from "node:path";
import { test } from "node:test";

const scriptPath = path.join(import.meta.dirname, "build-macos-native.mjs");
const repoRoot = path.resolve(import.meta.dirname, "..", "..");

// On a Mac the script compiles, so only a non-Mac host can pin the no-op.
test(
  "build-macos-native exits before swiftc off macOS",
  {
    skip: process.platform === "darwin",
  },
  () => {
    const result = spawnSync(process.execPath, [scriptPath], { encoding: "utf8" });
    assert.equal(result.status, 0, result.stderr);
    assert.equal(result.stdout, "");
  },
);

test("every Swift helper the build script compiles is in the tree", async () => {
  const source = await readFile(scriptPath, "utf8");
  assert.match(source, /process\.platform !== "darwin"/);
  const sources = [...source.matchAll(/sources: \["([^"]+)"\]/g)].map((match) => match[1]);
  assert.deepEqual(sources, ["engine-menu-bar.swift"]);
  for (const name of sources)
    assert.equal(existsSync(path.join(repoRoot, "runtime", "native", "macos", name)), true, name);
});

test("the macOS product build compiles the Engine and the mundus-server CLI", async () => {
  // The CLI ships inside Mundus.app (package-macos-dmg.mjs stages it into
  // Contents/MacOS), so build-mac must produce the binary; a missing bin
  // target fails the cargo build loudly instead of shipping a stale one.
  const source = await readFile(scriptPath, "utf8");
  const bins = [...source.matchAll(/"--bin",\s*\n?\s*"([^"]+)"/g)].map((match) => match[1]);
  assert.deepEqual(bins, ["mundus-engine", "mundus-server"]);
  assert.match(source, /releaseBuildIdentity\(cortexRoot\)/);
});
