import assert from "node:assert/strict";
import { test } from "node:test";
import { buildReleaseNotes, MACOS_INSTALL_NOTE } from "./publish-release.mjs";
import { previousReleaseBaseline, RELEASE_REPO } from "./release-plan.mjs";
import { RELEASE_MANIFEST_FILE } from "./release-manifest.mjs";

const FROM = "b".repeat(40);
const TO = "a".repeat(40);

// Same fake-run shape as release-plan.test.mjs: match the joined command
// line by prefix, unmatched commands fail loudly.
function fakeRun(handlers) {
  const calls = [];
  const run = (cmd, args) => {
    const line = [cmd, ...args].join(" ");
    calls.push(line);
    for (const [prefix, result] of handlers) {
      if (line.startsWith(prefix)) return { status: 0, stdout: "", stderr: "", ...result };
    }
    return { status: 127, stdout: "", stderr: `unexpected command: ${line}` };
  };
  return { run, calls };
}

const gitLogPrefix = `git log --no-merges --format=%h %s (%an) ${FROM}..${TO}`;

test("release notes list every commit with short hash, subject and author", () => {
  const { run, calls } = fakeRun([
    [
      `git log --no-merges`,
      {
        stdout:
          "abc1234 fix(engine): restart stalled supervisor (Jane Doe)\n" +
          "def5678 feat(manager): add tray menu (Jack)\n",
      },
    ],
  ]);
  const notes = buildReleaseNotes({ version: "0.10.7", fromCommit: FROM, toCommit: TO, run });
  assert.deepEqual(calls, [gitLogPrefix]);
  assert.equal(
    notes,
    "Mundus 0.10.7 installers + manifest.\n\n" +
      `${MACOS_INSTALL_NOTE}\n\n` +
      "- abc1234 fix(engine): restart stalled supervisor (Jane Doe)\n" +
      "- def5678 feat(manager): add tray menu (Jack)",
  );
});

test("release notes fail closed when git log fails", () => {
  const { run } = fakeRun([
    ["git log --no-merges", { status: 128, stderr: "fatal: bad revision" }],
  ]);
  assert.throws(
    () => buildReleaseNotes({ version: "0.10.7", fromCommit: FROM, toCommit: TO, run }),
    /git log .* failed \(128\): fatal: bad revision/,
  );
});

test("an empty commit range still produces the header", () => {
  const { run } = fakeRun([["git log --no-merges", { stdout: "" }]]);
  const notes = buildReleaseNotes({ version: "0.10.7", fromCommit: FROM, toCommit: TO, run });
  assert.match(notes, /^Mundus 0\.10\.7 installers \+ manifest\./);
});

test("previousReleaseBaseline resolves the published release source commit", () => {
  const manifest = JSON.stringify({
    schema: "mundus-release-manifest",
    schema_version: 1,
    product: "mundus",
    version: "0.10.6",
    channel: "production",
    source: {
      repository: "makekosmos/cortex",
      commit: FROM,
      toolchain: { node: "24.15.0", rust: "1.95.0" },
    },
    compatibility: { engine_api: "1.0.0" },
    platforms: {
      win: {
        file: "Mundus-Setup-0.10.6.exe",
        url: "https://github.com/makekosmos/cortex/releases/download/v0.10.6/Mundus-Setup-0.10.6.exe",
        size: 10,
        sha512: `${"A".repeat(86)}==`,
        target: "x86_64-pc-windows-msvc",
        commit: FROM,
        released_at: "2026-10-05T10:00:00.000Z",
      },
    },
  });
  const { run } = fakeRun([
    [
      `gh api --paginate --slurp repos/${RELEASE_REPO}/releases`,
      {
        stdout: JSON.stringify([
          [{ tag_name: "v0.10.6", assets: [{ name: RELEASE_MANIFEST_FILE, id: 42 }] }],
        ]),
      },
    ],
    ["gh api -H Accept: application/octet-stream", { stdout: manifest }],
  ]);
  assert.deepEqual(previousReleaseBaseline({ run }), { tag: "v0.10.6", commit: FROM });
});
