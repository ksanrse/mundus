// Paths live under a throwaway home; the real folders are never opened.
import assert from "node:assert/strict";
import { mkdirSync, mkdtempSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir, userInfo } from "node:os";
import path from "node:path";
import { after, test } from "node:test";

import {
  assertNotLive,
  assertUnofficialBinary,
  assertUnofficialLock,
  touchesLiveData,
} from "./data-guard.mjs";
import { readEngineLock, resolveDataDir } from "./engine-rpc.mjs";

const home = mkdtempSync(path.join(tmpdir(), "mundus-js-guard-"));
after(() => rmSync(home, { recursive: true, force: true }));
const support = path.join(home, "Library", "Application Support");
mkdirSync(path.join(support, "Mundus", "logs"), { recursive: true });
mkdirSync(path.join(home, "work"), { recursive: true });
const roots = ["Mundus", "Kosmos"].map((name) => path.join(support, name)); // MIGRATION(KOS-267)
const at = (relative) => `${home}${path.sep}${relative.split("/").join(path.sep)}`;

test("live folders are refused, however they are spelled", () => {
  const paths = [
    "Library/Application Support/Mundus",
    "Library/Application Support/Mundus/ark.db",
    "Library/Application Support/Kosmos/engine.lock.json",
    "Library/Application Support/Mundus Dev/../Mundus",
    "Library/Application Support",
  ];
  if (process.platform !== "linux") paths.push("library/application support/MUNDUS/ark.db");
  if (process.platform !== "win32") {
    symlinkSync(path.join(support, "Mundus"), path.join(home, "work", "alias"));
    symlinkSync(path.join(support, "Kosmos", "ark.db"), path.join(home, "work", "dangling"));
    paths.push("work/alias/ark.db", "work/dangling");
  }
  for (const relative of paths) {
    assert.equal(touchesLiveData(at(relative), roots), true, relative);
    assert.throws(() => assertNotLive(at(relative), roots), /рабочие данные/);
  }
  for (const relative of ["Library/Application Support/Mundus Dev/ark.db", "work/Mundus"]) {
    assert.equal(assertNotLive(at(relative), roots), at(relative));
  }
});

test("the default and the override of connector scripts never reach live data", () => {
  // Only paths are compared: nothing below the real home is opened.
  // Whoever runs the tests may have pointed them at their own folder.
  const { MUNDUS_DATA_DIR: _, KOSMOS_DATA_DIR: __, ...env } = process.env;
  assert.match(resolveDataDir({ env }), /Mundus Dev|mundus/i);
  assert.throws(
    () => resolveDataDir({ env: { ...process.env, MUNDUS_DATA_DIR: realLiveDir() } }),
    /рабочие данные/,
  );
});

function realLiveDir() {
  const base =
    process.platform === "darwin"
      ? ["Library", "Application Support"]
      : process.platform === "win32"
        ? ["AppData", "Roaming"]
        : [".config"];
  return path.join(userInfo().homedir, ...base, "Mundus");
}

test("only binaries built from source may be started", () => {
  const binary = (name, body) => {
    const file = path.join(home, name);
    writeFileSync(file, body);
    return file;
  };
  const ours = binary("ours", "\0mundus-build: unofficial\0");
  assert.equal(assertUnofficialBinary(ours), ours);
  for (const official of [binary("official", "mundus-build: official"), binary("old", "old")]) {
    assert.throws(() => assertUnofficialBinary(official), /не запускает официальный Engine/);
  }
});

test("a lock that does not say unofficial is refused", async () => {
  const lockPath = path.join(home, "work", "engine.lock.json");
  const lock = { http_port: 1, auth_token: "t", api_version: "1.0.0" };
  for (const official of [{}, { official_build: true }, { official_build: null }]) {
    writeFileSync(lockPath, JSON.stringify({ ...lock, ...official }));
    await assert.rejects(readEngineLock(lockPath), /official_build/);
  }
  writeFileSync(lockPath, JSON.stringify({ ...lock, official_build: false }));
  assert.equal((await readEngineLock(lockPath)).httpPort, 1);
  assert.throws(() => assertUnofficialLock({}, lockPath), /official_build/);
});

test("a custom folder with an official lock is refused", () => {
  const folder = path.join(home, "custom");
  mkdirSync(folder, { recursive: true });
  for (const text of ['{"official_build":true}', "{}", "not json"]) {
    writeFileSync(path.join(folder, "engine.lock.json"), text);
    assert.throws(() => assertNotLive(path.join(folder, "ark.db")), /official_build/);
  }
  writeFileSync(path.join(folder, "engine.lock.json"), '{"official_build":false}');
  assert.equal(assertNotLive(folder), folder);
  // The marker outlives the lock.
  rmSync(path.join(folder, "engine.lock.json"));
  writeFileSync(path.join(folder, "official-data.json"), '{"official_build":true}');
  assert.throws(() => assertNotLive(path.join(folder, "ark.db")), /official_build/);
});
