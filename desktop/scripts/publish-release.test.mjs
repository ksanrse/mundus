import assert from "node:assert/strict";
import { test } from "node:test";
import { buildReleaseNotes, lookupCommitLogins, MACOS_INSTALL_NOTE } from "./release-notes.mjs";
import { previousReleaseBaseline, RELEASE_REPO } from "./release-plan.mjs";
import { RELEASE_MANIFEST_FILE } from "./release-manifest.mjs";

const FROM = "b".repeat(40);
const TO = "a".repeat(40);
const REPO = "makekosmos/cortex";
const SHA1 = "abc1234" + "a".repeat(33);
const SHA2 = "def5678" + "b".repeat(33);
const SHA3 = "cba9012" + "c".repeat(33);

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

const gitLogPrefix = `git log --no-merges --format=%H%x1f%s%x1f%an ${FROM}..${TO}`;

test("release notes group conventional commits and link their PRs", () => {
  const { run, calls } = fakeRun([
    [
      `git log --no-merges`,
      {
        stdout: `${SHA1}\x1ffix(engine): restart stalled supervisor (#101)\x1fJane Doe\n${SHA2}\x1ffeat(manager): add tray menu (#102)\x1fJack\n`,
      },
    ],
  ]);
  const notes = buildReleaseNotes({
    version: "0.10.7",
    fromCommit: FROM,
    toCommit: TO,
    run,
    repository: REPO,
    getJson: () => [
      { sha: SHA1, author: { login: "jane" } },
      { sha: SHA2, author: { login: "ksanrse" } },
    ],
  });
  assert.deepEqual(calls, [gitLogPrefix]);
  assert.equal(
    notes,
    "Mundus 0.10.7 installers + manifest.\n\n" +
      `${MACOS_INSTALL_NOTE}\n\n` +
      `## Features\n\n` +
      `- [def5678](https://github.com/${REPO}/commit/${SHA2}) — manager: add tray menu ([#102](https://github.com/${REPO}/pull/102)) — @ksanrse\n\n` +
      `## Bug Fixes\n\n` +
      `- [abc1234](https://github.com/${REPO}/commit/${SHA1}) — engine: restart stalled supervisor ([#101](https://github.com/${REPO}/pull/101)) — @jane`,
  );
});

test("release notes fall back to the git name when GitHub has no login", () => {
  const { run } = fakeRun([
    [
      `git log --no-merges`,
      { stdout: `${SHA1}\x1ffix(engine): restart stalled supervisor\x1fJane Doe\n` },
    ],
  ]);
  const notes = buildReleaseNotes({
    version: "0.10.7",
    fromCommit: FROM,
    toCommit: TO,
    run,
    repository: REPO,
    getJson: () => [{ sha: SHA1, author: null }],
  });
  assert.match(notes, /— engine: restart stalled supervisor — Jane Doe/);
  assert.equal(notes.includes("@Jane"), false);
});

test("breaking and legacy titles stay visible in their own groups", () => {
  const { run } = fakeRun([
    [
      `git log --no-merges`,
      {
        stdout: `${SHA1}\x1ffeat!: remove the old API (#7)\x1fJane Doe\n${SHA2}\x1fchore: update dependencies\x1fJack\n${SHA3}\x1flegacy title\x1fLegacy Author\n`,
      },
    ],
  ]);
  const notes = buildReleaseNotes({
    version: "0.10.7",
    fromCommit: FROM,
    toCommit: TO,
    run,
    repository: REPO,
    getJson: () => [],
  });
  assert.match(
    notes,
    /## Breaking Changes\n\n- .*— remove the old API \(\[#7\]\(.*\/pull\/7\)\) — Jane Doe/,
  );
  assert.match(notes, /## Other Changes/);
  assert.match(notes, /— update dependencies — Jack/);
  assert.match(notes, /— legacy title — Legacy Author/);
  assert.equal(notes.includes("## Features"), false);
  assert.ok(notes.indexOf("## Breaking Changes") < notes.indexOf("## Other Changes"));
});

test("lookupCommitLogins pages the API and skips authors without a login", () => {
  const calls = [];
  const logins = lookupCommitLogins({
    repository: REPO,
    shas: [SHA1, SHA2],
    head: TO,
    getJson: (path) => {
      calls.push(path);
      return [
        { sha: SHA1, author: { login: "jane" } },
        { sha: SHA2, author: null },
      ];
    },
  });
  assert.deepEqual(calls, [`repos/${REPO}/commits?sha=${TO}&per_page=100&page=1`]);
  assert.deepEqual(logins, { [SHA1]: "jane", [SHA2]: null });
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
  assert.match(notes, /No non-merge commits\./);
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
