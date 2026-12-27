import assert from "node:assert/strict";
import path from "node:path";
import test from "node:test";
import {
  DEFAULT_CONNECTORS_ROOT,
  DEFAULT_UI_ROOT,
  findRelativeImports,
  scanUiImportAliases,
} from "./check-ui-import-aliases.mjs";

const roots = {
  uiRoot: DEFAULT_UI_ROOT,
  connectorsRoot: DEFAULT_CONNECTORS_ROOT,
};

test("allows alias and bare package imports", () => {
  const sample = `
import { View, Text } from "nsh";
import { Button } from "@/kit";
import type { ManagerState } from "@/state";
import registry from "@connectors/registry.json";
export { Page } from "@/page";
const mod = import("@/pages/activity");
`;
  const file = path.join(DEFAULT_UI_ROOT, "pages", "server.tsx");
  assert.deepEqual(findRelativeImports(sample, file, roots), []);
});

test("rejects relative static, multiline, re-export, side-effect, and dynamic imports", () => {
  const sample = [
    'import { Button } from "../kit";',
    "import {",
    "  Page,",
    '} from "../page";',
    'export { BackupRow } from "./storageBackups";',
    'import "../../../connectors/registry.json";',
    'const lazy = import("./helper");',
  ].join("\n");

  const file = path.join(DEFAULT_UI_ROOT, "pages", "storage.tsx");
  const found = findRelativeImports(sample, file, roots);

  assert.deepEqual(
    found.map((v) => ({ line: v.line, specifier: v.specifier, suggestion: v.suggestion })),
    [
      { line: 1, specifier: "../kit", suggestion: "@/kit" },
      { line: 4, specifier: "../page", suggestion: "@/page" },
      { line: 5, specifier: "./storageBackups", suggestion: "@/pages/storageBackups" },
      {
        line: 6,
        specifier: "../../../connectors/registry.json",
        suggestion: "@connectors/registry.json",
      },
      { line: 7, specifier: "./helper", suggestion: "@/pages/helper" },
    ],
  );
});

test("ignores relative paths inside comments", () => {
  const sample = `
// Example: import { foo } from "./foo";
/*
 * import { bar } from "../bar";
 */
import { kit } from "@/kit";
`;
  const file = path.join(DEFAULT_UI_ROOT, "App.tsx");
  assert.deepEqual(findRelativeImports(sample, file, roots), []);
});

test("manager/ui has zero non-alias relative imports", () => {
  const { files, violations } = scanUiImportAliases(roots);
  assert.ok(files.length > 0, "expected manager/ui TypeScript files to be scanned");
  assert.deepEqual(
    violations,
    [],
    violations
      .map((v) => `${v.file}:${v.line}: "${v.specifier}" -> "${v.suggestion ?? "alias"}"`)
      .join("\n"),
  );
});
