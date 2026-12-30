import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";

import { verifyBuildInfo } from "./verify-build-info.mjs";

test("a binary of the wrong kind fails the check", () => {
  const read = (binary) => `mundus-build: ${binary}`;
  verifyBuildInfo("official", ["official"], read);
  assert.throws(() => verifyBuildInfo("official", ["official", "unofficial"], read), /unofficial/);
  assert.throws(() => verifyBuildInfo("unofficial", ["official"], read), /expected/);
  assert.throws(() => verifyBuildInfo("official", [], read), /no binaries/);
});

test("only the release build steps mark a build official, and they verify it", () => {
  const workflow = (name) =>
    readFileSync(new URL(`../../.github/workflows/${name}`, import.meta.url), "utf8");
  const release = workflow("nightly-release.yml");
  assert.equal(release.match(/MUNDUS_OFFICIAL_BUILD: "1"/g)?.length, 4);
  assert.equal(release.match(/verify-build-info\.mjs official/g)?.length, 4);
  assert.doesNotMatch(workflow("ci.yml"), /MUNDUS_OFFICIAL_BUILD/);
  assert.match(workflow("ci.yml"), /verify-build-info\.mjs unofficial/);
});
