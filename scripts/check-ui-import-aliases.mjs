#!/usr/bin/env node
// Enforces path aliases (`@/*`, `@connectors/*`) across manager/ui TypeScript
// sources so relative `./` and `../` imports never creep back in. Vendored
// `manager/ui/nsh-ui/` and generated `.nsh/` / `bundle.js` are excluded.

import { readdirSync, readFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const REPO_ROOT = fileURLToPath(new URL("../", import.meta.url));
export const DEFAULT_UI_ROOT = path.join(REPO_ROOT, "manager", "ui");
export const DEFAULT_CONNECTORS_ROOT = path.join(REPO_ROOT, "connectors");

const SKIP_ENTRIES = new Set([".nsh", "nsh-ui", "bundle.js"]);

// Matches static `import/export ... from "..."`, side-effect `import "..."`,
// and dynamic `import("...")` whose specifier starts with `./` or `../`.
const RELATIVE_IMPORT_RE = /(?:\bfrom\s+|^\s*import\s+|\bimport\s*\(\s*)(["'])(\.\.?\/[^"']+)\1/gm;

// Replace comment text with spaces while preserving newlines so line numbers
// stay exact and comments mentioning `from "./foo"` do not false-positive.
function stripComments(source) {
  return source
    .replace(/\/\*[\s\S]*?\*\//g, (block) => block.replace(/[^\n]/g, " "))
    .replace(/(^|[^:])\/\/[^\n]*/g, (line, lead) => lead + " ".repeat(line.length - lead.length));
}

function lineNumberAt(text, index) {
  let line = 1;
  for (let i = 0; i < index; i++) {
    if (text.charCodeAt(i) === 10) line++;
  }
  return line;
}

export function suggestAlias(filePath, specifier, roots = {}) {
  const uiRoot = roots.uiRoot ?? DEFAULT_UI_ROOT;
  const connectorsRoot = roots.connectorsRoot ?? DEFAULT_CONNECTORS_ROOT;
  const resolved = path.resolve(path.dirname(filePath), specifier);

  const relUi = path.relative(uiRoot, resolved).split(path.sep).join("/");
  if (!relUi.startsWith("../") && relUi !== "..") {
    return `@/${relUi}`;
  }

  const relConn = path.relative(connectorsRoot, resolved).split(path.sep).join("/");
  if (!relConn.startsWith("../") && relConn !== "..") {
    return `@connectors/${relConn}`;
  }

  return null;
}

export function findRelativeImports(source, filePath, roots = {}) {
  const cleaned = stripComments(source);
  const violations = [];
  for (const match of cleaned.matchAll(RELATIVE_IMPORT_RE)) {
    const specifier = match[2];
    const index = match.index ?? 0;
    const specifierOffset = match[0].indexOf(specifier);
    violations.push({
      file: filePath,
      line: lineNumberAt(cleaned, index + Math.max(specifierOffset, 0)),
      specifier,
      suggestion: suggestAlias(filePath, specifier, roots),
    });
  }
  return violations;
}

function walkUiSources(dir) {
  const files = [];
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    if (SKIP_ENTRIES.has(entry.name)) continue;
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) {
      files.push(...walkUiSources(full));
    } else if (entry.name.endsWith(".ts") || entry.name.endsWith(".tsx")) {
      files.push(full);
    }
  }
  return files.sort();
}

export function scanUiImportAliases(roots = {}) {
  const uiRoot = roots.uiRoot ?? DEFAULT_UI_ROOT;
  const files = walkUiSources(uiRoot);
  const violations = [];
  for (const file of files) {
    const source = readFileSync(file, "utf8");
    violations.push(...findRelativeImports(source, file, roots));
  }
  return { files, violations };
}

function formatViolation(v, baseDir) {
  const rel = path.relative(baseDir, v.file).split(path.sep).join("/");
  const hint = v.suggestion ? ` (use "${v.suggestion}")` : "";
  return `  ${rel}:${v.line}: relative import "${v.specifier}"${hint}`;
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const { files, violations } = scanUiImportAliases();
  if (violations.length > 0) {
    console.error(
      `ui-import-aliases: found ${violations.length} relative import(s) in manager/ui; use @/* or @connectors/* aliases:`,
    );
    for (const v of violations) {
      console.error(formatViolation(v, REPO_ROOT));
    }
    process.exit(1);
  }
  console.log(`ui-import-aliases ok (${files.length} files, all local imports use aliases)`);
}
