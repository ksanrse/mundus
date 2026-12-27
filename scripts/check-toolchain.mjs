#!/usr/bin/env node
// toolchain.json is the single source for tool versions: CI installs them,
// the release BOM records them, rust-toolchain.toml mirrors Rust for rustup,
// and README badges mirror the pins for humans. `--write` regenerates the
// mirror and badges after a toolchain.json bump, keeping one number to edit.
import { readFile, writeFile } from "node:fs/promises";
import { pathToFileURL } from "node:url";

const TOOLCHAIN_JSON = "toolchain.json";
const RUST_TOOLCHAIN_TOML = "rust-toolchain.toml";
const README = "README.md";
const BADGES = {
  rust: { color: "ce422b", logo: "rust" },
  just: { color: "6c5cff", logo: "just" },
  bun: { color: "14151a", logo: "bun" },
};

export function renderRustToolchain(channel) {
  return `# Channel is the local mirror of toolchain.json "rust" — CI installs that pin,
# so rustup must select the same version or local gates drift from CI.
# scripts/check-toolchain.mjs enforces the match; bump toolchain.json and run
# \`node scripts/check-toolchain.mjs --write\` to regenerate this file.
[toolchain]
channel = "${channel}"
profile = "minimal"
components = ["rustfmt", "clippy"]
`;
}

function expectedVersion(toolchain, name) {
  const version = String(toolchain[name] ?? "");
  if (!/^\d+\.\d+\.\d+$/.test(version))
    throw new Error(`${TOOLCHAIN_JSON} has no semver "${name}" pin`);
  return version;
}

export function expectedChannel(toolchainJson) {
  return expectedVersion(JSON.parse(toolchainJson), "rust");
}

function badgeUrl(name, version) {
  const badge = BADGES[name];
  return `https://img.shields.io/badge/${name}-${version}-${badge.color}?style=for-the-badge&logo=${badge.logo}&logoColor=white`;
}

export function renderReadmeToolchainBadges(readme, toolchainJson) {
  const toolchain = JSON.parse(toolchainJson);
  let rendered = readme;
  for (const name of Object.keys(BADGES)) {
    const pattern = new RegExp(`https://img\\.shields\\.io/badge/${name}-[^"]+`, "g");
    const matches = rendered.match(pattern) ?? [];
    if (matches.length !== 1) throw new Error(`${README} must contain exactly one ${name} badge`);
    const version = expectedVersion(toolchain, name);
    rendered = rendered.replace(pattern, () => badgeUrl(name, version));
  }
  return rendered;
}

const isMain = process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href;
if (isMain) {
  const toolchainJson = await readFile(TOOLCHAIN_JSON, "utf8");
  const expected = expectedChannel(toolchainJson);
  const expectedToml = renderRustToolchain(expected);
  const actualToml = (await readFile(RUST_TOOLCHAIN_TOML, "utf8")).replace(/\r\n/g, "\n");
  const actualReadme = await readFile(README, "utf8");
  const expectedReadme = renderReadmeToolchainBadges(actualReadme, toolchainJson);
  if (process.argv[2] === "--write") {
    if (actualToml !== expectedToml) await writeFile(RUST_TOOLCHAIN_TOML, expectedToml);
    if (actualReadme !== expectedReadme) await writeFile(README, expectedReadme);
    console.log(`${RUST_TOOLCHAIN_TOML} and ${README} regenerated from ${TOOLCHAIN_JSON}`);
  } else {
    // The file is generated, so the whole body must match the render — a
    // channel-only compare would let hand edits to profile/components or the
    // header comment pass silently.
    if (actualToml !== expectedToml)
      throw new Error(
        `${RUST_TOOLCHAIN_TOML} does not match ${TOOLCHAIN_JSON} rust = ${expected}; ` +
          `run \`node scripts/check-toolchain.mjs --write\``,
      );
    if (actualReadme !== expectedReadme)
      throw new Error(
        `${README} toolchain badges do not match ${TOOLCHAIN_JSON}; ` +
          `run \`node scripts/check-toolchain.mjs --write\``,
      );
    console.log(`Toolchain pins and README badges agree with ${TOOLCHAIN_JSON}: ${expected}`);
  }
}
