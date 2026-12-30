#!/usr/bin/env node
// Keeps unofficial builds away from the user's live data: a database is opened
// only through core/crates/data-guard, and every other place that names a lock
// file or a per-user data root is listed in live-data.allow.json, each one
// reviewed to go through that gate. `--print` prints the list the code has now.
import { readFile } from "node:fs/promises";
import { execFileSync } from "node:child_process";
import path from "node:path";
import process from "node:process";
import { fileURLToPath, pathToFileURL } from "node:url";

import { inlineTestRanges, maskRustTrivia, rustStringLiterals } from "./rust-source-scan.mjs";

const repoRoot = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const allowlistPath = path.join(repoRoot, "scripts", "live-data.allow.json");
const GATE = "core/crates/data-guard/";

// A raw open has no allowlist: it is wrong everywhere outside the gate.
const RAW_OPEN = /\bConnection::open(?:_with_flags)?\s*\(/g;
const CODE_PATTERNS = [
  ["lock file", /\b(?:ENGINE_LOCK_FILE_NAME|DESKTOP_LOCK_FILE_NAME|LOCK_FILE_NAME)\b/g],
  ["user data root", /\bdirs::(?:home|config|data|data_local)_dir\b|\bFOLDERID_\w*AppData\b/g],
];
const STRING_PATTERNS = [
  ["lock file", /(?:engine|mundus-server)\.lock\.json/],
  [
    "user data root",
    /^(?:APPDATA|LOCALAPPDATA|XDG_CONFIG_HOME|XDG_DATA_HOME)$|Application Support/,
  ],
];
const SCRIPT_PATTERNS = [
  ["lock file", /(?:engine|mundus-server)\.lock\.json|\bLOCK_FILE_NAME\b/g],
  [
    "user data root",
    /\b(?:APPDATA|LOCALAPPDATA|XDG_CONFIG_HOME|XDG_DATA_HOME)\b|Application Support/g,
  ],
];

const isTestFile = (file) =>
  /(?:^|\/)(?:tests?|test_support)(?:[._/]|$)|[._]tests?(?:\.|\/)/.test(file);

function count(totals, category, matches) {
  if (matches > 0) totals.set(category, (totals.get(category) ?? 0) + matches);
}

/** Findings of one file: `{ raw, totals }`, with test code left out. */
export function scanSource(file, source) {
  const totals = new Map();
  if (!file.endsWith(".rs")) {
    const code = source.replace(/^\s*(?:\/\/|\*|\/\*).*$/gm, "");
    for (const [category, pattern] of SCRIPT_PATTERNS) {
      count(totals, category, code.match(pattern)?.length ?? 0);
    }
    return { raw: 0, totals };
  }
  const masked = maskRustTrivia(source);
  // `#[cfg(test)] #[allow(..)] mod tests` is a test module too.
  const tests = inlineTestRanges(
    source,
    masked.replace(/#\s*\[\s*allow\s*\([^\]]*\)\s*\]/g, (attribute) =>
      " ".repeat(attribute.length),
    ),
  );
  const production = (index) => !tests.some((range) => index >= range.start && index < range.end);
  const found = (pattern) => [...masked.matchAll(pattern)].filter((m) => production(m.index));
  for (const [category, pattern] of CODE_PATTERNS) {
    count(totals, category, found(pattern).length);
  }
  for (const literal of rustStringLiterals(source)) {
    if (!production(literal.start)) continue;
    for (const [category, pattern] of STRING_PATTERNS) {
      count(totals, category, pattern.test(literal.content) ? 1 : 0);
    }
  }
  return { raw: found(RAW_OPEN).length, totals };
}

/** Problems of `files` (`[path, source]`) against the reviewed entries. */
export function problems(files, entries) {
  const messages = [];
  const current = [];
  for (const [file, source] of files) {
    if (file.startsWith(GATE) || isTestFile(file)) continue;
    const { raw, totals } = scanSource(file, source);
    if (raw > 0) {
      messages.push(`${file}: прямой Connection::open — откройте базу через data_guard::sqlite`);
    }
    for (const [category, matches] of totals)
      current.push({ path: file, category, count: matches });
  }
  const key = (entry) => `${entry.path}\0${entry.category}`;
  const allowed = new Map(entries.map((entry) => [key(entry), entry.count]));
  for (const entry of current) {
    const expected = allowed.get(key(entry)) ?? 0;
    allowed.delete(key(entry));
    if (expected !== entry.count) {
      messages.push(
        `${entry.path}: ${entry.category} — ${entry.count} мест, разрешено ${expected}. ` +
          "Проведите путь через data_guard (check/DataPath) и обновите scripts/live-data.allow.json",
      );
    }
  }
  for (const stale of allowed.keys()) {
    messages.push(`${stale.replace("\0", ": ")} — записи в коде больше нет, уберите её из списка`);
  }
  return { messages, current };
}

async function repositoryFiles() {
  const listed = execFileSync(
    "git",
    [
      "ls-files",
      "-z",
      "--cached",
      "--others",
      "--exclude-standard",
      "--",
      "core",
      "runtime",
      "manager/src",
      "connectors",
      "scripts",
    ],
    { cwd: repoRoot, encoding: "utf8", maxBuffer: 64 * 1024 * 1024 },
  );
  const sources = listed
    .split("\0")
    .filter((file) => /\.(?:rs|mjs)$/.test(file) && file !== "scripts/check-live-data.mjs");
  return Promise.all(
    sources.map(async (file) => [
      file,
      await readFile(path.join(repoRoot, file), "utf8").catch(() => ""),
    ]),
  );
}

if (import.meta.url === pathToFileURL(process.argv[1] ?? "").href) {
  const { entries } = JSON.parse(await readFile(allowlistPath, "utf8"));
  const { messages, current } = problems(await repositoryFiles(), entries);
  if (process.argv.includes("--print")) {
    console.log(JSON.stringify({ version: 1, entries: current }, null, 2));
  } else if (messages.length > 0) {
    console.error(messages.join("\n"));
    process.exitCode = 1;
  } else {
    console.log(`live-data: ${entries.length} проверенных мест, прямых открытий базы нет`);
  }
}
