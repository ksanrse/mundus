import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import {
  expectedChannel,
  renderReadmeToolchainBadges,
  renderRustToolchain,
} from "./check-toolchain.mjs";

test("the checked-in rust-toolchain.toml is an exact render of toolchain.json", () => {
  const expected = expectedChannel(readFileSync("toolchain.json", "utf8"));
  const actual = readFileSync("rust-toolchain.toml", "utf8").replace(/\r\n/g, "\n");
  assert.equal(actual, renderRustToolchain(expected));
});

test("the checked-in README badges are an exact render of toolchain.json", () => {
  const toolchainJson = readFileSync("toolchain.json", "utf8");
  const actual = readFileSync("README.md", "utf8");
  assert.equal(actual, renderReadmeToolchainBadges(actual, toolchainJson));
});

test("README badges follow the Rust, just and Bun pins", () => {
  const readme = [
    'src="https://img.shields.io/badge/rust-1.95.0-ce422b?style=for-the-badge&logo=rust&logoColor=white"',
    'src="https://img.shields.io/badge/just-commands-6c5cff?style=for-the-badge&logo=just&logoColor=white"',
    'src="https://img.shields.io/badge/bun-1.4.4-14151a?style=for-the-badge&logo=bun&logoColor=white"',
  ].join("\n");
  const rendered = renderReadmeToolchainBadges(
    readme,
    JSON.stringify({ rust: "1.100.1", just: "1.59.0", bun: "1.4.5" }),
  );
  assert.match(rendered, /badge\/rust-1\.100\.1-ce422b/);
  assert.match(rendered, /badge\/just-1\.59\.0-6c5cff/);
  assert.match(rendered, /badge\/bun-1\.4\.5-14151a/);
});

test("README badge rendering fails closed when a badge is missing", () => {
  const pins = JSON.stringify({ rust: "1.100.1", just: "1.59.0", bun: "1.4.5" });
  assert.throws(() => renderReadmeToolchainBadges("", pins), /exactly one rust badge/);
});

test("a drifted components line no longer matches the render", () => {
  const rendered = renderRustToolchain("1.95.0");
  const drifted = rendered.replace(
    'components = ["rustfmt", "clippy"]',
    'components = ["rustfmt"]',
  );
  assert.notEqual(drifted, rendered);
});

test("expectedChannel reads toolchain.json rust and rejects a missing pin", () => {
  assert.equal(expectedChannel('{"node": "24.15.0", "rust": "1.95.0"}'), "1.95.0");
  assert.throws(() => expectedChannel('{"node": "24.15.0"}'), /rust/);
});
