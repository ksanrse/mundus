#!/usr/bin/env node
import { pathToFileURL } from "node:url";
import { conventionalTitleError } from "../desktop/scripts/release-notes.mjs";

const isMain = process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href;
if (isMain) {
  const title = process.argv[2] ?? "";
  const error = conventionalTitleError(title);
  if (error) {
    console.error(`Invalid PR title: ${error}`);
    console.error('Expected: `type(scope): description`, for example `fix(engine): restart stalled supervisor`.');
    console.error("Rules: https://github.com/makekosmos/cortex/blob/main/docs/conventional-commits.md");
    process.exitCode = 1;
  } else {
    console.log("PR title follows the Mundus Conventional Commits convention.");
  }
}
