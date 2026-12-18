#!/usr/bin/env node
// Validate project-local agent skills under .agents/skills/.
// A skill that rots silently (broken frontmatter, dead support-file links,
// duplicate names) misleads every agent that loads it, so these are gate
// failures, not warnings.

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
const SKILLS_DIR = path.join(ROOT, ".agents", "skills");
const FAIL_LIMIT = 500;

const failures = [];
const fail = (file, message) => failures.push(`${path.relative(ROOT, file)}: ${message}`);

function parseFrontmatter(text, file) {
  const match = text.match(/^---\r?\n([\s\S]*?)\r?\n---\r?\n/);
  if (!match) {
    fail(file, "missing YAML frontmatter block (--- ... ---) at the top");
    return null;
  }
  const fields = {};
  for (const line of match[1].split(/\r?\n/)) {
    const kv = line.match(/^([A-Za-z_-]+):\s*(.*)$/);
    if (kv) fields[kv[1]] = kv[2].trim();
  }
  return fields;
}

async function main() {
  if (!existsSync(SKILLS_DIR)) {
    console.log("check-skills: no .agents/skills directory, nothing to check");
    return;
  }
  const entries = await readdir(SKILLS_DIR, { withFileTypes: true });
  const seen = new Map();
  let checked = 0;
  for (const entry of entries) {
    if (!entry.isDirectory()) continue;
    const dir = path.join(SKILLS_DIR, entry.name);
    const skillFile = path.join(dir, "SKILL.md");
    if (!existsSync(skillFile)) {
      fail(dir, "skill directory without SKILL.md");
      continue;
    }
    checked++;
    const text = await readFile(skillFile, "utf8");
    const lines = text.split(/\r?\n/).length;
    if (lines > FAIL_LIMIT) fail(skillFile, `SKILL.md is ${lines} lines (limit ${FAIL_LIMIT})`);

    const fields = parseFrontmatter(text, skillFile);
    if (fields) {
      if (!fields.name) fail(skillFile, "frontmatter missing required field: name");
      else if (fields.name !== entry.name)
        fail(
          skillFile,
          `frontmatter name "${fields.name}" does not match directory "${entry.name}"`,
        );
      if (!fields.description) fail(skillFile, "frontmatter missing required field: description");
      if (fields.name) {
        if (seen.has(fields.name))
          fail(
            skillFile,
            `duplicate skill name "${fields.name}" (also in ${seen.get(fields.name)})`,
          );
        else seen.set(fields.name, entry.name);
      }
    }

    // Relative markdown links must resolve inside the skill directory.
    const body = text.replace(/^---[\s\S]*?---\r?\n/, "");
    for (const link of body.matchAll(/\[[^\]]*\]\(([^)#\s]+)(#[^)]*)?\)/g)) {
      const target = link[1];
      if (/^[a-z]+:\/\//i.test(target) || target.startsWith("mailto:")) continue;
      const resolved = path.resolve(dir, target);
      if (!resolved.startsWith(dir + path.sep) && resolved !== dir) {
        fail(skillFile, `link "${target}" escapes the skill directory`);
      } else if (!existsSync(resolved)) {
        fail(skillFile, `link "${target}" points to a missing file`);
      }
    }
  }
  if (failures.length > 0) {
    for (const f of failures) console.error(`check-skills: ${f}`);
    process.exit(1);
  }
  console.log(`check-skills: ${checked} skills OK`);
}

main().catch((err) => {
  console.error(`check-skills: ${err.message}`);
  process.exit(1);
});
