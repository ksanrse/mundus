#!/usr/bin/env node
// Reproducible mundus-server tarball for Linux (headless delivery).
//
// The server binary is assumed to be named `mundus-server` and produced by
// `cargo build --release`; this script builds exactly that one bin target
// (`cargo build --release --locked --bin mundus-server`), stages it with
// desktop/install-linux.sh, desktop/server/mundus-server.service and the
// official connector packages bundle (connectors-bundle/, built by
// scripts/build-connectors.mjs), and packs a deterministic tarball:
//
//   desktop/release/mundus-server-<version>-linux-x86_64.tar.gz
//   desktop/release/mundus-server-<version>-linux-x86_64.tar.gz.sha512
//   desktop/release/mundus-server-bom-<version>-linux.json
//   desktop/release/manifest.json          (KOS-350 release manifest)
//   desktop/release/release-receipt.v2.json (local build→publish handoff)
//
// Reproducibility: entries sorted by name, uid/gid 0, mtimes pinned to
// SOURCE_DATE_EPOCH (default: the HEAD commit time), and the gzip stream
// comes from Node's zlib, whose header carries mtime 0 — same inputs, same
// bytes, on any machine. The version is the product version (the win pin,
// KOS-233 one-product-one-version; MUNDUS_BUILD_VERSION overrides it for a
// nightly) and the BOM is derived from the checkout like every other
// platform's. Nothing here publishes: the tarball, manifest and receipt are
// local/CI artifacts handed to publish-release.mjs --platform linux.
//
// The optional --skip-if-no-bin-target remains for isolated fixtures; release
// jobs build the real target and fail closed when it is absent.

import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { chmodSync, copyFileSync, existsSync, mkdirSync, rmSync, writeFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import zlib from "node:zlib";
import { BUNDLE_DIR_NAME, stageConnectorsBundle } from "./connectors-bundle.mjs";
import { deriveReleaseBom } from "./release-bom.mjs";
import { emitReleaseFeeds } from "./release-feeds.mjs";
import { createReceipt, RELEASE_RECEIPT_FILE, writeReceipt } from "./release-receipt.mjs";
import { readReleaseVersion } from "./release-version.mjs";
import { fail } from "./release-utils.mjs";

const SCRIPT_ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..", "..");
const COMMIT = /^[0-9a-f]{40}$/;
const MAX_BUFFER = 1024 * 1024 * 1024;

export const SERVER_BINARY = "mundus-server";
export const SERVER_PLATFORM = "linux";
export const SERVER_ARCH = "x86_64";

/** Tarball stem: `mundus-server-<version>-linux-x86_64`. */
export function serverTarballStem(version) {
  return `${SERVER_BINARY}-${version}-${SERVER_PLATFORM}-${SERVER_ARCH}`;
}

function run(command, args, options = {}) {
  const result = spawnSync(command, args, {
    encoding: "utf8",
    maxBuffer: MAX_BUFFER,
    ...options,
  });
  if (result.error) fail(`${command} ${args.join(" ")}: ${result.error.message}`);
  return result;
}

/** True when some workspace package declares a bin target named mundus-server. */
export function hasServerBinTarget(root) {
  const meta = run("cargo", ["metadata", "--no-deps", "--format-version", "1"], { cwd: root });
  if (meta.status !== 0) return false;
  let packages = [];
  try {
    packages = JSON.parse(meta.stdout).packages ?? [];
  } catch {
    return false;
  }
  return packages.some((pkg) =>
    (pkg.targets ?? []).some(
      (target) => target.name === SERVER_BINARY && (target.kind ?? []).includes("bin"),
    ),
  );
}

/**
 * Build the tarball. Returns { skipped: true } when the bin target is absent
 * and allowMissingBinTarget is set; otherwise { file, sha512, size, version }.
 * `sourceDateEpoch` pins tar mtimes (the CLI defaults it to the HEAD commit
 * time); tests pass it explicitly so no git repo is needed.
 */
export async function buildServerTarball({
  root = SCRIPT_ROOT,
  outDir = path.join(root, "desktop", "release"),
  commit,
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
  const bom = await deriveReleaseBom(root, SERVER_PLATFORM, commit);
  const stem = serverTarballStem(version);

  if (!skipBuild) {
    if (!hasServerBinTarget(root)) {
      if (allowMissingBinTarget) {
        log(`NOT_BUILT: no bin target named "${SERVER_BINARY}" in this checkout yet`);
        return { skipped: true, version };
      }
      fail(
        `no bin target named "${SERVER_BINARY}" found via cargo metadata — ` +
          "the server crate is not in this workspace yet",
      );
    }
    log(`cargo build --release --locked --bin ${SERVER_BINARY}`);
    const build = run("cargo", ["build", "--release", "--locked", "--bin", SERVER_BINARY], {
      cwd: root,
      stdio: "inherit",
    });
    if (build.status !== 0) fail(`cargo build exited ${build.status}`);
  }

  const binary = path.join(root, "target", "release", SERVER_BINARY);
  if (!existsSync(binary)) fail(`expected the built binary at ${binary}`);

  // Stage: binary + installer + unit, modes fixed explicitly so the tar
  // stream does not depend on the umask of the machine that packed it.
  const stageParent = path.join(root, "desktop", ".tmp", "server-stage");
  const stage = path.join(stageParent, stem);
  rmSync(stageParent, { recursive: true, force: true });
  mkdirSync(stage, { recursive: true });
  const payload = [
    [binary, SERVER_BINARY, 0o755],
    [path.join(root, "desktop", "install-linux.sh"), "install-linux.sh", 0o755],
    [path.join(root, "desktop", "server", "mundus-server.service"), "mundus-server.service", 0o644],
  ];
  for (const [from, name, mode] of payload) {
    if (!existsSync(from)) fail(`payload file missing: ${from}`);
    const to = path.join(stage, name);
    copyFileSync(from, to);
    chmodSync(to, mode);
  }

  const epoch = sourceDateEpoch ?? 0;
  if (!Number.isSafeInteger(epoch) || epoch < 0)
    fail("sourceDateEpoch must be a non-negative integer");

  // The official connector packages ride in the tarball too:
  // connectors-bundle/ (catalog.json + dist/<id>/) next to the binary,
  // produced by the independent connector build (node/bun only). The build
  // fails closed when a connector lacks a valid source connector.json, and
  // that failure propagates here — a shipment without the trusted packages
  // is a build bug, never a silent skip. install-linux.sh places the bundle
  // and pins MUNDUS_CONNECTORS_BUNDLE_DIR in the installed user unit.
  stageConnectorsBundle({
    root,
    bundleDir: path.join(stage, BUNDLE_DIR_NAME),
    sourceDateEpoch: epoch,
    log,
  });

  // GNU tar flags pin every volatile header field; Node's zlib gzip header
  // carries mtime 0, so the .tar.gz bytes depend only on the payload.
  const tar = run(
    "tar",
    [
      "-c",
      "--sort=name",
      "--format=gnu",
      `--mtime=@${epoch}`,
      "--owner=0",
      "--group=0",
      "--numeric-owner",
      "-C",
      stageParent,
      stem,
    ],
    // Binary stdout: the tar stream is not text.
    { cwd: root, encoding: "buffer" },
  );
  if (tar.status !== 0) fail(`tar exited ${tar.status}: ${tar.stderr}`);
  const packed = zlib.gzipSync(tar.stdout, { level: 9 });

  mkdirSync(outDir, { recursive: true });
  const file = path.join(outDir, `${stem}.tar.gz`);
  writeFileSync(file, packed);
  const sha512 = createHash("sha512").update(packed).digest("hex");
  writeFileSync(`${file}.sha512`, `${sha512}  ${stem}.tar.gz\n`);
  writeFileSync(path.join(outDir, `mundus-server-bom-${version}-linux.json`), bom.bytes);
  rmSync(stageParent, { recursive: true, force: true });

  // KOS-350: the publish handoff needs manifest.json + a local receipt, the
  // same pair build-desktop.mjs emits for win/mac. The receipt and manifest
  // stay local — publish-release.mjs --platform linux uploads tarball +
  // manifest and merges platforms.linux into the release.
  const { files } = await emitReleaseFeeds({
    outputDir: outDir,
    platform: SERVER_PLATFORM,
    version,
    bom,
    installerFile: file,
    log,
  });
  const receipt = await createReceipt({
    outputDir: outDir,
    platform: SERVER_PLATFORM,
    version,
    currentCommit: commit,
    bom,
    files,
  });
  const receiptPath = path.join(outDir, RELEASE_RECEIPT_FILE);
  await writeReceipt(receiptPath, receipt);
  log(`Release manifest + receipt emitted for the publish handoff: ${receiptPath}`);

  return { skipped: false, file, sha512, size: packed.length, version, stem, receiptPath };
}

/** HEAD commit time, the default SOURCE_DATE_EPOCH for reproducible packs. */
export function headCommitEpoch(root = SCRIPT_ROOT) {
  const result = run("git", ["log", "-1", "--format=%ct"], { cwd: root });
  if (result.status !== 0) return 0;
  const epoch = Number(result.stdout.trim());
  return Number.isSafeInteger(epoch) && epoch >= 0 ? epoch : 0;
}

async function main() {
  const args = process.argv.slice(2);
  const options = { root: SCRIPT_ROOT, commit: undefined };
  for (let i = 0; i < args.length; i += 1) {
    const arg = args[i];
    if (arg === "--skip-build") options.skipBuild = true;
    else if (arg === "--skip-if-no-bin-target") options.allowMissingBinTarget = true;
    else if (arg === "--out-dir")
      options.outDir = path.resolve(args[++i] ?? fail("--out-dir needs a value"));
    else if (arg === "--help" || arg === "-h") {
      console.log(
        "usage: node desktop/scripts/build-server-tarball.mjs [--skip-build] [--skip-if-no-bin-target] [--out-dir DIR]",
      );
      return;
    } else fail(`Unknown argument "${arg}"`);
  }
  const commit = run("git", ["rev-parse", "HEAD"], { cwd: SCRIPT_ROOT }).stdout.trim();
  const log = (...line) => console.log("[build-server-tarball]", ...line);
  const result = await buildServerTarball({
    ...options,
    commit,
    sourceDateEpoch: headCommitEpoch(SCRIPT_ROOT),
    log,
  });
  if (result.skipped) return;
  log(`wrote ${result.file}`);
  log(`sha512 ${result.sha512}`);
  log(`size ${result.size} bytes, version ${result.version}`);
  log("next: extract the tarball and run ./install-linux.sh (see docs/linux-server.md)");
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  main().catch((error) => {
    console.error(`[build-server-tarball] FATAL: ${error.message}`);
    process.exit(1);
  });
}
