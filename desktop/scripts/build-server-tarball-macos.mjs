#!/usr/bin/env node
// Build the reproducible per-user macOS server tarball for the headless
// Mundus Server (mundus-server). The tarball carries the binary, the
// installer (desktop/install-macos-server.sh) and the launchd plist template
// (desktop/server/mundus-server.plist); a sha512 sidecar and a BOM derived
// from HEAD and the product version sit next to it. There is no publish
// channel: the operator installs from the local tarball.
//
// Reproducibility: entries sorted by name, fixed modes, fixed mtimes
// (SOURCE_DATE_EPOCH or 0), uid/gid 0, and a hand-written gzip header with
// mtime 0 — identical inputs produce byte-identical output on any host.
//
// The cargo bin target "mundus-server" is adapted separately. Until it lands
// in this checkout, --skip-if-no-bin-target exits 0 with a NOT_BUILT notice
// instead of claiming a binary was built; once the target exists but is not
// compiled, the build fails loudly.
//
// Usage:
//   node desktop/scripts/build-server-tarball-macos.mjs [--out-dir DIR]
//       [--binary PATH] [--version X.Y.Z] [--skip-if-no-bin-target]

import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { existsSync, readFileSync, statSync } from "node:fs";
import { mkdir, writeFile } from "node:fs/promises";
import path from "node:path";
import { fileURLToPath } from "node:url";
import zlib from "node:zlib";
import { bytes, fail } from "./release-utils.mjs";
import { readReleaseVersion } from "./release-version.mjs";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const desktopRoot = path.resolve(__dirname, "..");
const repoRoot = path.resolve(desktopRoot, "..");

export const SERVER_BINARY_NAME = "mundus-server";
export const SERVER_LABEL = "computer.mundus.server";
const INSTALLER_REL = path.join("desktop", "install-macos-server.sh");
const PLIST_REL = path.join("desktop", "server", "mundus-server.plist");
const COMMIT_RE = /^[0-9a-f]{40}$/;
const VERSION_RE = /^\d+\.\d+\.\d+(?:-nightly\.(?:0|[1-9]\d*))?$/;

const sha256hex = (data) => createHash("sha256").update(data).digest("hex");
const sha512hex = (data) => createHash("sha512").update(data).digest("hex");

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

// gzip with a fixed header (mtime 0, OS 3) so the bytes never depend on when
// or where the build ran. Node's own gzip wrapper does not expose the header.
export function gzipDeterministic(data, { level = 9 } = {}) {
  const deflated = zlib.deflateRawSync(data, { level });
  const header = Buffer.from([
    0x1f,
    0x8b,
    0x08,
    0x00,
    0x00,
    0x00,
    0x00,
    0x00,
    level === 9 ? 2 : level === 1 ? 4 : 0,
    0x03,
  ]);
  const trailer = Buffer.alloc(8);
  trailer.writeUInt32LE(crc32(data), 0);
  trailer.writeUInt32LE(data.length >>> 0, 4);
  return Buffer.concat([header, deflated, trailer]);
}

function octal(value, length) {
  const digits = value.toString(8).padStart(length - 1, "0");
  if (digits.length > length - 1) fail(`tar numeric field overflow: ${value}`);
  return `${digits}\0`;
}

export function ustarHeader({ name, mode, size, mtime }) {
  if (name.length > 100) fail(`tar entry name too long: ${name}`);
  const header = Buffer.alloc(512, 0);
  header.write(name, 0, 100, "utf8");
  header.write(octal(mode, 8), 100, 8, "ascii");
  header.write(octal(0, 8), 108, 8, "ascii"); // uid
  header.write(octal(0, 8), 116, 8, "ascii"); // gid
  header.write(octal(size, 12), 124, 12, "ascii");
  header.write(octal(mtime, 12), 136, 12, "ascii");
  header.write("        ", 148, 8, "ascii"); // checksum placeholder
  header.write("0", 156, 1, "ascii"); // regular file
  header.write("ustar\0", 257, 6, "ascii");
  header.write("00", 263, 2, "ascii");
  header.write(octal(0, 8), 329, 8, "ascii"); // devmajor
  header.write(octal(0, 8), 337, 8, "ascii"); // devminor
  let sum = 0;
  for (const byte of header) sum += byte;
  header.write(`${sum.toString(8).padStart(6, "0")}\0 `, 148, 8, "ascii");
  return header;
}

// entries: [{ name, mode, data }] — sorted here so callers cannot forget.
export function createTar(entries, { mtime = 0 } = {}) {
  const sorted = [...entries].sort((a, b) => (a.name < b.name ? -1 : a.name > b.name ? 1 : 0));
  const parts = [];
  for (const entry of sorted) {
    parts.push(ustarHeader({ name: entry.name, mode: entry.mode, size: entry.data.length, mtime }));
    parts.push(entry.data);
    const pad = (512 - (entry.data.length % 512)) % 512;
    if (pad > 0) parts.push(Buffer.alloc(pad, 0));
  }
  parts.push(Buffer.alloc(1024, 0));
  return { tar: Buffer.concat(parts), sorted };
}

export function workspaceMembers(root) {
  const toml = readFileSync(path.join(root, "Cargo.toml"), "utf8");
  const block = /members\s*=\s*\[([^\]]*)\]/.exec(toml)?.[1] ?? "";
  return [...block.matchAll(/"([^"]+)"/g)].map((m) => m[1]);
}

// A bin target exists only as an explicit [[bin]] name (runtime uses
// autobins = false), so src/bin/<name>.rs alone does not count.
export function hasBinTarget(root, binName) {
  for (const member of workspaceMembers(root)) {
    const file = path.join(root, member, "Cargo.toml");
    if (!existsSync(file)) continue;
    const toml = readFileSync(file, "utf8");
    for (const chunk of toml.split("[[bin]]").slice(1)) {
      const block = chunk.split(/\n\[/)[0];
      if (new RegExp(`name\\s*=\\s*"${binName}"`).test(block)) return true;
    }
  }
  return false;
}

export function serverBinaryCandidates(root) {
  const targetDir = process.env.CARGO_TARGET_DIR
    ? path.resolve(process.env.CARGO_TARGET_DIR)
    : path.join(root, "target");
  return [
    path.join(targetDir, "release", SERVER_BINARY_NAME),
    path.join(root, "target", "release", SERVER_BINARY_NAME),
  ];
}

export function gitHead(root) {
  const result = spawnSync("git", ["rev-parse", "HEAD"], { cwd: root, encoding: "utf8" });
  const commit = (result.stdout ?? "").trim();
  if (result.status !== 0 || !COMMIT_RE.test(commit)) {
    fail(`cannot resolve HEAD commit in ${root}`);
  }
  return commit;
}

function appleArch(arch) {
  if (arch === "arm64") return { arch: "arm64", target: "aarch64-apple-darwin" };
  if (arch === "x64") return { arch: "x86_64", target: "x86_64-apple-darwin" };
  return fail(`unsupported host arch for Apple packaging: ${arch}`);
}

/**
 * Build the server tarball + sha512 sidecar + BOM.
 * Returns { status: "BUILT", ... } or { status: "NOT_BUILT", reason } when the
 * cargo bin target does not exist yet and skipIfNoBinTarget is set.
 */
export async function buildServerTarball({
  root = repoRoot,
  outDir = path.join(desktopRoot, "release", "server"),
  binary,
  version,
  commit,
  arch = process.arch,
  skipIfNoBinTarget = false,
} = {}) {
  version ??= readReleaseVersion({ root, platform: "mac" });
  if (!VERSION_RE.test(version)) fail(`version must be X.Y.Z (optionally -nightly.N): ${version}`);
  const { arch: appleArchName, target } = appleArch(arch);

  let binaryPath = binary ? path.resolve(binary) : null;
  if (binaryPath && !existsSync(binaryPath)) fail(`--binary not found: ${binaryPath}`);
  if (!binaryPath) {
    binaryPath =
      serverBinaryCandidates(root).find((c) => existsSync(c) && statSync(c).isFile()) ?? null;
  }
  if (!binaryPath) {
    const declared = hasBinTarget(root, SERVER_BINARY_NAME);
    const looked = serverBinaryCandidates(root).join(", ");
    if (!declared && skipIfNoBinTarget) {
      return {
        status: "NOT_BUILT",
        reason: `no cargo bin target named "${SERVER_BINARY_NAME}" in this checkout; the server binary is adapted separately`,
      };
    }
    if (!declared) {
      fail(
        `no cargo bin target named "${SERVER_BINARY_NAME}" and no prebuilt binary (looked: ${looked}); pass --binary PATH or --skip-if-no-bin-target`,
      );
    }
    fail(
      `cargo bin target "${SERVER_BINARY_NAME}" exists but no built binary (looked: ${looked}); run cargo build --release --bin ${SERVER_BINARY_NAME} or pass --binary PATH`,
    );
  }

  commit ??= gitHead(root);
  if (!COMMIT_RE.test(commit)) fail("commit must be a 40-character lowercase hex");
  const mtimeEnv = process.env.SOURCE_DATE_EPOCH;
  const mtime = mtimeEnv === undefined ? 0 : Number(mtimeEnv);
  if (!Number.isSafeInteger(mtime) || mtime < 0)
    fail("SOURCE_DATE_EPOCH must be a non-negative integer");

  const entries = [
    {
      name: "install-macos-server.sh",
      mode: 0o755,
      data: readFileSync(path.join(root, INSTALLER_REL)),
    },
    { name: SERVER_BINARY_NAME, mode: 0o755, data: readFileSync(binaryPath) },
    { name: "mundus-server.plist", mode: 0o644, data: readFileSync(path.join(root, PLIST_REL)) },
  ];
  const { tar, sorted } = createTar(entries, { mtime });
  const tarGz = gzipDeterministic(tar);
  const sha512 = sha512hex(tarGz);

  const base = `mundus-server-${version}-macos-${appleArchName}`;
  const tarName = `${base}.tar.gz`;
  const toolchain = JSON.parse(readFileSync(path.join(root, "toolchain.json"), "utf8"));
  const bom = {
    schema_version: 1,
    id: base,
    product: { name: SERVER_BINARY_NAME, version, label: SERVER_LABEL },
    source: {
      repository: "makekosmos/cortex",
      commit,
      toolchain: { node: toolchain.node, rust: toolchain.rust },
      target,
    },
    artifact: {
      file: tarName,
      arch: appleArchName,
      sha512,
      entries: sorted.map((entry) => ({
        name: entry.name,
        mode: entry.mode.toString(8).padStart(4, "0"),
        sha256: sha256hex(entry.data),
      })),
    },
  };

  await mkdir(outDir, { recursive: true });
  const tarballPath = path.join(outDir, tarName);
  const sha512Path = `${tarballPath}.sha512`;
  const bomPath = path.join(outDir, `${base}.bom.json`);
  await writeFile(tarballPath, tarGz);
  await writeFile(sha512Path, `${sha512}  ${tarName}\n`, "utf8");
  await writeFile(bomPath, bytes(bom));
  return {
    status: "BUILT",
    tarballPath,
    sha512Path,
    bomPath,
    sha512,
    version,
    arch: appleArchName,
    target,
    commit,
  };
}

function parseArgs(argv) {
  const options = {};
  const value = (i, flag) => {
    const v = argv[i + 1];
    if (v === undefined || v.startsWith("--")) fail(`missing value for ${flag}`);
    return v;
  };
  for (let i = 2; i < argv.length; i += 1) {
    const arg = argv[i];
    if (arg === "--skip-if-no-bin-target") options.skipIfNoBinTarget = true;
    else if (arg === "--out-dir") options.outDir = value(i++, arg);
    else if (arg === "--binary") options.binary = value(i++, arg);
    else if (arg === "--version") options.version = value(i++, arg);
    else if (arg === "-h" || arg === "--help") options.help = true;
    else fail(`unknown argument: ${arg}`);
  }
  return options;
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const options = parseArgs(process.argv);
  if (options.help) {
    console.log(
      "usage: build-server-tarball-macos.mjs [--out-dir DIR] [--binary PATH] [--version X.Y.Z] [--skip-if-no-bin-target]",
    );
    process.exit(0);
  }
  buildServerTarball(options)
    .then((result) => {
      if (result.status === "NOT_BUILT") {
        console.log(`NOT_BUILT: ${result.reason}`);
        return;
      }
      console.log(`[build-server-tarball] ${result.tarballPath}`);
      console.log(`[build-server-tarball] sha512 ${result.sha512}`);
      console.log(`[build-server-tarball] BOM ${result.bomPath}`);
    })
    .catch((error) => {
      console.error(
        `[build-server-tarball] FATAL: ${error instanceof Error ? error.message : error}`,
      );
      process.exitCode = 1;
    });
}
