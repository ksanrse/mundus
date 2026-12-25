import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { existsSync } from "node:fs";
import { mkdir, mkdtemp, readFile, writeFile } from "node:fs/promises";
import os from "node:os";
import path from "node:path";
import { test } from "node:test";
import zlib from "node:zlib";
import {
  buildServerZip,
  crc32,
  createZip,
  dosDateTime,
  SERVER_BINARY,
  serverZipStem,
} from "./build-server-zip-windows.mjs";

const REPO_ROOT = path.resolve(import.meta.dirname, "..", "..");
const FAKE_COMMIT = "a".repeat(40);
const INSTALLER_NAME = "install-windows-server.ps1";

async function tempDir(prefix) {
  return mkdtemp(path.join(os.tmpdir(), prefix));
}

// Parse the central directory of a zip buffer: [{ name, crc, size, offset }].
function centralDirectory(zip) {
  const eocd = zip.length - 22;
  assert.equal(zip.readUInt32LE(eocd), 0x06054b50, "EOCD signature");
  const count = zip.readUInt16LE(eocd + 10);
  let offset = zip.readUInt32LE(eocd + 16);
  const entries = [];
  for (let i = 0; i < count; i += 1) {
    assert.equal(zip.readUInt32LE(offset), 0x02014b50, "central header signature");
    const nameLen = zip.readUInt16LE(offset + 28);
    entries.push({
      name: zip.subarray(offset + 46, offset + 46 + nameLen).toString("utf8"),
      crc: zip.readUInt32LE(offset + 16),
      size: zip.readUInt32LE(offset + 24),
      localOffset: zip.readUInt32LE(offset + 42),
    });
    offset += 46 + nameLen + zip.readUInt16LE(offset + 30) + zip.readUInt16LE(offset + 32);
  }
  return entries;
}

// Inflate one entry through its local header and compare with the source.
function inflateEntry(zip, entry, expected) {
  const local = entry.localOffset;
  assert.equal(zip.readUInt32LE(local), 0x04034b50, "local header signature");
  const nameLen = zip.readUInt16LE(local + 26);
  const compressedSize = zip.readUInt32LE(local + 18);
  const start = local + 30 + nameLen;
  const deflated = zip.subarray(start, start + compressedSize);
  assert.deepEqual(zlib.inflateRawSync(deflated), expected, `entry ${entry.name} round-trips`);
  assert.equal(crc32(expected), entry.crc, `entry ${entry.name} crc`);
}

test("crc32 matches the standard check vector", () => {
  assert.equal(crc32(Buffer.from("123456789", "ascii")), 0xcbf43926);
});

test("dosDateTime clamps to the DOS range and pins midnight", () => {
  assert.deepEqual(dosDateTime(0), { dosDate: 0x21, dosTime: 0 }); // 1980-01-01
  const { dosDate, dosTime } = dosDateTime(Date.UTC(2026, 11, 25, 13, 14, 15) / 1000);
  assert.equal(dosDate, ((2026 - 1980) << 9) | (12 << 5) | 25);
  assert.equal(dosTime, (13 << 11) | (14 << 5) | 7);
  assert.deepEqual(
    dosDateTime(Date.UTC(2200, 0, 1) / 1000).dosDate,
    ((2107 - 1980) << 9) | (1 << 5) | 1,
  );
});

test("createZip sorts entries and round-trips every payload", () => {
  const a = Buffer.from("aaa");
  const b = Buffer.from("bbb");
  const { zip, sorted } = createZip([
    { name: "b.bin", data: b },
    { name: "a.txt", data: a },
  ]);
  assert.deepEqual(
    sorted.map((entry) => entry.name),
    ["a.txt", "b.bin"],
  );
  const entries = centralDirectory(zip);
  assert.deepEqual(
    entries.map((entry) => entry.name),
    ["a.txt", "b.bin"],
  );
  inflateEntry(zip, entries[0], a);
  inflateEntry(zip, entries[1], b);
  // Same inputs, same bytes.
  const again = createZip([
    { name: "b.bin", data: b },
    { name: "a.txt", data: a },
  ]);
  assert.deepEqual(again.zip, zip);
});

test("buildServerZip packs a deterministic zip with sidecar and BOM", async () => {
  const dir = await tempDir("mundus-srv-zip-");
  const binary = path.join(dir, "fixture-bin");
  await writeFile(binary, "fake server binary\n");
  const previous = process.env.MUNDUS_BUILD_VERSION;
  process.env.MUNDUS_BUILD_VERSION = "1.2.3";
  try {
    const first = await buildServerZip({
      root: REPO_ROOT,
      commit: FAKE_COMMIT,
      binary,
      outDir: dir,
      sourceDateEpoch: 0,
    });
    const second = await buildServerZip({
      root: REPO_ROOT,
      commit: FAKE_COMMIT,
      binary,
      outDir: path.join(dir, "again"),
      sourceDateEpoch: 0,
    });
    assert.equal(first.skipped, false);
    assert.equal(first.stem, serverZipStem("1.2.3"));
    assert.equal(first.stem, "mundus-server-1.2.3-win-x86_64");
    // Reproducible: identical inputs give byte-identical zips.
    assert.deepEqual(await readFile(first.file), await readFile(second.file));
    // Sidecar matches the zip bytes.
    const sidecar = await readFile(`${first.file}.sha512`, "utf8");
    const digest = createHash("sha512")
      .update(await readFile(first.file))
      .digest("hex");
    assert.equal(sidecar, `${digest}  ${first.stem}.zip\n`);
    // Entries: the installer and the binary, sorted, round-tripping.
    const zip = await readFile(first.file);
    const entries = centralDirectory(zip);
    assert.deepEqual(
      entries.map((entry) => entry.name),
      [INSTALLER_NAME, SERVER_BINARY].sort(),
    );
    inflateEntry(
      zip,
      entries.find((entry) => entry.name === SERVER_BINARY),
      await readFile(binary),
    );
    inflateEntry(
      zip,
      entries.find((entry) => entry.name === INSTALLER_NAME),
      await readFile(path.join(REPO_ROOT, "desktop", INSTALLER_NAME)),
    );
    // BOM: derived from the checkout on the product version, win-server platform.
    const bom = JSON.parse(
      await readFile(path.join(dir, `mundus-server-bom-1.2.3-win-server.json`), "utf8"),
    );
    assert.equal(bom.id, "mundus-server-1.2.3-win-server");
    assert.equal(bom.release.platform, "win-server");
    assert.equal(bom.release.version, "1.2.3");
    assert.equal(bom.source.toolchain.target, "x86_64-pc-windows-msvc");
    assert.equal(bom.source.commit, FAKE_COMMIT);
  } finally {
    if (previous === undefined) delete process.env.MUNDUS_BUILD_VERSION;
    else process.env.MUNDUS_BUILD_VERSION = previous;
  }
});

// A minimal fake checkout: version/BOM inputs present, no Cargo workspace,
// so no server bin target can exist.
async function fakeRoot() {
  const root = await tempDir("mundus-srv-root-");
  await mkdir(path.join(root, "desktop"), { recursive: true });
  await mkdir(path.join(root, "runtime", "crates", "engine-base", "src"), { recursive: true });
  await writeFile(
    path.join(root, "desktop", "release-versions.json"),
    JSON.stringify({ win: "0.10.0" }),
  );
  await writeFile(
    path.join(root, "toolchain.json"),
    JSON.stringify({ node: "24.15.0", rust: "1.95.0" }),
  );
  await writeFile(
    path.join(root, "runtime", "crates", "engine-base", "src", "protocol_version.rs"),
    'pub const API_VERSION: &str = "1.0.0";\n',
  );
  return root;
}

test("buildServerZip fails closed when no binary and no bin target exist", async () => {
  const root = await fakeRoot();
  const outDir = await tempDir("mundus-srv-empty-");
  await assert.rejects(
    () => buildServerZip({ root, commit: FAKE_COMMIT, outDir }),
    /no bin target named "mundus-server"/,
  );
  const skipped = await buildServerZip({
    root,
    commit: FAKE_COMMIT,
    outDir,
    allowMissingBinTarget: true,
  });
  assert.equal(skipped.skipped, true);
});

test("buildServerZip rejects a malformed commit", async () => {
  const dir = await tempDir("mundus-srv-commit-");
  await assert.rejects(
    () =>
      buildServerZip({ root: REPO_ROOT, commit: "abc", binary: import.meta.filename, outDir: dir }),
    /40-character/,
  );
});

test(
  "a real Windows extractor accepts the zip",
  { skip: process.platform === "win32" ? false : "Expand-Archive is Windows-only" },
  async () => {
    const dir = await tempDir("mundus-srv-extract-");
    const binary = path.join(dir, "fixture-bin");
    await writeFile(binary, "fake server binary\n");
    const previous = process.env.MUNDUS_BUILD_VERSION;
    process.env.MUNDUS_BUILD_VERSION = "1.2.3";
    try {
      const built = await buildServerZip({
        root: REPO_ROOT,
        commit: FAKE_COMMIT,
        binary,
        outDir: dir,
        sourceDateEpoch: 0,
      });
      const out = path.join(dir, "extracted");
      const extract = spawnSync(
        "powershell.exe",
        [
          "-NoProfile",
          "-Command",
          "Add-Type -AssemblyName System.IO.Compression.FileSystem; " +
            `[System.IO.Compression.ZipFile]::ExtractToDirectory('${built.file}', '${out}')`,
        ],
        { encoding: "utf8" },
      );
      assert.equal(extract.status, 0, extract.stderr);
      assert.equal(existsSync(path.join(out, SERVER_BINARY)), true);
      assert.equal(existsSync(path.join(out, INSTALLER_NAME)), true);
    } finally {
      if (previous === undefined) delete process.env.MUNDUS_BUILD_VERSION;
      else process.env.MUNDUS_BUILD_VERSION = previous;
    }
  },
);
