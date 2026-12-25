#!/usr/bin/env node
// Reproducible mundus-server zip for Windows (headless delivery).
//
// The server binary is produced by `cargo build --release --locked --bin
// mundus-server`; this script builds exactly that one bin target, stages it
// with desktop/install-windows-server.ps1, and packs a deterministic zip:
//
//   desktop/release/mundus-server-<version>-win-x86_64.zip
//   desktop/release/mundus-server-<version>-win-x86_64.zip.sha512
//   desktop/release/mundus-server-bom-<version>-win-server.json
//
// Reproducibility: entries sorted by name, deflate level 9, DOS timestamps
// pinned (SOURCE_DATE_EPOCH clamped to the 1980..2107 DOS range, default
// 1980-01-01), no extra fields or comments — same inputs, same bytes, on any
// machine. The version is the product version (the win pin, KOS-233
// one-product-one-version; MUNDUS_BUILD_VERSION overrides it for a nightly)
// and the BOM is derived from the checkout under the "win-server" platform
// like every other platform's. Nothing here publishes: the zip is a
// local/CI artifact until the server has a publish channel of its own.
//
// The optional --skip-if-no-bin-target remains for isolated fixtures; release
// jobs build the real target and fail closed when it is absent.
//
// Usage:
//   node desktop/scripts/build-server-zip-windows.mjs [--skip-build]
//       [--skip-if-no-bin-target] [--binary PATH] [--out-dir DIR]

import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import zlib from "node:zlib";
import { hasServerBinTarget, headCommitEpoch } from "./build-server-tarball.mjs";
import { deriveReleaseBom } from "./release-bom.mjs";
import { readReleaseVersion } from "./release-version.mjs";
import { fail } from "./release-utils.mjs";

const SCRIPT_ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..", "..");
const COMMIT = /^[0-9a-f]{40}$/;
const MAX_BUFFER = 1024 * 1024 * 1024;

export const SERVER_NAME = "mundus-server";
export const SERVER_BINARY = "mundus-server.exe";
export const SERVER_PLATFORM = "win";
export const SERVER_ARCH = "x86_64";
export const BOM_PLATFORM = "win-server";
const INSTALLER_REL = path.join("desktop", "install-windows-server.ps1");

/** Zip stem: `mundus-server-<version>-win-x86_64`. */
export function serverZipStem(version) {
  return `${SERVER_NAME}-${version}-${SERVER_PLATFORM}-${SERVER_ARCH}`;
}

function run(command, args, options = {}) {
  const result = spawnSync(command, args, { encoding: "utf8", maxBuffer: MAX_BUFFER, ...options });
  if (result.error) fail(`${command} ${args.join(" ")}: ${result.error.message}`);
  return result;
}

const CRC_TABLE = (() => {
  const table = new Uint32Array(256);
  for (let n = 0; n < 256; n += 1) {
    let c = n;
    for (let k = 0; k < 8; k += 1) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
    table[n] = c >>> 0;
  }
  return table;
})();

export function crc32(data) {
  let crc = 0xffffffff;
  for (const byte of data) crc = CRC_TABLE[(crc ^ byte) & 0xff] ^ (crc >>> 8);
  return (crc ^ 0xffffffff) >>> 0;
}

/** DOS date/time for an epoch second, clamped to the 1980..2107 DOS range. */
export function dosDateTime(epochSeconds) {
  const date = new Date(epochSeconds * 1000);
  const year = Math.min(Math.max(date.getUTCFullYear(), 1980), 2107);
  const dosDate = ((year - 1980) << 9) | ((date.getUTCMonth() + 1) << 5) | date.getUTCDate();
  const dosTime =
    (date.getUTCHours() << 11) | (date.getUTCMinutes() << 5) | Math.floor(date.getUTCSeconds() / 2);
  return { dosDate, dosTime };
}

/**
 * Deterministic ZIP over flat entries [{ name, data }]: sorted by name,
 * deflate level 9, pinned DOS timestamps, UTF-8 name flag, no extra fields,
 * no archive comment. Returns { zip, sorted }.
 */
export function createZip(entries, { dosDate = 0x21, dosTime = 0 } = {}) {
  const sorted = [...entries].sort((a, b) => (a.name < b.name ? -1 : a.name > b.name ? 1 : 0));
  const parts = [];
  const centrals = [];
  let offset = 0;
  for (const entry of sorted) {
    const name = Buffer.from(entry.name, "utf8");
    const crc = crc32(entry.data);
    const deflated = zlib.deflateRawSync(entry.data, { level: 9 });
    const local = Buffer.alloc(30);
    local.writeUInt32LE(0x04034b50, 0);
    local.writeUInt16LE(20, 4); // version needed
    local.writeUInt16LE(0x0800, 6); // UTF-8 names
    local.writeUInt16LE(8, 8); // deflate
    local.writeUInt16LE(dosTime, 10);
    local.writeUInt16LE(dosDate, 12);
    local.writeUInt32LE(crc, 14);
    local.writeUInt32LE(deflated.length, 18);
    local.writeUInt32LE(entry.data.length, 22);
    local.writeUInt16LE(name.length, 26);
    parts.push(local, name, deflated);
    const central = Buffer.alloc(46);
    central.writeUInt32LE(0x02014b50, 0);
    central.writeUInt16LE(20, 4); // version made by
    central.writeUInt16LE(20, 6); // version needed
    central.writeUInt16LE(0x0800, 8);
    central.writeUInt16LE(8, 10);
    central.writeUInt16LE(dosTime, 12);
    central.writeUInt16LE(dosDate, 14);
    central.writeUInt32LE(crc, 16);
    central.writeUInt32LE(deflated.length, 20);
    central.writeUInt32LE(entry.data.length, 24);
    central.writeUInt16LE(name.length, 28);
    central.writeUInt32LE(offset, 42); // local header offset
    centrals.push(Buffer.concat([central, name]));
    offset += local.length + name.length + deflated.length;
  }
  const centralStart = offset;
  const centralSize = centrals.reduce((sum, part) => sum + part.length, 0);
  const end = Buffer.alloc(22);
  end.writeUInt32LE(0x06054b50, 0);
  end.writeUInt16LE(sorted.length, 8);
  end.writeUInt16LE(sorted.length, 10);
  end.writeUInt32LE(centralSize, 12);
  end.writeUInt32LE(centralStart, 16);
  return { zip: Buffer.concat([...parts, ...centrals, end]), sorted };
}

/**
 * Build the zip + sha512 sidecar + BOM. Returns { skipped: true } when the
 * bin target is absent and allowMissingBinTarget is set; otherwise
 * { file, sha512, size, version, stem }.
 */
export async function buildServerZip({
  root = SCRIPT_ROOT,
  outDir = path.join(root, "desktop", "release"),
  commit,
  binary,
  skipBuild = false,
  allowMissingBinTarget = false,
  sourceDateEpoch,
  log = () => {},
} = {}) {
  if (!COMMIT.test(String(commit ?? ""))) fail("commit must be a 40-character lowercase commit");
  // One product, one version (KOS-233): the server carries the product
  // version, whose pin of record is the win channel. MUNDUS_BUILD_VERSION
  // overrides it for a nightly exactly like the desktop builds.
  const version = readReleaseVersion({ root, platform: "win" });
  const bom = await deriveReleaseBom(root, BOM_PLATFORM, commit);
  const stem = serverZipStem(version);

  let binaryPath = binary ? path.resolve(binary) : null;
  if (binaryPath && !existsSync(binaryPath)) fail(`binary not found: ${binaryPath}`);
  if (!binaryPath && !skipBuild) {
    if (!hasServerBinTarget(root)) {
      if (allowMissingBinTarget) {
        log(`NOT_BUILT: no bin target named "${SERVER_NAME}" in this checkout yet`);
        return { skipped: true, version };
      }
      fail(
        `no bin target named "${SERVER_NAME}" found via cargo metadata — ` +
          "the server crate is not in this workspace yet",
      );
    }
    log(`cargo build --release --locked --bin ${SERVER_NAME}`);
    const build = run("cargo", ["build", "--release", "--locked", "--bin", SERVER_NAME], {
      cwd: root,
      stdio: "inherit",
    });
    if (build.status !== 0) fail(`cargo build exited ${build.status}`);
  }
  if (!binaryPath) {
    binaryPath = path.join(root, "target", "release", SERVER_BINARY);
    if (!existsSync(binaryPath)) fail(`expected the built binary at ${binaryPath}`);
  }

  const epoch = sourceDateEpoch ?? 0;
  if (!Number.isSafeInteger(epoch) || epoch < 0) {
    fail("sourceDateEpoch must be a non-negative integer");
  }
  const { dosDate, dosTime } = dosDateTime(epoch);
  // Entry names inside the archive are flat file names, not repo paths.
  const entries = [
    { name: path.basename(INSTALLER_REL), data: readFileSync(path.join(root, INSTALLER_REL)) },
    { name: SERVER_BINARY, data: readFileSync(binaryPath) },
  ];
  const { zip, sorted } = createZip(entries, { dosDate, dosTime });
  const sha512 = createHash("sha512").update(zip).digest("hex");

  mkdirSync(outDir, { recursive: true });
  const file = path.join(outDir, `${stem}.zip`);
  writeFileSync(file, zip);
  writeFileSync(`${file}.sha512`, `${sha512}  ${stem}.zip\n`);
  writeFileSync(path.join(outDir, `mundus-server-bom-${version}-${BOM_PLATFORM}.json`), bom.bytes);
  return { skipped: false, file, sha512, size: zip.length, version, stem, entries: sorted };
}

async function main() {
  const args = process.argv.slice(2);
  const options = { root: SCRIPT_ROOT, commit: undefined };
  for (let i = 0; i < args.length; i += 1) {
    const arg = args[i];
    if (arg === "--skip-build") options.skipBuild = true;
    else if (arg === "--skip-if-no-bin-target") options.allowMissingBinTarget = true;
    else if (arg === "--binary")
      options.binary = path.resolve(args[++i] ?? fail("--binary needs a value"));
    else if (arg === "--out-dir")
      options.outDir = path.resolve(args[++i] ?? fail("--out-dir needs a value"));
    else if (arg === "--help" || arg === "-h") {
      console.log(
        "usage: node desktop/scripts/build-server-zip-windows.mjs [--skip-build] [--skip-if-no-bin-target] [--binary PATH] [--out-dir DIR]",
      );
      return;
    } else fail(`Unknown argument "${arg}"`);
  }
  const commit = run("git", ["rev-parse", "HEAD"], { cwd: SCRIPT_ROOT }).stdout.trim();
  const log = (...line) => console.log("[build-server-zip]", ...line);
  const result = await buildServerZip({
    ...options,
    commit,
    sourceDateEpoch: headCommitEpoch(SCRIPT_ROOT),
    log,
  });
  if (result.skipped) return;
  log(`wrote ${result.file}`);
  log(`sha512 ${result.sha512}`);
  log(`size ${result.size} bytes, version ${result.version}`);
  log("next: extract the zip and run install-windows-server.ps1 (see docs/windows-server.md)");
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  main().catch((error) => {
    console.error(`[build-server-zip] FATAL: ${error.message}`);
    process.exit(1);
  });
}
