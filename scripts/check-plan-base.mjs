// The base of a push to main in CI: the newest commit whose push run of this
// workflow passed and that HEAD descends from. Prints nothing when there is
// none or the runs cannot be listed, and the caller then runs the full gate.

import { execFileSync } from "node:child_process";
import { fileURLToPath } from "node:url";

const run = (command, args) =>
  execFileSync(command, args, { encoding: "utf8", stdio: ["ignore", "pipe", "inherit"] });

export function greenBase({ repo, head, exec = run }) {
  try {
    const query = "branch=main&event=push&status=success&per_page=100";
    const listed = exec("gh", [
      "api",
      `repos/${repo}/actions/workflows/ci.yml/runs?${query}`,
      "--jq",
      ".workflow_runs[].head_sha",
    ]);
    for (const sha of listed.split("\n")) {
      if (!sha || sha === head) continue;
      try {
        exec("git", ["merge-base", "--is-ancestor", sha, head]);
        return sha;
      } catch {
        // Not an ancestor of HEAD, or not in this clone: try an older run.
      }
    }
  } catch (error) {
    process.stderr.write(`cannot list earlier CI runs: ${error.message}\n`);
  }
  return "";
}

if (process.argv[1] && fileURLToPath(import.meta.url) === process.argv[1])
  process.stdout.write(
    greenBase({ repo: process.env.GITHUB_REPOSITORY, head: process.env.GITHUB_SHA }),
  );
