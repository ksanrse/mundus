import assert from "node:assert/strict";
import { test } from "node:test";
import { conventionalTitleError } from "../desktop/scripts/release-notes.mjs";

test("accepts English Conventional Commit titles", () => {
  const titles = [
    "feat: add tray menu",
    "fix(engine): restart stalled supervisor",
    "perf(usage): batch writes and range reads (#329)",
    "feat!: remove the old API",
    "feat(pill, manager): add a global hotkey",
    "docs: explain the release channels",
  ];
  for (const title of titles) assert.equal(conventionalTitleError(title), null, title);
});

test("rejects non-English, malformed, and incorrectly scoped titles", () => {
  const titles = [
    "fix(engine): чужое определение не мешает старту",
    "Fix: add tray menu",
    "feat add tray menu",
    "feat(Engine): add tray menu",
    "feat: ",
    "random title",
    "",
  ];
  for (const title of titles) assert.notEqual(conventionalTitleError(title), null, title);
});
