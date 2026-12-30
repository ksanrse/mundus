import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import test from "node:test";
import { greenBase } from "./check-plan-base.mjs";
import { checkEnv } from "./check-plan-commands.mjs";

// A real history with a faked run list: `gh` answers with the green shas,
// newest first, and git runs in the scratch repository.
function history(t) {
  const root = mkdtempSync(join(tmpdir(), "plan-base-"));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  const git = (...args) =>
    execFileSync("git", ["-c", "core.hooksPath=/dev/null", ...args], {
      cwd: root,
      env: checkEnv(),
      encoding: "utf8",
      stdio: ["ignore", "pipe", "ignore"],
    }).trim();
  git("init", "-q");
  const commit = (path) => {
    mkdirSync(dirname(join(root, path)), { recursive: true });
    writeFileSync(join(root, path), `${path}\n`);
    git("add", ".");
    git("-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", path);
    return git("rev-parse", "HEAD");
  };
  const base = (head, green) =>
    greenBase({
      repo: "o/r",
      head,
      exec: (command, args) => (command === "gh" ? `${green.join("\n")}\n` : git(...args)),
    });
  const changed = (from, to) => git("diff", "--name-only", from, to).split("\n").sort();
  return { git, commit, base, changed };
}

// A red run and a cancelled run look the same here: their commit is not in the
// green list, so the commit stays in the next diff.
test("a red or cancelled commit stays in the diff of a later docs push", (t) => {
  const { commit, base, changed } = history(t);
  const green = commit("a.rs");
  commit("broken.rs");
  const docs = commit("docs/note.md");
  assert.equal(base(docs, [green]), green);
  assert.deepEqual(changed(green, docs), ["broken.rs", "docs/note.md"]);
});

test("every commit of one push is in the diff", (t) => {
  const { commit, base, changed } = history(t);
  const older = commit("a.rs");
  const green = commit("b.rs");
  commit("c.rs");
  const head = commit("docs/note.md");
  assert.equal(base(head, [green, older]), green);
  assert.deepEqual(changed(green, head), ["c.rs", "docs/note.md"]);
});

test("runs of the head itself, of other history and of unknown shas are skipped", (t) => {
  const { git, commit, base } = history(t);
  const green = commit("a.rs");
  const side = commit("side.rs");
  git("checkout", "-q", green);
  const head = commit("b.rs");
  assert.equal(base(head, [head, "f".repeat(40), side, green]), green);
});

test("no green run or a failed listing gives no base", (t) => {
  const { commit, base } = history(t);
  commit("a.rs");
  const head = commit("docs/note.md");
  assert.equal(base(head, []), "");
  const failing = () => {
    throw new Error("HTTP 502");
  };
  assert.equal(greenBase({ repo: "o/r", head, exec: failing }), "");
});
