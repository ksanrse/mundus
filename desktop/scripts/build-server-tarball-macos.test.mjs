import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { existsSync } from "node:fs";
import { mkdtemp, mkdir, readFile, rm, writeFile } from "node:fs/promises";
import os from "node:os";
import path from "node:path";
import { test } from "node:test";
import zlib from "node:zlib";
import {
  buildServerTarball,
  crc32,
  createTar,
  gzipDeterministic,
  hasBinTarget,
  SERVER_BINARY_NAME,
  ustarHeader,
} from "./build-server-tarball-macos.mjs";

const REPO_ROOT = path.resolve(import.meta.dirname, "..", "..");
const FAKE_COMMIT = "a".repeat(40);

async function tempDir(prefix) {
  return mkdtemp(path.join(os.tmpdir(), prefix));
}

// A minimal fake checkout: workspace with one member, no server bin target.
async function fakeRoot({ withServerBin = false } = {}) {
  const root = await tempDir("mundus-srv-root-");
  await mkdir(path.join(root, "runtime"), { recursive: true });
  await writeFile(path.join(root, "Cargo.toml"), '[workspace]\nmembers = ["runtime"]\n');
  await writeFile(
    path.join(root, "runtime", "Cargo.toml"),
    `[package]\nname = "engine"\n\n[[bin]]\nname = "mundus-engine"\npath = "src/main.rs"\n${
      withServerBin
        ? `\n[[bin]]\nname = "${SERVER_BINARY_NAME}"\npath = "src/bin/${SERVER_BINARY_NAME}.rs"\n`
        : ""
    }`,
  );
  return root;
}

test("crc32 matches the standard check vector", () => {
  assert.equal(crc32(Buffer.from("123456789", "ascii")), 0xcbf43926);
});

test("gzipDeterministic writes a fixed header and round-trips", () => {
  const data = Buffer.from("mundus-server reproducible gzip payload");
  const gz = gzipDeterministic(data);
  assert.deepEqual([...gz.subarray(0, 10)], [0x1f, 0x8b, 0x08, 0x00, 0, 0, 0, 0, 2, 3]);
  assert.deepEqual(zlib.gunzipSync(gz), data);
  assert.deepEqual(gzipDeterministic(data), gz);
});

test("createTar sorts entries, fixes modes/mtimes and writes valid ustar headers", () => {
  const { tar, sorted } = createTar(
    [
      { name: "b.bin", mode: 0o755, data: Buffer.from("bbb") },
      { name: "a.txt", mode: 0o644, data: Buffer.from("a") },
    ],
    { mtime: 0 },
  );
  assert.deepEqual(
    sorted.map((e) => e.name),
    ["a.txt", "b.bin"],
  );
  assert.equal(tar.length % 512, 0);
  // First header: name, mode, uid/gid 0, size, mtime 0, magic.
  assert.equal(tar.subarray(0, 5).toString(), "a.txt");
  assert.equal(tar.subarray(100, 108).toString(), "0000644\0");
  assert.equal(tar.subarray(108, 116).toString(), "0000000\0");
  assert.equal(tar.subarray(136, 148).toString(), "00000000000\0");
  assert.equal(tar.subarray(257, 263).toString(), "ustar\0");
  // Checksum field verifies against the header with the field blanked.
  const header = Buffer.from(tar.subarray(0, 512));
  const stored = parseInt(header.subarray(148, 156).toString().trim(), 8);
  header.fill(0x20, 148, 156);
  let sum = 0;
  for (const byte of header) sum += byte;
  assert.equal(sum, stored);
  // Two zero blocks at the end.
  assert.deepEqual([...tar.subarray(tar.length - 1024)], new Array(1024).fill(0));
});

test("ustarHeader rejects over-long names", () => {
  assert.throws(() => ustarHeader({ name: "x".repeat(101), mode: 0o644, size: 0, mtime: 0 }));
});

test("hasBinTarget detects an explicit [[bin]] name only", async () => {
  const root = await fakeRoot();
  assert.equal(hasBinTarget(root, SERVER_BINARY_NAME), false);
  assert.equal(hasBinTarget(root, "mundus-engine"), true);
  const withBin = await fakeRoot({ withServerBin: true });
  assert.equal(hasBinTarget(withBin, SERVER_BINARY_NAME), true);
  await rm(root, { recursive: true, force: true });
  await rm(withBin, { recursive: true, force: true });
});

test("NOT_BUILT when the bin target does not exist and skip is set", async () => {
  const root = await fakeRoot();
  const result = await buildServerTarball({
    root,
    version: "1.2.3",
    commit: FAKE_COMMIT,
    skipIfNoBinTarget: true,
    outDir: await tempDir("mundus-srv-out-"),
  });
  assert.equal(result.status, "NOT_BUILT");
  assert.match(result.reason, /no cargo bin target/);
  await rm(root, { recursive: true, force: true });
});

test("fails without skip when the bin target does not exist", async () => {
  const root = await fakeRoot();
  await assert.rejects(
    buildServerTarball({
      root,
      version: "1.2.3",
      commit: FAKE_COMMIT,
      outDir: await tempDir("o-"),
    }),
    /no cargo bin target/,
  );
  await rm(root, { recursive: true, force: true });
});

test("fails even with skip when the target exists but is not built", async () => {
  const root = await fakeRoot({ withServerBin: true });
  await assert.rejects(
    buildServerTarball({
      root,
      version: "1.2.3",
      commit: FAKE_COMMIT,
      skipIfNoBinTarget: true,
      outDir: await tempDir("o-"),
    }),
    /exists but no built binary/,
  );
  await rm(root, { recursive: true, force: true });
});

async function buildWithFakeBinary(outDir) {
  const bin = path.join(await tempDir("mundus-srv-bin-"), SERVER_BINARY_NAME);
  await writeFile(bin, "fake server binary\n");
  return buildServerTarball({
    root: REPO_ROOT,
    outDir,
    binary: bin,
    version: "1.2.3",
    commit: FAKE_COMMIT,
  });
}

test("BUILT tarball: sha512 sidecar verifies, BOM derives from HEAD/version, reproducible", async () => {
  const outA = await tempDir("mundus-srv-a-");
  const outB = await tempDir("mundus-srv-b-");
  const result = await buildWithFakeBinary(outA);
  assert.equal(result.status, "BUILT");
  const tarGz = await readFile(result.tarballPath);
  // Sidecar is shasum-format and matches the tarball bytes.
  const sidecar = await readFile(result.sha512Path, "utf8");
  const digest = createHash("sha512").update(tarGz).digest("hex");
  assert.equal(sidecar, `${digest}  ${path.basename(result.tarballPath)}\n`);
  // BOM records the derived commit, version, arch and sorted entries.
  const bom = JSON.parse(await readFile(result.bomPath, "utf8"));
  assert.equal(bom.source.commit, FAKE_COMMIT);
  assert.equal(bom.product.version, "1.2.3");
  assert.equal(bom.artifact.arch, process.arch === "arm64" ? "arm64" : "x86_64");
  assert.equal(bom.artifact.sha512, digest);
  assert.deepEqual(
    bom.artifact.entries.map((e) => `${e.name}:${e.mode}`),
    ["install-macos-server.sh:0755", "mundus-server:0755", "mundus-server.plist:0644"],
  );
  // Same inputs on a second run produce byte-identical output.
  await buildWithFakeBinary(outB);
  const second = await readFile(path.join(outB, path.basename(result.tarballPath)));
  assert.deepEqual(second, tarGz);
  // The system tar can list the archive (guarded: tar may be absent).
  const listing = spawnSync("tar", ["-tzf", result.tarballPath], { encoding: "utf8" });
  if (!listing.error && listing.status === 0) {
    assert.deepEqual(listing.stdout.trim().split("\n").sort(), [
      "install-macos-server.sh",
      "mundus-server",
      "mundus-server.plist",
    ]);
  }
  assert.equal(existsSync(result.tarballPath), true);
  await rm(outA, { recursive: true, force: true });
  await rm(outB, { recursive: true, force: true });
});

test("this checkout has no mundus-server bin target yet: CLI skips with NOT_BUILT", async () => {
  // Remove this test when the mundus-server bin target lands (parent integration).
  assert.equal(hasBinTarget(REPO_ROOT, SERVER_BINARY_NAME), false);
  const outDir = await tempDir("mundus-srv-cli-");
  const run = spawnSync(
    process.execPath,
    [
      path.join(REPO_ROOT, "desktop", "scripts", "build-server-tarball-macos.mjs"),
      "--skip-if-no-bin-target",
      "--out-dir",
      outDir,
    ],
    { encoding: "utf8" },
  );
  assert.equal(run.status, 0, run.stderr);
  assert.match(run.stdout, /NOT_BUILT/);
  await rm(outDir, { recursive: true, force: true });
});
