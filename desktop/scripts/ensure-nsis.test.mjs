#!/usr/bin/env node
import assert from "node:assert/strict";
import path from "node:path";
import test from "node:test";
import { tarExtractArgs } from "./ensure-nsis.mjs";

const cacheDir = path.join("/w", "desktop", ".tmp", "nsis");
const archive = path.join(cacheDir, "nsis-bundle-3.12.tar.gz");
const extractDir = path.join(cacheDir, "extract-AbC");

test("the extract directory reaches tar without a backslash", () => {
  // Windows CI failed with "Cannot open: D\:\a\..." because git-bash's MSYS
  // tar reads backslashes as escape characters. Forward slashes work in both
  // that tar and the bsdtar from System32.
  const dir = tarExtractArgs(archive, extractDir)[3];
  assert.ok(!dir.includes("\\"), dir);
  assert.equal(dir, extractDir.split(path.sep).join("/"));
});

test("the archive is a bare name so tar reads it from its own cwd", () => {
  const [flag, name] = tarExtractArgs(archive, extractDir);
  assert.equal(flag, "-xzf");
  assert.equal(name, "nsis-bundle-3.12.tar.gz");
});
