// The build script end to end: a fixture catalog with valid source manifests
// builds into a throwaway out dir with a Rust-shaped connector.json whose
// hashes verify against the payload, and every refusal path (missing or
// invalid source manifest, entry absent from the payload, syntax error,
// failing test, manifest lint, secret shape, TypeScript without bun) fails
// closed. Everything runs in a temp dir; no Engine, no network, no repo writes.
// The real-catalog test builds the actual connectors/ tree (source manifests
// of record included) and verifies the emitted packages end to end.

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

function runBuild(args, env = {}) {
  return spawnSync(process.execPath, [buildScript, ...args], {
    encoding: "utf8",
    cwd: root,
    env: { ...process.env, ...env },
  });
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
    writeFileSync(full, typeof text === "string" ? text : JSON.stringify(text, null, 2));
  }
  return dir;
}

const entry = (id, connection) => ({
  id,
  name: id,
  description: `${id} connector`,
  connection: [connection ?? { type: "file", label: "file", run: "node run.mjs" }],
});

/** A valid source manifest for `id`; override fields per test as needed. */
const sourceManifest = (id, overrides = {}) => ({
  id,
  name: `${id} package`,
  version: "1.2.3",
  entry: "entry.mjs",
  permissions: ["objects.upsert"],
  ...overrides,
});

/** A fixture root whose one connector builds successfully. */
function buildableFixture(t, overrides = {}) {
  const id = "demo";
  const dir = fixture(t, [entry(id)], {
    [`${id}/entry.mjs`]: "export function main() { return { ok: true }; }\n",
    [`${id}/lib.mjs`]: "export const lib = 1;\n",
    [`${id}/connector.json`]: sourceManifest(id, overrides),
  });
  return { dir, id, out: path.join(dir, "dist") };
}

test("the real catalog builds Rust-shaped packages that verify", (t) => {
  // connectors/<id>/connector.json (the package manifest of record, owned by
  // the conn-catalog slice) is on the base, so the real build must succeed
  // and emit connector.json packages whose entrySha256 pins the built entry
  // and whose catalog digests verify against the payload bytes.
  const out = mkdtempSync(path.join(tmpdir(), "build-connectors-out-"));
  t.after(() => rmSync(out, { recursive: true, force: true }));
  const result = runBuild(["--out", out, "--skip-tests"]);
  assert.equal(result.status, 0, result.stderr);

  const catalog = JSON.parse(readFileSync(path.join(out, "catalog.json"), "utf8"));
  const registry = JSON.parse(readFileSync(path.join(root, "connectors", "registry.json"), "utf8"));
  assert.deepEqual(
    catalog.connectors.map((connector) => connector.id).sort(),
    registry.connectors.map((entry) => entry.id).sort(),
  );
  for (const connector of catalog.connectors) {
    const payloadDir = path.join(out, connector.id);
    const manifest = JSON.parse(readFileSync(path.join(payloadDir, "connector.json"), "utf8"));
    assert.deepEqual(Object.keys(manifest), [
      "id",
      "name",
      "version",
      "entry",
      "entrySha256",
      "permissions",
    ]);
    assert.equal(manifest.id, connector.id);
    assert.match(manifest.entrySha256, /^[0-9a-f]{64}$/);
    assert.equal(manifest.entrySha256, sha256File(path.join(payloadDir, manifest.entry)));
    assert.equal(connector.entrySha256, manifest.entrySha256);
    assert.equal(connector.payload, `dist/${connector.id}`);
    const integrity = JSON.parse(readFileSync(path.join(payloadDir, "integrity.json"), "utf8"));
    assert.equal(integrity.algorithm, "sha256");
    assert.equal(integrity.digest, digestOf(integrity.files));
    for (const [name, hash] of Object.entries(integrity.files)) {
      assert.equal(sha256File(path.join(payloadDir, name)), hash, name);
    }
    assert.deepEqual(connector.integrity, {
      algorithm: "sha256",
      digest: integrity.digest,
      files: integrity.files,
    });
  }
});

test("a valid source manifest builds a Rust-shaped package that verifies", (t) => {
  const { dir, id, out } = buildableFixture(t);
  const result = runBuild(["--root", dir, "--out", out, "--skip-tests"]);
  assert.equal(result.status, 0, result.stderr);

  const payloadDir = path.join(out, id);
  // connector.json carries exactly the six Rust fields, in struct order.
  const manifestText = readFileSync(path.join(payloadDir, "connector.json"), "utf8");
  const manifest = JSON.parse(manifestText);
  assert.deepEqual(Object.keys(manifest), [
    "id",
    "name",
    "version",
    "entry",
    "entrySha256",
    "permissions",
  ]);
  assert.deepEqual(manifest, {
    id,
    name: `${id} package`,
    version: "1.2.3",
    entry: "entry.mjs",
    entrySha256: sha256File(path.join(payloadDir, "entry.mjs")),
    permissions: ["objects.upsert"],
  });
  assert.match(manifest.entrySha256, /^[0-9a-f]{64}$/);
  // The old registry-shaped manifest.json is gone: one manifest authority.
  assert.equal(readdirSync(payloadDir).includes("manifest.json"), false);

  // integrity.json covers every payload file including connector.json.
  const integrity = JSON.parse(readFileSync(path.join(payloadDir, "integrity.json"), "utf8"));
  assert.equal(integrity.algorithm, "sha256");
  assert.deepEqual(Object.keys(integrity.files).sort(), ["connector.json", "entry.mjs", "lib.mjs"]);
  for (const [name, hash] of Object.entries(integrity.files)) {
    assert.equal(sha256File(path.join(payloadDir, name)), hash, name);
  }
  assert.equal(integrity.digest, digestOf(integrity.files));

  // catalog.json carries id, version, the entry pin and the sha256 digests,
  // with bundle-root-relative payload paths per the layout contract.
  const catalog = JSON.parse(readFileSync(path.join(out, "catalog.json"), "utf8"));
  assert.equal(catalog.version, 1);
  assert.equal(catalog.connectors.length, 1);
  const listed = catalog.connectors[0];
  assert.equal(listed.id, id);
  assert.equal(listed.version, "1.2.3");
  assert.equal(listed.entry, "entry.mjs");
  assert.equal(listed.entrySha256, manifest.entrySha256);
  assert.deepEqual(listed.permissions, ["objects.upsert"]);
  assert.equal(listed.payload, `dist/${id}`);
  assert.deepEqual(listed.integrity, {
    algorithm: "sha256",
    digest: integrity.digest,
    files: integrity.files,
  });
  // The store fields ride along for the Manager store UI.
  assert.equal(listed.description, `${id} connector`);
});

test("SOURCE_DATE_EPOCH pins the builtAt timestamps", (t) => {
  const { dir, out } = buildableFixture(t);
  const result = runBuild(["--root", dir, "--out", out, "--skip-tests"], {
    SOURCE_DATE_EPOCH: "1700000000",
  });
  assert.equal(result.status, 0, result.stderr);
  const catalog = JSON.parse(readFileSync(path.join(out, "catalog.json"), "utf8"));
  assert.equal(catalog.builtAt, "2023-11-14T22:13:20.000Z");
  const integrity = JSON.parse(readFileSync(path.join(out, "demo", "integrity.json"), "utf8"));
  assert.equal(integrity.builtAt, "2023-11-14T22:13:20.000Z");
  const bad = runBuild(["--root", dir, "--out", out, "--skip-tests"], {
    SOURCE_DATE_EPOCH: "yesterday",
  });
  assert.equal(bad.status, 1);
  assert.match(bad.stderr, /SOURCE_DATE_EPOCH must be a non-negative integer/);
});

test("--connector builds only the named connector", (t) => {
  const dir = fixture(t, [entry("alpha"), entry("beta")], {
    "alpha/entry.mjs": "export const a = 1;\n",
    "alpha/connector.json": sourceManifest("alpha"),
    "beta/entry.mjs": "export const b = 1;\n",
    "beta/connector.json": sourceManifest("beta"),
  });
  const out = path.join(dir, "dist");
  const result = runBuild(["--root", dir, "--out", out, "--connector", "alpha", "--skip-tests"]);
  assert.equal(result.status, 0, result.stderr);
  const catalog = JSON.parse(readFileSync(path.join(out, "catalog.json"), "utf8"));
  assert.deepEqual(
    catalog.connectors.map((connector) => connector.id),
    ["alpha"],
  );
  assert.equal(runBuild(["--root", dir, "--connector", "nope"]).status, 1);
});

test("a connector without a source connector.json fails closed", (t) => {
  const dir = fixture(t, [entry("demo")], { "demo/entry.mjs": "export const ok = true;\n" });
  const result = runBuild(["--root", dir, "--out", path.join(dir, "dist"), "--skip-tests"]);
  assert.equal(result.status, 1);
  assert.match(result.stderr, /missing source manifest connectors\/demo\/connector\.json/);
  assert.match(result.stderr, /registry\.json is the store catalog/);
});

test("a source manifest that is not valid ConnectorManifest shape fails closed", (t) => {
  const cases = [
    ["a version that is not semver", { version: "1.2" }, /is not semver/],
    ["an id outside the Rust charset", { id: "Demo" }, /lowercase \[a-z0-9\._-\]/],
    ["an id that does not match the registry", { id: "other" }, /does not match the registry id/],
    ["an entry with a path separator", { entry: "sub/entry.mjs" }, /single file name/],
    ["an empty permission string", { permissions: [""] }, /non-empty strings/],
    ["permissions that are not an array", { permissions: "objects.upsert" }, /non-empty strings/],
  ];
  for (const [label, overrides, expected] of cases) {
    const { dir, out } = buildableFixture(t, overrides);
    const result = runBuild(["--root", dir, "--out", out, "--skip-tests"]);
    assert.equal(result.status, 1, label);
    assert.match(result.stderr, expected, label);
  }
});

test("an entry absent from the built payload root fails closed", (t) => {
  const { dir, out } = buildableFixture(t, { entry: "nope.mjs" });
  const result = runBuild(["--root", dir, "--out", out, "--skip-tests"]);
  assert.equal(result.status, 1);
  assert.match(result.stderr, /not in the built payload root/);
});

test("a source that fails node --check fails the build", (t) => {
  const dir = fixture(t, [entry("broken")], {
    "broken/bad.mjs": "const x = \n",
    "broken/connector.json": sourceManifest("broken", { entry: "bad.mjs" }),
  });
  const result = runBuild(["--root", dir, "--out", path.join(dir, "dist"), "--skip-tests"]);
  assert.equal(result.status, 1);
  assert.match(result.stderr, /bad\.mjs fails node --check/);
});

test("a failing connector test fails the build", (t) => {
  const dir = fixture(t, [entry("flaky")], {
    "flaky/ok.mjs": "export const ok = true;\n",
    "flaky/ok.test.mjs":
      'import assert from "node:assert/strict";\nimport test from "node:test";\ntest("nope", () => assert.equal(1, 2));\n',
    "flaky/connector.json": sourceManifest("flaky", { entry: "ok.mjs" }),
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
    "tsy/connector.json": sourceManifest("tsy", { entry: "module.js" }),
  });
  const out = path.join(dir, "dist");
  const result = runBuild(["--root", dir, "--out", out, "--skip-tests"]);
  assert.equal(result.status, 0, result.stderr);
  const emitted = readFileSync(path.join(out, "tsy", "module.js"), "utf8");
  assert.match(emitted, /42/);
  assert.doesNotMatch(emitted, /: number/);
  // The entry pin covers the BUILT file, and the manifest parses as the
  // Rust shape with the transpiled entry name.
  const manifest = JSON.parse(readFileSync(path.join(out, "tsy", "connector.json"), "utf8"));
  assert.equal(manifest.entry, "module.js");
  assert.equal(manifest.entrySha256, sha256File(path.join(out, "tsy", "module.js")));
  const integrity = JSON.parse(readFileSync(path.join(out, "tsy", "integrity.json"), "utf8"));
  assert.deepEqual(Object.keys(integrity.files).sort(), ["connector.json", "module.js"]);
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
