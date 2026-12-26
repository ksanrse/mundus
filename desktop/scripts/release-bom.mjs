// The release BOM records what one desktop release is built from. Every field
// is derived from the checkout at HEAD — nothing is hand-written — so the BOM
// can never drift from the source it describes. It is a build input, not a
// release asset: `createReleaseManifest` folds it into manifest.json.
//
// Store packages are not part of it: the Engine reads the unsigned
// integrations catalog at runtime and native apps come from their own
// GitHub Releases, so no package bytes ride in the installer.

import { readFile } from "node:fs/promises";
import path from "node:path";
import { bytes, documentHash, fail, readJson, semver } from "./release-utils.mjs";
import { readReleaseVersion } from "./release-version.mjs";

export const RELEASE_BOM_SCHEMA_VERSION = 2;
const REPOSITORY = "makekosmos/cortex";
const TARGETS = {
  win: "x86_64-pc-windows-msvc",
  // macos-latest is Apple Silicon; the nightly mac job builds host-native.
  mac: "aarch64-apple-darwin",
  // The headless server ships as a tarball (desktop/scripts/build-server-tarball.mjs),
  // not a desktop installer; x86_64 is the only Linux target planned.
  linux: "x86_64-unknown-linux-gnu",
  // The Windows headless server ships as a zip
  // (desktop/scripts/build-server-zip-windows.mjs) on the desktop target.
  "win-server": "x86_64-pc-windows-msvc",
};
// One product, one version (KOS-233): the server carries the Desktop product
// version, so its BOM reads the win pin — the version pin file grows no
// linux key and no version or tag changes.
export const VERSION_CHANNEL = { win: "win", mac: "mac", linux: "win", "win-server": "win" };
// The BOM id names the deliverable: desktop installer vs headless server.
const PRODUCT = {
  win: "mundus-desktop",
  mac: "mundus-desktop",
  linux: "mundus-server",
  "win-server": "mundus-server",
};
const COMMIT = /^[0-9a-f]{40}$/;

export async function deriveReleaseBom(root, platform, commit) {
  const target = TARGETS[platform] ?? fail(`Unknown platform "${platform}"`);
  if (!COMMIT.test(commit)) fail("commit must be a 40-character lowercase commit");
  const toolchain = await readJson(path.join(root, "toolchain.json"));
  const protocol = await readFile(
    path.join(root, "runtime", "crates", "engine-base", "src", "protocol_version.rs"),
    "utf8",
  );

  const version = readReleaseVersion({ root, platform: VERSION_CHANNEL[platform] });
  const engineApi = /pub const API_VERSION: &str = "([^"]+)"/.exec(protocol)?.[1];
  const value = {
    schema_version: RELEASE_BOM_SCHEMA_VERSION,
    id: `${PRODUCT[platform]}-${version}-${platform}`,
    release: { version, channel: "production", platform },
    source: {
      repository: REPOSITORY,
      commit,
      toolchain: {
        node: semver(toolchain.node, "toolchain.json node"),
        rust: semver(toolchain.rust, "toolchain.json rust"),
        target,
      },
    },
    compatibility: { engine_api: semver(engineApi, "runtime API_VERSION") },
  };
  const raw = bytes(value);
  return { value, bytes: raw, digest: documentHash(raw) };
}
