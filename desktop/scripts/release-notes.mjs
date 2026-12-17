import { spawnSync } from "node:child_process";
import path from "node:path";

const ROOT = path.resolve(import.meta.dirname, "..");

// The DMG is not notarized (KOS-349): a browser download is quarantined and
// Gatekeeper blocks it, so the notes lead with the quarantine-free install.
export const MACOS_INSTALL_NOTE =
  "macOS: `curl -fsSL https://raw.githubusercontent.com/makekosmos/cortex/main/desktop/install-macos.sh | bash`";

const LOGIN_RE = /^[A-Za-z0-9-]+(?:\[bot\])?$/;
const TITLE_RE =
  /^(feat|fix|perf|refactor|docs|test|build|ci|chore|revert|style)(?:\(([^)]+)\))?(!)?: (.+)$/;
const PR_SUFFIX_RE = / \(#(\d+)\)$/;
const SCOPE_RE = /^[a-z0-9][a-z0-9._\/-]*(?:, [a-z0-9][a-z0-9._\/-]*)*$/;

const GROUP_ORDER = [
  "Breaking Changes",
  "Features",
  "Bug Fixes",
  "Performance",
  "Refactoring",
  "Documentation",
  "Tests",
  "Other Changes",
];

const TYPE_GROUPS = {
  feat: "Features",
  fix: "Bug Fixes",
  perf: "Performance",
  refactor: "Refactoring",
  docs: "Documentation",
  test: "Tests",
};

export function parseConventionalTitle(title) {
  if (typeof title !== "string") return null;
  const match = TITLE_RE.exec(title);
  if (!match) return null;
  const [, type, scope = "", breaking, rawDescription] = match;
  const pr = PR_SUFFIX_RE.exec(rawDescription);
  return {
    type,
    scope,
    breaking: breaking === "!",
    description: pr ? rawDescription.slice(0, pr.index) : rawDescription,
    prNumber: pr?.[1] ?? null,
  };
}

export function conventionalTitleError(title) {
  if (typeof title !== "string" || title.length === 0) return "title is empty";
  if (title !== title.trim()) return "remove leading or trailing whitespace";
  if (!/^[\x20-\x7E]+$/.test(title)) return "use English ASCII text only";
  const parsed = parseConventionalTitle(title);
  if (!parsed)
    return "expected `type(scope): description` with type feat, fix, perf, refactor, docs, test, build, ci, chore, revert, or style";
  if (parsed.scope && !SCOPE_RE.test(parsed.scope))
    return "scope must be lowercase English words separated by commas, dots, slashes, or hyphens";
  if (!/^[A-Za-z0-9]/.test(parsed.description))
    return "description must start with an English letter or number";
  return null;
}

function gitRun(cmd, args) {
  const result = spawnSync(cmd, args, {
    cwd: ROOT,
    encoding: "utf8",
    windowsHide: true,
  });
  if (result.error) throw result.error;
  return { status: result.status ?? 1, stdout: result.stdout ?? "", stderr: result.stderr ?? "" };
}

function defaultGetJson(apiPath) {
  const result = spawnSync("gh", ["api", apiPath], { encoding: "utf8", env: process.env });
  if (result.status !== 0) return null;
  try {
    return JSON.parse(result.stdout);
  } catch {
    return null;
  }
}

/** Map full SHA → GitHub login (or null) by paging the commits API from `head`. */
export function lookupCommitLogins({ repository, shas, head, getJson }) {
  const wanted = new Set(shas);
  const found = {};
  if (!repository || wanted.size === 0) return found;
  const fetchJson = getJson ?? defaultGetJson;
  if (!getJson && !process.env.GH_TOKEN && !process.env.GITHUB_TOKEN) return found;
  for (let page = 1; page <= 20 && Object.keys(found).length < wanted.size; page += 1) {
    const data = fetchJson(`repos/${repository}/commits?sha=${head}&per_page=100&page=${page}`);
    if (!Array.isArray(data) || data.length === 0) break;
    for (const item of data) {
      if (wanted.has(item.sha)) found[item.sha] = item.author?.login ?? null;
    }
    if (data.length < 100) break;
  }
  return found;
}

function formatCommitLine(commit, repository, login) {
  const short = commit.sha.slice(0, 7);
  const shaText = repository
    ? `[${short}](https://github.com/${repository}/commit/${commit.sha})`
    : short;
  const who = login && LOGIN_RE.test(login) ? `@${login}` : commit.author;
  const parsed = parseConventionalTitle(commit.title);
  const scope = parsed?.scope ? `${parsed.scope}: ` : "";
  const title = parsed?.description ? `${scope}${parsed.description}` : commit.title;
  const pr = parsed?.prNumber
    ? repository
      ? ` ([#${parsed.prNumber}](https://github.com/${repository}/pull/${parsed.prNumber}))`
      : ` (#${parsed.prNumber})`
    : "";
  return `- ${shaText} — ${title}${pr} — ${who}`;
}

function groupFor(commit) {
  const parsed = parseConventionalTitle(commit.title);
  if (parsed?.breaking) return "Breaking Changes";
  return TYPE_GROUPS[parsed?.type] ?? "Other Changes";
}

/**
 * Build notes from every non-merge commit in `fromCommit..toCommit`.
 * Conventional titles are grouped by type; legacy titles stay in Other Changes.
 */
export function buildReleaseNotes({
  version,
  fromCommit,
  toCommit,
  run = gitRun,
  repository,
  getJson,
} = {}) {
  const header = `Mundus ${version} installers + manifest.\n\n${MACOS_INSTALL_NOTE}`;
  const result = run("git", [
    "log",
    "--no-merges",
    "--format=%H%x1f%s%x1f%an",
    `${fromCommit}..${toCommit}`,
  ]);
  if (result.status !== 0)
    throw new Error(
      `git log ${fromCommit}..${toCommit} failed (${result.status}): ${result.stderr?.trim() || "unknown git error"}`,
    );
  const commits = result.stdout
    .split("\n")
    .map((line) => line.trim())
    .filter(Boolean)
    .map((line) => {
      const [sha = "", title = "", author = ""] = line.split("\x1f");
      return { sha, title, author: author.trim() };
    });
  const repo = repository || process.env.GITHUB_REPOSITORY;
  const logins = lookupCommitLogins({
    repository: repo,
    shas: commits.map((commit) => commit.sha),
    head: toCommit,
    getJson,
  });
  const groups = new Map();
  for (const commit of commits) {
    const group = groupFor(commit);
    if (!groups.has(group)) groups.set(group, []);
    groups.get(group).push(formatCommitLine(commit, repo, logins[commit.sha]));
  }
  const body = commits.length
    ? GROUP_ORDER.filter((group) => groups.has(group))
        .map((group) => `## ${group}\n\n${groups.get(group).join("\n")}`)
        .join("\n\n")
    : "No non-merge commits.";
  return `${header}\n\n${body}`;
}
