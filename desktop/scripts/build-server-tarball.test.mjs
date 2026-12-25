import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { mkdir, mkdtemp, readFile, writeFile } from "node:fs/promises";
import { existsSync } from "node:fs";
import os from "node:os";
import path from "node:path";
import { test } from "node:test";
import {
  buildServerTarball,
  hasServerBinTarget,
  serverTarballStem,
} from "./build-server-tarball.mjs";

// Behavior tests for the reproducible server tarball. The fixture root mirrors
// the real payload files (installer + unit are copied from this checkout), so
// the packed bytes prove the real delivery. Tests that spawn tar/cargo run
// only on Linux — the delivery platform; the static contract tests in
// desktop/install-linux.test.mjs run everywhere.

const repoRoot = path.resolve(import.meta.dirname, "..", "..");
const COMMIT = "a".repeat(40);
const EPOCH = 1_700_000_000;
const linuxOnly = { skip: process.platform !== "linux" };

async function fixture({ withBinary = true } = {}) {
  const root = await mkdtemp(path.join(os.tmpdir(), "mundus-server-pack-"));
  await mkdir(path.join(root, "desktop", "server"), { recursive: true });
  await mkdir(path.join(root, "runtime", "crates", "engine-base", "src"), { recursive: true });
  await writeFile(
    path.join(root, "desktop", "release-versions.json"),
    JSON.stringify({ win: "0.10.0", mac: "0.10.0" }),
  );
  await writeFile(
    path.join(root, "toolchain.json"),
    JSON.stringify({ node: "24.15.0", rust: "1.100.1" }),
  );
  await writeFile(
    path.join(root, "runtime", "crates", "engine-base", "src", "protocol_version.rs"),
    'pub const API_VERSION: &str = "1.0.0";\n',
  );
  // The real payload files, so the tarball content test covers the real delivery.
  for (const [from, to] of [
    ["desktop/install-linux.sh", "desktop/install-linux.sh"],
    ["desktop/server/mundus-server.service", "desktop/server/mundus-server.service"],
  ]) {
    await writeFile(path.join(root, to), await readFile(path.join(repoRoot, from)));
  }
  if (withBinary) {
    await mkdir(path.join(root, "target", "release"), { recursive: true });
    await writeFile(path.join(root, "target", "release", "mundus-server"), "fake-server-binary\n");
  }
  return root;
}

const outDirOf = (root, name) => path.join(root, "out", name);

test("the tarball stem names the deliverable", () => {
  assert.equal(serverTarballStem("0.10.0"), "mundus-server-0.10.0-linux-x86_64");
});

test("the real workspace declares the server bin target", () => {
  assert.equal(hasServerBinTarget(repoRoot), true);
});

test("a checkout without the bin target skips or fails closed", async () => {
  const root = await fixture({ withBinary: false });
  const skipped = await buildServerTarball({
    root,
    outDir: outDirOf(root, "a"),
    commit: COMMIT,
    allowMissingBinTarget: true,
    sourceDateEpoch: EPOCH,
  });
  assert.equal(skipped.skipped, true);
  assert.equal(
    existsSync(path.join(outDirOf(root, "a"), "mundus-server-0.10.0-linux-x86_64.tar.gz")),
    false,
  );
  await assert.rejects(
    () =>
      buildServerTarball({
        root,
        outDir: outDirOf(root, "b"),
        commit: COMMIT,
        sourceDateEpoch: EPOCH,
      }),
    /no bin target named "mundus-server"/,
  );
});

test("the tarball packs the binary, installer and unit with fixed modes", linuxOnly, async () => {
  const root = await fixture();
  const outDir = outDirOf(root, "pack");
  const result = await buildServerTarball({
    root,
    outDir,
    commit: COMMIT,
    skipBuild: true,
    sourceDateEpoch: EPOCH,
  });
  assert.equal(result.skipped, false);
  assert.equal(result.version, "0.10.0");
  const file = path.join(outDir, "mundus-server-0.10.0-linux-x86_64.tar.gz");
  assert.equal(result.file, file);
  assert.ok(existsSync(file));

  // gzip header: mtime bytes (4..8) are zero — Node zlib writes a
  // deterministic header, so the pack does not depend on the wall clock.
  const packed = await readFile(file);
  assert.deepEqual([...packed.subarray(4, 8)], [0, 0, 0, 0]);

  // sha512 sidecar matches the file and is sha512sum -c compatible.
  const digest = createHash("sha512").update(packed).digest("hex");
  assert.equal(result.sha512, digest);
  const sidecar = await readFile(`${file}.sha512`, "utf8");
  assert.equal(sidecar, `${digest}  mundus-server-0.10.0-linux-x86_64.tar.gz\n`);

  // The derived server BOM rides next to the tarball.
  const bom = JSON.parse(
    await readFile(path.join(outDir, "mundus-server-bom-0.10.0-linux.json"), "utf8"),
  );
  assert.equal(bom.id, "mundus-server-0.10.0-linux");
  assert.equal(bom.source.toolchain.target, "x86_64-unknown-linux-gnu");
  assert.equal(bom.source.commit, COMMIT);

  // Entries: one top-level dir, sorted, with the staged modes.
  const listed = spawnSync("tar", ["-tzf", file], { encoding: "utf8" });
  assert.equal(listed.status, 0, listed.stderr);
  assert.deepEqual(listed.stdout.trim().split("\n"), [
    "mundus-server-0.10.0-linux-x86_64/",
    "mundus-server-0.10.0-linux-x86_64/install-linux.sh",
    "mundus-server-0.10.0-linux-x86_64/mundus-server",
    "mundus-server-0.10.0-linux-x86_64/mundus-server.service",
  ]);
  const verbose = spawnSync("tar", ["-tvzf", file], { encoding: "utf8" });
  assert.equal(verbose.status, 0, verbose.stderr);
  const modes = Object.fromEntries(
    verbose.stdout
      .trim()
      .split("\n")
      .map((line) => [line.split(/\s+/).at(-1), line.slice(0, 10)]),
  );
  assert.equal(modes["mundus-server-0.10.0-linux-x86_64/mundus-server"], "-rwxr-xr-x");
  assert.equal(modes["mundus-server-0.10.0-linux-x86_64/install-linux.sh"], "-rwxr-xr-x");
  assert.equal(modes["mundus-server-0.10.0-linux-x86_64/mundus-server.service"], "-rw-r--r--");

  // The packed binary is byte-identical to the built one.
  const extract = path.join(root, "extract");
  await mkdir(extract, { recursive: true });
  const untar = spawnSync("tar", ["-xzf", file, "-C", extract], { encoding: "utf8" });
  assert.equal(untar.status, 0, untar.stderr);
  assert.equal(
    await readFile(
      path.join(extract, "mundus-server-0.10.0-linux-x86_64", "mundus-server"),
      "utf8",
    ),
    "fake-server-binary\n",
  );
});

test("the same inputs pack byte-identical tarballs", linuxOnly, async () => {
  const root = await fixture();
  const first = await buildServerTarball({
    root,
    outDir: outDirOf(root, "one"),
    commit: COMMIT,
    skipBuild: true,
    sourceDateEpoch: EPOCH,
  });
  const second = await buildServerTarball({
    root,
    outDir: outDirOf(root, "two"),
    commit: COMMIT,
    skipBuild: true,
    sourceDateEpoch: EPOCH,
  });
  assert.equal(first.sha512, second.sha512);
  // A different epoch (a different commit time) changes the bytes — the mtime
  // pin is really applied, not ignored.
  const other = await buildServerTarball({
    root,
    outDir: outDirOf(root, "three"),
    commit: COMMIT,
    skipBuild: true,
    sourceDateEpoch: EPOCH + 60,
  });
  assert.notEqual(first.sha512, other.sha512);
});

test("a malformed commit is rejected before anything is packed", async () => {
  const root = await fixture();
  await assert.rejects(
    () =>
      buildServerTarball({
        root,
        outDir: outDirOf(root, "bad"),
        commit: "abc",
        skipBuild: true,
        sourceDateEpoch: EPOCH,
      }),
    /40-character/,
  );
});

test(
  "the build emits manifest.json + a release receipt for the publish handoff",
  linuxOnly,
  async () => {
    const root = await fixture();
    const outDir = outDirOf(root, "publish-handoff");
    const result = await buildServerTarball({
      root,
      outDir,
      commit: COMMIT,
      skipBuild: true,
      sourceDateEpoch: EPOCH,
    });
    assert.equal(result.skipped, false);

    // manifest.json carries the platforms.linux entry for the tarball.
    const manifest = JSON.parse(await readFile(path.join(outDir, "manifest.json"), "utf8"));
    assert.equal(manifest.version, "0.10.0");
    const entry = manifest.platforms.linux;
    assert.ok(entry, "manifest has a platforms.linux entry");
    assert.equal(entry.file, "mundus-server-0.10.0-linux-x86_64.tar.gz");
    assert.equal(entry.target, "x86_64-unknown-linux-gnu");
    assert.equal(entry.commit, COMMIT);

    // The receipt pins the tarball + manifest and matches the BOM.
    const receipt = JSON.parse(
      await readFile(path.join(outDir, "release-receipt.v2.json"), "utf8"),
    );
    assert.equal(receipt.schema_version, 2);
    assert.equal(receipt.inputs.platform, "linux");
    assert.equal(receipt.inputs.version, "0.10.0");
    assert.equal(receipt.inputs.commit, COMMIT);
    const artifactPaths = receipt.artifacts.map((a) => a.path).sort();
    assert.deepEqual(artifactPaths, ["manifest.json", "mundus-server-0.10.0-linux-x86_64.tar.gz"]);
    assert.equal(result.receiptPath, path.join(outDir, "release-receipt.v2.json"));
  },
);
