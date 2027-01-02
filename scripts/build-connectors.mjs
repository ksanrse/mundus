#!/usr/bin/env node

// Independent build for the connectors catalog: no Rust, no native rebuild,
// no package manager — node and bun from toolchain.json alone. Per connector
// of connectors/registry.json: manifest lint (shape + the keyFile/keyEnv
// pattern that keeps secrets out), `node --check` on every .mjs/.js, `bun
// build` transpile for .ts sources (only when they appear), the connector's
// tests via `node --test`, then connectors/dist/<id>/ with the runtime
// payload, connector.json and integrity.json (sha256 per payload file plus a
// digest), and connectors/dist/catalog.json — the catalog artifact whose
// integrity block the runtime worker's install path verifies before
// installing. connectors/dist is gitignored: sources are committed, dist is
// generated.
//
// Package manifest contract (the Rust ConnectorManifest in
// runtime/crates/mundus-connectors/src/manifest.rs is the authority):
// the source of truth per connector is connectors/<id>/connector.json
// carrying {id, name, version (semver), entry, permissions[]} —
// connectors/registry.json remains the STORE catalog (description/icon/
// connection for the Manager store UI), not the package manifest. The build
// reads the source manifest, copies/transpiles the payload, computes
// entrySha256 of the BUILT entry file and writes dist/<id>/connector.json
// with exactly the six Rust fields. A connector without a valid source
// manifest, or whose built package would not parse as ConnectorManifest,
// fails the build closed. catalog.json payload paths are bundle-root
// relative ("dist/<id>") per the connectors-bundle layout contract:
// packagers copy dist/* and catalog.json into <bundle>/connectors-bundle/
// verbatim. SOURCE_DATE_EPOCH (non-negative integer seconds) pins the
// builtAt timestamps so shipment bytes stay reproducible.

import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import {
  copyFileSync,
  existsSync,
  mkdirSync,
  readdirSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import path from "node:path";
import process from "node:process";
import { fileURLToPath } from "node:url";
import { builtAt, manifestShapeProblems, readSourceManifest } from "./connector-manifest.mjs";

const USAGE = `Usage: node scripts/build-connectors.mjs [options]
Builds every connector of connectors/registry.json into connectors/dist:
manifest lint, syntax check, TS->JS transpile (bun), tests, sha256 integrity,
and the Rust-shaped connector.json package manifest per connector.
  --root <dir>       repository root (default: the parent of scripts/)
  --out <dir>        output directory (default: <root>/connectors/dist)
  --skip-tests       do not run the connectors' tests
  --connector <id>   build only this connector (repeatable)
  -h, --help         this text
Environment: SOURCE_DATE_EPOCH pins the builtAt timestamps (reproducible packs).
Exit codes: 0 the catalog built, 1 a connector failed, 2 the command line is wrong.`;
const SOURCE_EXTENSIONS = new Set([".mjs", ".js", ".ts", ".mts"]);
const CONNECTION_KEYS = new Set(["type", "label", "hint", "keyEnv", "keyFile", "keyHelp", "run"]);
// High-confidence secret shapes only: a lint, not a proof — the structural
// rule in lintManifest (api connections name a keyFile/keyEnv) is the real gate.
const SECRET_PATTERNS = [
  /gh[pousr]_[A-Za-z0-9]{20,}/,
  /AKIA[0-9A-Z]{16}/,
  /sk-[A-Za-z0-9]{20,}/,
  /xox[baprs]-[A-Za-z0-9-]{10,}/,
  /-----BEGIN [A-Z ]*PRIVATE KEY-----/,
];

function fail(message) {
  throw Object.assign(new Error(message), { usage: true });
}

function parseArgs(argv) {
  const options = { root: null, out: null, skipTests: false, connectors: [], help: false };
  const valued = { "--root": "root", "--out": "out", "--connector": "connectors" };
  for (let index = 0; index < argv.length; index += 1) {
    const arg = argv[index];
    if (arg === "--skip-tests") options.skipTests = true;
    else if (arg === "-h" || arg === "--help") options.help = true;
    else if (arg in valued) {
      const value = argv[index + 1];
      if (value === undefined || value.startsWith("--")) fail(`${arg} needs a value`);
      const key = valued[arg];
      if (key === "connectors") options.connectors.push(value);
      else options[key] = value;
      index += 1;
    } else fail(`unknown argument ${arg}`);
  }
  return options;
}

function run(command, args, cwd) {
  // A nested `node --test` inherits NODE_TEST_CONTEXT from an outer runner and
  // then reports vacuously instead of running — scrub the runner's env so the
  // build behaves the same from a shell, a hook or a test.
  const env = { ...process.env };
  for (const key of Object.keys(env)) {
    if (key.startsWith("NODE_TEST")) delete env[key];
  }
  const result = spawnSync(command, args, { cwd, encoding: "utf8", env });
  if (result.error) throw new Error(`${command} failed to start: ${result.error.message}`);
  return result;
}

function sha256File(file) {
  return createHash("sha256").update(readFileSync(file)).digest("hex");
}

/** Every file under dir, relative to it, posix-style, sorted; `keep` filters. */
function listFiles(dir, keep = () => true, base = dir) {
  const found = [];
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    if (entry.name.startsWith(".") || entry.name === "node_modules") continue;
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) found.push(...listFiles(full, keep, base));
    else if (keep(entry.name)) found.push(path.relative(base, full).split(path.sep).join("/"));
  }
  return found.sort();
}

const listSources = (dir) => listFiles(dir, (name) => SOURCE_EXTENSIONS.has(path.extname(name)));

/** The manifest lint: shape first, then the no-embedded-secrets rules. */
function lintManifest(entry, dir) {
  const problems = [];
  const id = entry?.id;
  if (typeof id !== "string" || !/^[a-z0-9][a-z0-9-]*$/.test(id)) {
    problems.push(`id ${JSON.stringify(id)} is not a lowercase slug`);
  }
  for (const field of ["name", "description"]) {
    if (typeof entry?.[field] !== "string" || entry[field].trim() === "") {
      problems.push(`${field} is missing`);
    }
  }
  if (!existsSync(dir)) problems.push(`directory connectors/${id} does not exist`);
  const connections = entry?.connection;
  if (!Array.isArray(connections) || connections.length === 0) {
    problems.push("connection is not a non-empty array");
    return problems;
  }
  for (const [index, way] of connections.entries()) {
    const where = `connection ${index + 1}`;
    if (typeof way?.type !== "string" || way.type === "")
      problems.push(`${where}: type is missing`);
    if (typeof way?.label !== "string" || way.label === "")
      problems.push(`${where}: label is missing`);
    for (const key of Object.keys(way ?? {})) {
      if (!CONNECTION_KEYS.has(key)) problems.push(`${where}: unknown key "${key}"`);
    }
    if (way?.type === "api" && !way.keyFile && !way.keyEnv) {
      problems.push(
        `${where}: an api connection must name a keyFile or keyEnv, never a literal key`,
      );
    }
    if (
      way?.type !== "api" &&
      way?.type !== "oauth" &&
      (typeof way?.run !== "string" || way.run === "")
    ) {
      problems.push(`${where}: a file/offline connection needs a run command`);
    }
  }
  return problems;
}

function lintSources(dir, sources) {
  const problems = [];
  for (const relative of sources) {
    const text = readFileSync(path.join(dir, relative), "utf8");
    for (const pattern of SECRET_PATTERNS) {
      if (pattern.test(text)) problems.push(`${relative}: matches a secret pattern ${pattern}`);
    }
  }
  return problems;
}

function toolchainOf(root) {
  const toolchain = { node: process.version, bun: null };
  // bun is only required when a connector carries TypeScript sources; a
  // missing bun must not fail a plain-.mjs catalog build.
  try {
    const version = run("bun", ["--version"], root);
    if (version.status === 0) toolchain.bun = version.stdout.trim() || null;
  } catch {
    toolchain.bun = null;
  }
  const pins = path.join(root, "toolchain.json");
  if (existsSync(pins)) toolchain.pins = JSON.parse(readFileSync(pins, "utf8"));
  return toolchain;
}
/** Transpile one TypeScript source into the payload directory with bun. */
function transpile(root, dir, relative, outDir, toolchain) {
  if (toolchain.bun === null) {
    throw new Error(
      `${relative}: TypeScript sources need bun (see toolchain.json), not found on PATH`,
    );
  }
  const result = run(
    "bun",
    ["build", path.join(dir, relative), "--outdir", outDir, "--target", "node"],
    root,
  );
  if (result.status !== 0) {
    throw new Error(`${relative}: bun build failed: ${(result.stderr ?? "").trim()}`);
  }
}

function buildConnector(root, outRoot, entry, toolchain, options) {
  const id = entry.id;
  const dir = path.join(root, "connectors", id);
  const sources = existsSync(dir) ? listSources(dir) : [];
  const problems = [...lintManifest(entry, dir), ...lintSources(dir, sources)];
  if (problems.length > 0) {
    throw new Error(`connector ${id}:\n  ${problems.join("\n  ")}`);
  }
  // The package manifest of record, fail-closed before anything is built.
  const source = readSourceManifest(root, id);

  const tests = sources.filter((file) => /\.test\.m?(?:js|ts)$/.test(file));
  const runtime = sources.filter((file) => !tests.includes(file));
  for (const relative of runtime) {
    if (relative.endsWith(".ts")) continue; // .mts ends with .ts too; both go through bun
    const checked = run("node", ["--check", path.join(dir, relative)], root);
    if (checked.status !== 0) {
      throw new Error(
        `connector ${id}: ${relative} fails node --check: ${(checked.stderr ?? "").trim()}`,
      );
    }
  }

  if (!options.skipTests && tests.length > 0) {
    const tested = run(
      "node",
      ["--test", ...tests.map((file) => path.join("connectors", id, file))],
      root,
    );
    if (tested.status !== 0) {
      const tail = (tested.stdout ?? "").trim().split("\n").slice(-15).join("\n");
      throw new Error(`connector ${id}: tests failed:\n${tail}`);
    }
  }

  const payloadDir = path.join(outRoot, id);
  rmSync(payloadDir, { recursive: true, force: true });
  mkdirSync(payloadDir, { recursive: true });
  for (const relative of runtime) {
    const target = path.join(payloadDir, relative);
    mkdirSync(path.dirname(target), { recursive: true });
    if (relative.endsWith(".ts")) {
      // bun emits <basename>.js into the outdir — exactly the payload name.
      transpile(root, dir, relative, path.dirname(target), toolchain);
      const emitted = path.join(
        path.dirname(target),
        `${path.basename(relative, path.extname(relative))}.js`,
      );
      if (!existsSync(emitted)) throw new Error(`${relative}: bun emitted no ${emitted}`);
    } else {
      copyFileSync(path.join(dir, relative), target);
    }
  }

  // The Rust-shaped package manifest: entrySha256 pins the BUILT entry file.
  const entryFile = path.join(payloadDir, source.entry);
  if (!existsSync(entryFile)) {
    throw new Error(
      `connector ${id}: entry ${JSON.stringify(source.entry)} is not in the built payload root dist/${id}/`,
    );
  }
  const manifest = {
    id,
    name: source.name,
    version: source.version,
    entry: source.entry,
    entrySha256: sha256File(entryFile),
    permissions: source.permissions ?? [],
  };
  const shapeProblems = manifestShapeProblems(manifest, { requireEntrySha256: true });
  if (shapeProblems.length > 0) {
    throw new Error(
      `connector ${id}: the built connector.json would not parse as ConnectorManifest:\n  ${shapeProblems.join("\n  ")}`,
    );
  }
  writeFileSync(path.join(payloadDir, "connector.json"), `${JSON.stringify(manifest, null, 2)}\n`);

  const files = {};
  for (const relative of listFiles(payloadDir)) {
    if (relative !== "integrity.json")
      files[relative] = sha256File(path.join(payloadDir, relative));
  }
  const digest = createHash("sha256")
    .update(
      Object.entries(files)
        .map(([name, hash]) => `${hash}  ${name}\n`)
        .join(""),
    )
    .digest("hex");
  const integrity = {
    connector: id,
    builtAt: builtAt(),
    toolchain,
    algorithm: "sha256",
    files,
    digest,
  };
  writeFileSync(path.join(payloadDir, "integrity.json"), `${JSON.stringify(integrity, null, 2)}\n`);
  return { entry, id, files, digest, tests: tests.length, manifest };
}

function build(root, outRoot, options) {
  const registryPath = path.join(root, "connectors", "registry.json");
  if (!existsSync(registryPath)) throw new Error(`${registryPath} does not exist`);
  const registry = JSON.parse(readFileSync(registryPath, "utf8"));
  if (!Array.isArray(registry.connectors) || registry.connectors.length === 0) {
    throw new Error("registry.json holds no connectors");
  }
  let entries = registry.connectors;
  if (options.connectors.length > 0) {
    const wanted = new Set(options.connectors);
    entries = entries.filter((entry) => wanted.has(entry?.id));
    const missing = [...wanted].filter((id) => !entries.some((entry) => entry.id === id));
    if (missing.length > 0) {
      throw new Error(`no such connector(s) in the registry: ${missing.join(", ")}`);
    }
  }
  const toolchain = toolchainOf(root);
  const built = entries.map((entry) => buildConnector(root, outRoot, entry, toolchain, options));
  // Payload paths are bundle-root relative ("dist/<id>") per the
  // connectors-bundle layout contract: packagers place this catalog at
  // <bundle>/connectors-bundle/catalog.json next to dist/ verbatim.
  const catalog = {
    version: 1,
    builtAt: builtAt(),
    toolchain,
    connectors: built.map(({ entry, id, files, digest, manifest }) => ({
      ...entry,
      version: manifest.version,
      entry: manifest.entry,
      entrySha256: manifest.entrySha256,
      permissions: manifest.permissions,
      payload: `dist/${id}`,
      integrity: { algorithm: "sha256", digest, files },
    })),
  };
  mkdirSync(outRoot, { recursive: true });
  writeFileSync(path.join(outRoot, "catalog.json"), `${JSON.stringify(catalog, null, 2)}\n`);
  for (const { id, files, digest, tests } of built) {
    console.log(
      `${id}: ${Object.keys(files).length} payload file(s), ${tests} test file(s), sha256 ${digest.slice(0, 12)}…`,
    );
  }
  console.log(`catalog: ${path.join(outRoot, "catalog.json")} (${built.length} connector(s))`);
  return 0;
}

function main(argv) {
  let options;
  try {
    options = parseArgs(argv);
  } catch (error) {
    console.error(error.message);
    console.error(USAGE);
    return 2;
  }
  if (options.help) {
    console.log(USAGE);
    return 0;
  }
  const root = path.resolve(
    options.root ?? path.join(path.dirname(fileURLToPath(import.meta.url)), ".."),
  );
  const outRoot = path.resolve(options.out ?? path.join(root, "connectors", "dist"));
  try {
    return build(root, outRoot, options);
  } catch (error) {
    console.error(`build failed: ${error.message}`);
    return 1;
  }
}

process.exitCode = main(process.argv.slice(2));
