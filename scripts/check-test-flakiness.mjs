#!/usr/bin/env node
// Keeps tests from growing new sources of randomness: waits on the clock, fixed
// or guessed ports, process-wide environment changes and the public relay
// network. Every existing place is listed in test-flakiness.allow.json with the
// reason it is there; a new one fails, and so does an entry that no longer
// matches, so the list only shrinks. `--print` lists what the code has now.
import { readFile } from "node:fs/promises";
import { execFileSync } from "node:child_process";
import path from "node:path";
import process from "node:process";
import { fileURLToPath, pathToFileURL } from "node:url";

import { inlineTestRanges, maskRustTrivia, rustStringLiterals } from "./rust-source-scan.mjs";

const repoRoot = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const allowlistPath = path.join(repoRoot, "scripts", "test-flakiness.allow.json");

export const HINTS = {
  sleep: "дождитесь события; если нужен ход времени — tokio::time::pause/advance",
  clock: "проверяйте порядок событий или счётчик, а не длительность",
  "fixed port": "слушайте 127.0.0.1:0 и читайте выданный порт",
  "guessed port": "порт займут до вас: отдайте серверу 0 и спросите его адрес",
  "environment": "передайте значение параметром: окружение общее для всех тестов процесса",
  "public relay": "в тестах только RelayMode::Disabled",
};

const RUST_PATTERNS = [
  ["sleep", /\bsleep(?:_until)?\s*\(/g],
  ["clock", /\bInstant::now\b|\.elapsed\(\)/g],
  ["guessed port", /\b(?:pick|free|unused)_port\s*\(/g],
  ["environment", /\benv::(?:set_var|remove_var)\b/g],
  ["public relay", /\bRelayMode::(?:Default|Staging)\b|\brelay_mode:\s*None\b/g],
];
const SCRIPT_PATTERNS = [
  ["sleep", /\bsetTimeout\s*\(|\bsleep\s*\(|\bdelay\s*\(/g],
  ["clock", /\bperformance\.now\s*\(|\bDate\.now\s*\(\)\s*[-<>]/g],
  ["environment", /\bprocess\.env(?:\.\w+|\[[^\]\n]+\])\s*=(?!=)|\bdelete\s+process\.env\b/g],
];
// The limit handed to a component's own shutdown measures nothing and asserts
// nothing about time.
const SHUTDOWN_LIMIT = /\bshutdown\w*\s*\(\s*(?:(?:std|tokio)::time::)?Instant::now\b/g;
const FIXED_PORT = /(?:127\.0\.0\.1|0\.0\.0\.0|localhost|\[::1?\]):[1-9]\d*/;

const isTestPath = (file) =>
  /(?:^|\/)(?:tests?|test_support)(?:[._/]|$)|[._]tests?(?:\.|\/)/.test(file);

const lineOf = (source, index) => source.slice(0, index).split("\n").length;

/** `{ category, line }` for every finding in the test code of one file. */
export function scanSource(file, source, wholeFile = isTestPath(file)) {
  const findings = [];
  const add = (category, index) => findings.push({ category, line: lineOf(source, index) });
  if (!file.endsWith(".rs")) {
    if (!wholeFile) return findings;
    const code = source.replace(/^\s*(?:\/\/|\*|\/\*).*$/gm, (line) => " ".repeat(line.length));
    for (const [category, pattern] of SCRIPT_PATTERNS)
      for (const match of code.matchAll(pattern)) add(category, match.index);
    for (const match of code.matchAll(new RegExp(FIXED_PORT, "g"))) add("fixed port", match.index);
    return findings;
  }
  const masked = maskRustTrivia(source);
  const ranges = wholeFile ? null : inlineTestRanges(source, masked);
  const inTest = (index) =>
    wholeFile || ranges.some((range) => index >= range.start && index < range.end);
  const limits = new Set(
    [...masked.matchAll(SHUTDOWN_LIMIT)].map((m) => m.index + m[0].indexOf("Instant")),
  );
  for (const [category, pattern] of RUST_PATTERNS)
    for (const match of masked.matchAll(pattern))
      if (inTest(match.index) && !limits.has(match.index)) add(category, match.index);
  for (const literal of rustStringLiterals(source))
    if (inTest(literal.start) && FIXED_PORT.test(literal.content)) add("fixed port", literal.start);
  return findings;
}

const MODULE =
  /((?:#\s*\[[^\]]*\]\s*)*)\b(?:pub(?:\([^)]*\))?\s+)?mod\s+(\w+)\s*;/g;

/** Files compiled only for tests: test paths and every module they declare. */
export function testFiles(sources) {
  const found = new Set([...sources.keys()].filter(isTestPath));
  const queue = [...sources.keys()].filter((file) => file.endsWith(".rs"));
  while (queue.length) {
    const file = queue.pop();
    for (const match of sources.get(file).matchAll(MODULE)) {
      const [, attributes, name] = match;
      if (!found.has(file) && !/cfg\s*\(\s*test\s*\)/.test(attributes)) continue;
      const directory = path.posix.dirname(file);
      const stem = path.posix.basename(file, ".rs");
      const nested = ["mod", "lib", "main"].includes(stem) ? directory : `${directory}/${stem}`;
      const declared = attributes.match(/path\s*=\s*"([^"]+)"/)?.[1];
      // A `#[path]` is relative to the declaring file's directory.
      const candidates = declared
        ? [`${directory}/${declared}`, `${nested}/${declared}`]
        : [`${nested}/${name}.rs`, `${nested}/${name}/mod.rs`, `${directory}/${name}.rs`];
      const child = candidates.map((c) => path.posix.normalize(c)).find((c) => sources.has(c));
      if (child && !found.has(child)) {
        found.add(child);
        queue.push(child);
      }
    }
  }
  return found;
}

/** Problems of `sources` (`path → text`) against the reviewed entries. */
export function problems(sources, entries) {
  const key = (file, category) => `${file}\0${category}`;
  const allowed = new Map(entries.map((entry) => [key(entry.path, entry.category), entry]));
  const whole = testFiles(sources);
  const messages = [];
  const current = [];
  for (const [file, source] of sources) {
    const findings = scanSource(file, source, whole.has(file));
    for (const category of new Set(findings.map((finding) => finding.category))) {
      const lines = findings.filter((f) => f.category === category).map((f) => f.line);
      const entry = allowed.get(key(file, category));
      allowed.delete(key(file, category));
      current.push({ path: file, category, count: lines.length, lines });
      if (lines.length > (entry?.count ?? 0))
        messages.push(
          `${file}:${lines.join(",")}: ${category} — ${lines.length}, разрешено ${entry?.count ?? 0}: ${HINTS[category]}`,
        );
      else if (lines.length < entry.count)
        messages.push(`${file}: ${category} — стало ${lines.length}, уменьшите count в списке`);
      else if (!entry.reason?.trim()) messages.push(`${file}: ${category} — исключение без причины`);
    }
  }
  for (const entry of allowed.values())
    messages.push(`${entry.path}: ${entry.category} — в коде больше нет, уберите запись из списка`);
  return { messages, current };
}

async function repositorySources() {
  const listed = execFileSync(
    "git",
    ["ls-files", "-z", "--cached", "--others", "--exclude-standard"],
    { cwd: repoRoot, encoding: "utf8", maxBuffer: 64 * 1024 * 1024 },
  );
  // The check's own test spells out every pattern it looks for.
  const files = listed
    .split("\0")
    .filter((file) => /\.(?:rs|mjs)$/.test(file) && !file.includes("check-test-flakiness"))
    // Third-party code carried as is; its tests are not ours to rewrite.
    .filter((file) => !file.startsWith("vendor/"));
  const read = async (file) => [
    file,
    await readFile(path.join(repoRoot, file), "utf8").catch(() => ""),
  ];
  return new Map(await Promise.all(files.map(read)));
}

if (import.meta.url === pathToFileURL(process.argv[1] ?? "").href) {
  const { entries } = JSON.parse(await readFile(allowlistPath, "utf8"));
  const { messages, current } = problems(await repositorySources(), entries);
  if (process.argv.includes("--print")) {
    console.log(JSON.stringify(current, null, 1));
  } else if (messages.length > 0) {
    console.error(messages.join("\n"));
    process.exitCode = 1;
  } else {
    console.log(`test-flakiness: новых источников нет, разобранных исключений — ${entries.length}`);
  }
}
