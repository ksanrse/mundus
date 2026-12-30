#!/usr/bin/env node
// `verify-build-info.mjs official|unofficial <binary...>`: every binary has to
// report the expected kind of build. A release that ships an unofficial binary
// would open an empty database for the user; a pull request build that claims
// to be official could open the real one.
import { execFileSync } from "node:child_process";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import process from "node:process";
import { pathToFileURL } from "node:url";

/** The line `--build-info` prints, with nothing of the user's within reach. */
function buildInfo(binary) {
  const home = mkdtempSync(path.join(tmpdir(), "mundus-build-info-"));
  try {
    const env = { ...process.env, HOME: home, USERPROFILE: home, APPDATA: home };
    env.LOCALAPPDATA = home;
    env.MUNDUS_DATA_DIR = path.join(home, "data");
    return execFileSync(binary, ["--build-info"], {
      env,
      encoding: "utf8",
      timeout: 30_000,
    }).trim();
  } finally {
    rmSync(home, { recursive: true, force: true });
  }
}

export function verifyBuildInfo(kind, binaries, read = buildInfo) {
  if (kind !== "official" && kind !== "unofficial") {
    throw new Error(`build kind must be official or unofficial, got ${kind}`);
  }
  if (binaries.length === 0) throw new Error("no binaries to verify");
  for (const binary of binaries) {
    const line = read(binary);
    if (line !== `mundus-build: ${kind}`) {
      throw new Error(`${binary}: expected an ${kind} build, --build-info printed "${line}"`);
    }
  }
}

if (import.meta.url === pathToFileURL(process.argv[1] ?? "").href) {
  const [kind, ...binaries] = process.argv.slice(2);
  verifyBuildInfo(kind, binaries);
  console.log(`build-info: ${binaries.length} binaries are ${kind}`);
}
