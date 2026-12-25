import assert from "node:assert/strict";
import { mkdir, mkdtemp, readFile, writeFile } from "node:fs/promises";
import os from "node:os";
import path from "node:path";
import { test } from "node:test";
import { bytes, documentHash } from "./release-utils.mjs";
import { deriveReleaseBom } from "./release-bom.mjs";

const COMMIT = "a".repeat(40);
const repoRoot = path.resolve(import.meta.dirname, "..", "..");

async function fixture({ win = "0.10.0", node = "24.15.0", rust = "1.95.0", api = "1.0.0" } = {}) {
  const root = await mkdtemp(path.join(os.tmpdir(), "mundus-bom-"));
  await mkdir(path.join(root, "desktop"));
  await mkdir(path.join(root, "runtime", "crates", "engine-base", "src"), { recursive: true });
  await writeFile(path.join(root, "desktop", "release-versions.json"), JSON.stringify({ win }));
  await writeFile(path.join(root, "toolchain.json"), JSON.stringify({ node, rust }));
  await writeFile(
    path.join(root, "runtime", "crates", "engine-base", "src", "protocol_version.rs"),
    `pub const API_VERSION: &str = "${api}";\n`,
  );
  return root;
}

test("the BOM is derived entirely from the checkout", async () => {
  const bom = await deriveReleaseBom(await fixture(), "win", COMMIT);
  assert.deepEqual(bom.value, {
    schema_version: 2,
    id: "mundus-desktop-0.10.0-win",
    release: { version: "0.10.0", channel: "production", platform: "win" },
    source: {
      repository: "makekosmos/cortex",
      commit: COMMIT,
      toolchain: {
        node: "24.15.0",
        rust: "1.95.0",
        target: "x86_64-pc-windows-msvc",
      },
    },
    compatibility: { engine_api: "1.0.0" },
  });
  assert.deepEqual(bom.bytes, bytes(bom.value));
  assert.equal(bom.digest, documentHash(bom.bytes));
});

test("the same checkout always yields the same BOM bytes", async () => {
  const root = await fixture();
  const first = await deriveReleaseBom(root, "win", COMMIT);
  const second = await deriveReleaseBom(root, "win", COMMIT);
  assert.equal(first.digest, second.digest);
  const other = await deriveReleaseBom(root, "win", "b".repeat(40));
  assert.notEqual(first.digest, other.digest);
});

test("the real repository pins derive a valid BOM", async () => {
  const bom = await deriveReleaseBom(repoRoot, "win", COMMIT);
  const versions = JSON.parse(
    await readFile(path.join(repoRoot, "desktop", "release-versions.json"), "utf8"),
  );
  assert.equal(bom.value.release.version, versions.win);
  assert.equal(bom.value.id, `mundus-desktop-${versions.win}-win`);
  // The server BOM derives from the same checkout on the product version.
  const server = await deriveReleaseBom(repoRoot, "linux", COMMIT);
  assert.equal(server.value.release.version, versions.win);
  assert.equal(server.value.id, `mundus-server-${versions.win}-linux`);
  assert.equal(server.value.source.toolchain.target, "x86_64-unknown-linux-gnu");
});

test("an unknown platform or a malformed commit is rejected", async () => {
  const root = await fixture();
  await assert.rejects(
    () => deriveReleaseBom(root, "freebsd", COMMIT),
    /Unknown platform "freebsd"/,
  );
  await assert.rejects(() => deriveReleaseBom(root, "win", "abc"), /40-character/);
  await assert.rejects(() => deriveReleaseBom(root, "win", "A".repeat(40)), /40-character/);
});

test("linux derives a server BOM on the product version (no own pin key)", async () => {
  const root = await fixture();
  // The fixture pins only win: the server reads the product version from
  // there (KOS-233), so no linux key is needed in release-versions.json.
  const linux = await deriveReleaseBom(root, "linux", COMMIT);
  assert.equal(linux.value.id, "mundus-server-0.10.0-linux");
  assert.equal(linux.value.release.platform, "linux");
  assert.equal(linux.value.release.version, "0.10.0");
  assert.equal(linux.value.source.toolchain.target, "x86_64-unknown-linux-gnu");
  // The desktop BOMs are byte-identical to before: same id shape.
  const win = await deriveReleaseBom(root, "win", COMMIT);
  assert.equal(win.value.id, "mundus-desktop-0.10.0-win");
});

test("win-server derives a server BOM on the product version (no own pin key)", async () => {
  const root = await fixture();
  // Same KOS-233 rule as linux: the Windows server reads the win pin, so
  // release-versions.json grows no win-server key.
  const server = await deriveReleaseBom(root, "win-server", COMMIT);
  assert.equal(server.value.id, "mundus-server-0.10.0-win-server");
  assert.equal(server.value.release.platform, "win-server");
  assert.equal(server.value.release.version, "0.10.0");
  assert.equal(server.value.source.toolchain.target, "x86_64-pc-windows-msvc");
  // The desktop Windows BOM is untouched.
  const win = await deriveReleaseBom(root, "win", COMMIT);
  assert.equal(win.value.id, "mundus-desktop-0.10.0-win");
});

test("mac derives a BOM with the apple silicon target (KOS-349)", async () => {
  const root = await fixture();
  // fixture only writes win; add the mac pin at the same product version.
  const { writeFile } = await import("node:fs/promises");
  await writeFile(
    path.join(root, "desktop", "release-versions.json"),
    JSON.stringify({ win: "0.10.0", mac: "0.10.0" }),
  );
  const mac = await deriveReleaseBom(root, "mac", COMMIT);
  assert.equal(mac.value.id, "mundus-desktop-0.10.0-mac");
  assert.equal(mac.value.release.platform, "mac");
  assert.equal(mac.value.source.toolchain.target, "aarch64-apple-darwin");
});

test("every pin must be present and semantic", async () => {
  const cases = [
    [{ win: null }, /release-versions\.json win/],
    [{ node: "24" }, /toolchain\.json node/],
    [{ rust: null }, /toolchain\.json rust/],
    [{ api: "one" }, /runtime API_VERSION/],
  ];
  for (const [overrides, error] of cases) {
    const root = await fixture(overrides);
    await assert.rejects(() => deriveReleaseBom(root, "win", COMMIT), error);
  }
});
