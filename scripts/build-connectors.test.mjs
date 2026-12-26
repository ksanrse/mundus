// The build script end to end: the real catalog builds into a throwaway out
// dir with verifiable hashes, and each refusal path (syntax error, failing
// test, manifest lint, secret shape, TypeScript without bun) fails closed.
// Everything runs in a temp dir; no Engine, no network, no repo writes.

import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { mkdtempSync, mkdirSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const buildScript = path.join(root, "scripts", "build-connectors.mjs");

function runBuild(args) {
  return spawnSync(process.execPath, [buildScript, ...args], { encoding: "utf8", cwd: root });
}

function sha256File(file) {
  return createHash("sha256").update(readFileSync(file)).digest("hex");
}

function digestOf(files) {
  return createHash("sha256")
    .update(
      Object.entries(files)
        .map(([name, hash]) => `${hash}  ${name}\n`)
        .join(""),
    )
    .digest("hex");
}

/** A throwaway repo root holding only connectors/, removed after the test. */
function fixture(t, entries, files) {
  const dir = mkdtempSync(path.join(tmpdir(), "build-connectors-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  mkdirSync(path.join(dir, "connectors"), { recursive: true });
  writeFileSync(
    path.join(dir, "connectors", "registry.json"),
    JSON.stringify({ connectors: entries }),
  );
  for (const [name, text] of Object.entries(files)) {
    const full = path.join(dir, "connectors", name);
    mkdirSync(path.dirname(full), { recursive: true });
    writeFileSync(full, text);
  }
  return dir;
}

const entry = (id, connection) => ({
  id,
  name: id,
  description: `${id} connector`,
  connection: [connection ?? { type: "file", label: "file", run: "node run.mjs" }],
});

test("the real catalog builds with hashes that verify against the payload", (t) => {
  const out = mkdtempSync(path.join(tmpdir(), "build-connectors-out-"));
  t.after(() => rmSync(out, { recursive: true, force: true }));
  const result = runBuild(["--out", out]);
  assert.equal(result.status, 0, result.stderr);

  const catalog = JSON.parse(readFileSync(path.join(out, "catalog.json"), "utf8"));
  const registry = JSON.parse(readFileSync(path.join(root, "connectors", "registry.json"), "utf8"));
  assert.equal(catalog.version, 1);
  assert.deepEqual(catalog.connectors.map((connector) => connector.id).sort(), [
    "hevy",
    "huawei-health",
  ]);
  for (const connector of catalog.connectors) {
    const payloadDir = path.join(out, connector.id);
    const integrity = JSON.parse(readFileSync(path.join(payloadDir, "integrity.json"), "utf8"));
    assert.equal(integrity.algorithm, "sha256");
    assert.equal(integrity.connector, connector.id);
    // Every hashed file is really in the payload, with the hashed bytes.
    for (const [name, hash] of Object.entries(integrity.files)) {
      assert.equal(sha256File(path.join(payloadDir, name)), hash, name);
    }
    assert.equal(integrity.digest, digestOf(integrity.files));
    assert.deepEqual(connector.integrity, {
      algorithm: "sha256",
      digest: integrity.digest,
      files: integrity.files,
    });
    // Tests stay out of the runtime payload; the manifest travels with it.
    assert.equal(
      readdirSync(payloadDir).some((name) => name.endsWith(".test.mjs")),
      false,
    );
    assert.deepEqual(
      JSON.parse(readFileSync(path.join(payloadDir, "manifest.json"), "utf8")),
      registry.connectors.find((entry) => entry.id === connector.id),
    );
  }
});

test("--connector builds only the named connector", (t) => {
  const out = mkdtempSync(path.join(tmpdir(), "build-connectors-out-"));
  t.after(() => rmSync(out, { recursive: true, force: true }));
  const result = runBuild(["--out", out, "--connector", "hevy", "--skip-tests"]);
  assert.equal(result.status, 0, result.stderr);
  const catalog = JSON.parse(readFileSync(path.join(out, "catalog.json"), "utf8"));
  assert.deepEqual(
    catalog.connectors.map((connector) => connector.id),
    ["hevy"],
  );
  assert.equal(runBuild(["--connector", "nope"]).status, 1);
});

test("a source that fails node --check fails the build", (t) => {
  const dir = fixture(t, [entry("broken")], { "broken/bad.mjs": "const x = \n" });
  const result = runBuild(["--root", dir, "--out", path.join(dir, "dist"), "--skip-tests"]);
  assert.equal(result.status, 1);
  assert.match(result.stderr, /bad\.mjs fails node --check/);
});

test("a failing connector test fails the build", (t) => {
  const dir = fixture(t, [entry("flaky")], {
    "flaky/ok.mjs": "export const ok = true;\n",
    "flaky/ok.test.mjs":
      'import assert from "node:assert/strict";\nimport test from "node:test";\ntest("nope", () => assert.equal(1, 2));\n',
  });
  const result = runBuild(["--root", dir, "--out", path.join(dir, "dist")]);
  assert.equal(result.status, 1);
  assert.match(result.stderr, /tests failed/);
});

test("a TypeScript source is transpiled to js in the payload", (t) => {
  const bun = spawnSync("bun", ["--version"], { encoding: "utf8" });
  assert.equal(bun.status, 0, "bun from toolchain.json must be on PATH");
  const dir = fixture(t, [entry("tsy")], {
    "tsy/module.ts": "export const answer: number = 42;\n",
  });
  const out = path.join(dir, "dist");
  const result = runBuild(["--root", dir, "--out", out, "--skip-tests"]);
  assert.equal(result.status, 0, result.stderr);
  const emitted = readFileSync(path.join(out, "tsy", "module.js"), "utf8");
  assert.match(emitted, /42/);
  assert.doesNotMatch(emitted, /: number/);
  const integrity = JSON.parse(readFileSync(path.join(out, "tsy", "integrity.json"), "utf8"));
  assert.deepEqual(Object.keys(integrity.files).sort(), ["manifest.json", "module.js"]);
});

test("an api connection without a keyFile/keyEnv is refused", (t) => {
  const dir = fixture(t, [entry("leaky", { type: "api", label: "key" })], {
    "leaky/ok.mjs": "export const ok = true;\n",
  });
  const result = runBuild(["--root", dir, "--out", path.join(dir, "dist"), "--skip-tests"]);
  assert.equal(result.status, 1);
  assert.match(result.stderr, /must name a keyFile or keyEnv/);
});

test("a secret-shaped literal in a source is refused", (t) => {
  const dir = fixture(t, [entry("secret")], {
    "secret/ok.mjs": `export const token = "ghp_${"a".repeat(30)}";\n`,
  });
  const result = runBuild(["--root", dir, "--out", path.join(dir, "dist"), "--skip-tests"]);
  assert.equal(result.status, 1);
  assert.match(result.stderr, /secret pattern/);
});

test("a registry entry without its directory is refused", (t) => {
  const dir = fixture(t, [entry("ghost")], {});
  const result = runBuild(["--root", dir, "--out", path.join(dir, "dist"), "--skip-tests"]);
  assert.equal(result.status, 1);
  assert.match(result.stderr, /does not exist/);
});
