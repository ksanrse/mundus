// Path classes: the coarse model the planner exposes next to its fine-grained
// per-file check mapping (classify() in check-plan.mjs). Every changed path
// falls into exactly one class, and the class set decides the gate scope CI
// consumes: only a change whose files all share one fast class earns a narrow
// gate, while anything mixed or unknown escalates to the full gate —
// fail-closed, never a silent skip.
//
// The classes:
// - "rust"          — runtime/**, core/**, manager/src/**, any Cargo.toml or
//                     Cargo.lock: the Rust workspaces, full Rust gate.
// - "js-connectors" — connectors/** JS/mjs/json and scripts/build-connectors*.mjs:
//                     plain Node modules, connector tests only, no cargo.
// - "docs"          — docs/**, the root doc files, and prose (.md/.mdx/.txt)
//                     in the trees that carry human-read docs: doc checks only.
// - "release-pin"   — desktop/release-versions.json: version pin bump only,
//                     release-bom + format checks, no cargo.
// - "other"         — everything else (desktop/**, manager/ui/**, scripts/**,
//                     workflows, assets outside docs/, unknown paths): no fast
//                     path, the scope escalates to full.

// Connectors are plain Node modules run under node; a build script, when one
// appears, stays in this class by name.
const JS_CONNECTOR_PATH =
  /^(?:connectors\/\S+\.(?:[cm]?js|json)|scripts\/build-connectors[^/]*\.mjs)$/i;

// Dependency manifests fail closed even under connectors/: a lockfile or a
// package manifest changes what every gate builds, so it is never fast-class.
const MANIFEST_PATH =
  /(?:^|\/)(?:package\.json|(?:bun|pnpm|yarn)\.lock|package-lock\.json|Cargo\.(?:lock|toml)|dev-packages\.json|rust-toolchain(?:\.toml)?|\.tool-versions)$/;

const PROSE_EXTENSIONS = /\.(?:md|mdx|txt)$/i;
// .txt files that are build inputs rather than prose.
const TXT_BUILD_INPUTS = /(?:^|\/)(?:CMakeLists|requirements[^/]*)\.txt$/i;
// Trees whose prose is human-read documentation rather than build input.
const PROSE_TREES = /^(?:desktop|runtime|packages|shared|connectors|core)\//i;

// Root-level documents and everything under docs/ are documentation whatever
// their extension.
export function isDocumentation(path) {
  return (
    /^docs\//i.test(path) ||
    /^(?:README|CHANGELOG|CONTRIBUTING|CODE_OF_CONDUCT|SECURITY|LICENSE|NOTICE|AUTHORS|HISTORY|ROADMAP)(?:\.[^/]*)?$/i.test(
      path,
    )
  );
}

// "prose" — human-read documentation; "build-input" — a .txt a build reads;
// null — not prose at all.
export function proseKind(path) {
  if (!PROSE_EXTENSIONS.test(path)) return null;
  return TXT_BUILD_INPUTS.test(path) ? "build-input" : "prose";
}

export function isProseTree(path) {
  return PROSE_TREES.test(path);
}

export function pathClass(path) {
  if (path === "desktop/release-versions.json") return "release-pin";
  if (JS_CONNECTOR_PATH.test(path) && !MANIFEST_PATH.test(path)) return "js-connectors";
  if (isDocumentation(path)) return "docs";
  const kind = proseKind(path);
  if (kind && isProseTree(path)) return kind === "prose" ? "docs" : "other";
  if (/(?:^|\/)Cargo\.(?:toml|lock)$/.test(path)) return "rust";
  if (/^(?:runtime|core)\//.test(path)) return "rust";
  if (/^manager\/src\//.test(path)) return "rust";
  return "other";
}

// The gate scope derived from the classes of the changed files. "fast" is the
// empty change: nothing to verify beyond the always-on fast scans. A single
// fast class shared by every file earns its narrow scope; any other
// combination — mixed classes, "rust", "other", unknown paths — is "full".
export function planScope(classes, changedCount) {
  if (changedCount === 0) return "fast";
  if (
    classes.length === 1 &&
    (classes[0] === "js-connectors" || classes[0] === "docs" || classes[0] === "release-pin")
  )
    return classes[0];
  return "full";
}
