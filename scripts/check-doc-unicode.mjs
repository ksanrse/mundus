#!/usr/bin/env node
// Fail when maintained markdown contains characters outside the scripts this
// repository writes in (Latin, Cyrillic, common punctuation, arrows, math).
// A stray character from an unrelated script (the Devanagari glitch that once
// landed in a SKILL.md) is invisible in review and confuses readers and
// tooling, so it is a gate failure rather than a style note.
//
// Scans the same maintained-docs set as check-doc-paths.mjs, plus .agents/.

import { existsSync } from "node:fs";
import { readdir, readFile } from "node:fs/promises";
import path from "node:path";
import process from "node:process";
import { fileURLToPath } from "node:url";

const rootIndex = process.argv.indexOf("--root");
const ROOT =
  rootIndex === -1
    ? path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..")
    : path.resolve(process.argv[rootIndex + 1]);

// Allowed Unicode ranges: ASCII, Latin supplements, Cyrillic, general
// punctuation (dashes, quotes, ellipsis), arrows, math operators, box drawing,
// and the replacement char. Everything else (other scripts, emoji, CJK) fails.
const ALLOWED = [
  [0x00, 0x7f],
  [0xa0, 0x24f],
  [0x370, 0x3ff], // Greek: math and science docs use it
  [0x400, 0x52f], // Cyrillic + supplement
  [0x2000, 0x206f], // general punctuation
  [0x2190, 0x21ff], // arrows
  [0x2200, 0x22ff], // mathematical operators
  [0x2500, 0x257f], // box drawing
  [0x25a0, 0x25ff], // geometric shapes (bullets in docs)
  [0xfffd, 0xfffd],
];

function isAllowed(code) {
  return ALLOWED.some(([lo, hi]) => code >= lo && code <= hi);
}

async function collectMarkdown(dir, out) {
  if (!existsSync(dir)) return;
  for (const entry of await readdir(dir, { withFileTypes: true })) {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) {
      if (entry.name === "node_modules" || entry.name.startsWith(".")) continue;
      await collectMarkdown(full, out);
    } else if (entry.name.endsWith(".md")) {
      out.push(full);
    }
  }
}

async function main() {
  // Explicit, reviewable exceptions per file, same pattern as the brand
  // allowlist. Anything not listed here fails the gate.
  let allowlist = {};
  const allowlistPath = path.join(ROOT, "scripts", "doc-unicode-allowlist.json");
  if (existsSync(allowlistPath)) {
    allowlist = JSON.parse(await readFile(allowlistPath, "utf8"));
  }

  const files = [];
  for (const name of ["README.md", "AGENTS.md"]) {
    const full = path.join(ROOT, name);
    if (existsSync(full)) files.push(full);
  }
  // Nested AGENTS.md files, same set check-doc-paths.mjs maintains.
  for (const dir of ["core", "runtime", "desktop", "manager", "scripts"]) {
    const full = path.join(ROOT, dir, "AGENTS.md");
    if (existsSync(full)) files.push(full);
  }
  await collectMarkdown(path.join(ROOT, "docs"), files);
  await collectMarkdown(path.join(ROOT, ".agents"), files);

  const failures = [];
  for (const file of files) {
    const rel = path.relative(ROOT, file).replace(/\\/g, "/");
    const allowed = new Set(allowlist[rel] ?? []);
    const text = await readFile(file, "utf8");
    const lines = text.split(/\r?\n/);
    for (let i = 0; i < lines.length; i++) {
      let col = 0;
      for (const ch of lines[i]) {
        col += ch.length;
        const code = ch.codePointAt(0);
        if (!isAllowed(code) && !allowed.has(code)) {
          failures.push(
            `${path.relative(ROOT, file)}:${i + 1}:${col} U+${code.toString(16).toUpperCase().padStart(4, "0")} ${JSON.stringify(ch)}`,
          );
        }
      }
    }
  }
  if (failures.length > 0) {
    for (const f of failures.slice(0, 50)) console.error(`check-doc-unicode: ${f}`);
    if (failures.length > 50)
      console.error(`check-doc-unicode: ... and ${failures.length - 50} more`);
    process.exit(1);
  }
  console.log(`check-doc-unicode: ${files.length} files OK`);
}

main().catch((err) => {
  console.error(`check-doc-unicode: ${err.message}`);
  process.exit(1);
});
