// Which workspace crates the Rust test run must cover. The planner answers
// with package names; nextest widens each one to its reverse dependencies
// (`rdeps`), so the dependency graph is never repeated here. Anything this
// module cannot place answers null: run the whole workspace.

import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { createPlan } from "./check-plan.mjs";

// Files a crate's tests read although cargo sees no dependency on their owner.
const EXTRA_READERS = [
  // engine-base/src/lock_file.rs includes the Engine's entry point.
  [/^runtime\/src\/main\.rs$/, ["engine-base"]],
  // connectors_auth.rs includes the registry; the node and server tests build
  // the real connector bundle.
  [/^connectors\//, ["engine", "mundus-node", "mundus-server"]],
];

export function workspaceCrates(root = process.cwd()) {
  if (!existsSync(join(root, "Cargo.toml"))) return [];
  const read = (path) => readFileSync(join(root, path), "utf8");
  const members = read("Cargo.toml").match(/^members\s*=\s*\[([^\]]*)\]/m)?.[1];
  return [...(members ?? "").matchAll(/"([^"]+)"/g)].map(([, dir]) => ({
    dir,
    name: read(`${dir}/Cargo.toml`).match(/^\[package\][^[]*?^name\s*=\s*"([^"]+)"/m)?.[1],
  }));
}

/**
 * Package names whose tests (and whose dependants' tests) cover `paths`; an
 * empty list means no Rust test can observe them, null means all of them.
 * Callers have already sent manifests, lockfiles, build scripts and workflows
 * to the full gate.
 */
export function affectedPackages(paths, crates = workspaceCrates()) {
  if (crates.length === 0 || crates.some((crate) => !crate.name)) return null;
  const packages = new Set();
  for (const path of paths) {
    for (const [pattern, readers] of EXTRA_READERS)
      if (pattern.test(path)) for (const name of readers) packages.add(name);
    // The longest member directory wins: `runtime` also holds `runtime/crates/*`.
    const owner = crates
      .filter((crate) => path.startsWith(`${crate.dir}/`))
      .sort((a, b) => b.dir.length - a.dir.length)[0];
    const inRustTree = /^(?:runtime|core\/crates)\//.test(path);
    // A Rust-tree file outside every member (or the gate's own runner) may
    // feed anything.
    const unlisted = owner?.dir === "runtime" && /^runtime\/(?:crates|scripts)\//.test(path);
    if (inRustTree && (!owner || unlisted)) return null;
    if (owner) packages.add(owner.name);
  }
  return [...packages].sort();
}

/** The nextest filterset for those packages. */
export function nextestFilter(packages) {
  return packages.map((name) => `rdeps(=${name})`).join(" + ");
}

// CI entry: changed paths on stdin, one per line; prints the filter, "none",
// or nothing for the whole workspace.
export function testFilter(paths) {
  const plan = createPlan({ files: paths });
  if (plan.full || !plan.rustPackages) return "";
  return plan.rustPackages.length ? nextestFilter(plan.rustPackages) : "none";
}

if (process.argv[1] && fileURLToPath(import.meta.url) === process.argv[1]) {
  const paths = readFileSync(0, "utf8").split(/\r?\n/).filter(Boolean);
  process.stdout.write(`${testFilter(paths)}\n`);
}
