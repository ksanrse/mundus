#!/usr/bin/env node
// Watches dependency pins that rot silently (KOS-346): exact `=x.y.z` version
// requirements and pre-release requirements (`-rc`, `-beta`, `-alpha`, `-pre`)
// in Cargo.toml dependency specs. cargo-deny has no lint for these, so a
// forgotten RC pin only surfaces when it breaks a release build.
//
// New pins fail this check. To land one deliberately, add it to ALLOWED below
// with a comment naming the upstream or experiment constraint that requires it
// — matching how deny.toml documents its skip list.
import { readFileSync, readdirSync, statSync } from "node:fs";
import { join, relative } from "node:path";
import { pathToFileURL } from "node:url";

// "crate@<manifest dir>" → exact requirement string that is allowed.
const ALLOWED = new Map([
  // ed25519-dalek 3.0.0-rc.0 (workspace dep, used by kernel and the engine
  // replication test fixtures): the 3.x line carries the API noq/iroh need; no
  // stable 3.x exists yet. Revisit on the first stable 3.x release.
  ["Cargo.toml::ed25519-dalek", "=3.0.0-rc.0"],
  // hpke =0.14.1: the iroh/noq stack pins the same RustCrypto draft suite;
  // a caret bump splits the crypto traits.
  ["Cargo.toml::hpke", "=0.14.1"],
  // embed-resource =3.0.11: Windows resource compiler helper, pinned so every
  // shipped exe's VERSIONINFO is reproducible.
  ["runtime/crates/pe-version-info/Cargo.toml::embed-resource", "=3.0.11"],
  // The Manager and the Dictation pill share one gpui stack, bought from
  // crates.io since MNDS-8 (no `[patch.crates-io]` fork any more): 0.13.0 with
  // gpui-fast 0.1.22 and gpui-pre 0.3.16. Two gpui or wgpu versions in one
  // process are two incompatible types, so both manifests pin the exact
  // versions, and they must move together with Atlas and Dictation.
  ["manager/Cargo.toml::gpui", "=0.13.0"],
  ["manager/Cargo.toml::gpui-component", "=0.13.0"],
  ["manager/Cargo.toml::gpui-fast-backend", "=0.1.22"],
  ["plugins/dictation/Cargo.toml::gpui", "=0.13.0"],
  ["plugins/dictation/Cargo.toml::gpui-fast-backend", "=0.1.22"],
  // nsh-platform-gpui =0.9.0, named in manager/manager-nsh — the one in-tree
  // seam between the Manager and the host. The host runs the bundle `nsh`
  // emits, so it moves with the tool that builds `manager/ui`, and 0.9.0 is
  // also what demands gpui-fast ^0.1.22, which is why gpui-kit is 0.13.
  ["manager/manager-nsh/Cargo.toml::nsh-platform-gpui", "=0.9.0"],
  // wgpu =30.0.1 and image =0.25.10: the pill's shader runs on the device
  // gpui-fast creates, and `gpu_scope` hands that device an `image` buffer,
  // so a caret bump of either would not compile against gpui's own device.
  // gpui-fast 0.1.22 resolves wgpu 30: the pill moved with it.
  ["plugins/dictation/Cargo.toml::wgpu", "=30.0.1"],
  ["plugins/dictation/Cargo.toml::image", "=0.25.10"],
  // raw-window-handle =0.6.2: the Manager reads its own HWND out of the window
  // (`chrome`) and the pill does the same, and the trait they use has to be
  // the one gpui-fast was built against — a caret bump would give it a second,
  // incompatible `HasWindowHandle` implementation to resolve.
  ["manager/Cargo.toml::raw-window-handle", "=0.6.2"],
  ["plugins/dictation/Cargo.toml::raw-window-handle", "=0.6.2"],
  // KOS-423 is a reproducible comparison of Automerge, Loro, and Yrs merge
  // behavior and encoded sizes. Pin all inputs, including JSON serialization,
  // so regenerating its standalone lockfile cannot silently change results.
  ["experiments/kos423-merge-harness/Cargo.toml::automerge", "=0.12.0"],
  ["experiments/kos423-merge-harness/Cargo.toml::loro", "=1.16.2"],
  ["experiments/kos423-merge-harness/Cargo.toml::yrs", "=0.28.0"],
  ["experiments/kos423-merge-harness/Cargo.toml::serde_json", "=1.0.145"],
]);

// Vendored/upstream trees and generated dirs are not our pins to police.
const SKIP_DIRS = new Set(["vendor", "target", "node_modules", ".tmp", ".git"]);
const PRERELEASE = /-(?:rc|beta|alpha|pre)(?:\.|\b)/;

function* cargoTomls(dir) {
  for (const entry of readdirSync(dir)) {
    const path = join(dir, entry);
    if (entry === "Cargo.toml") yield path;
    else if (!SKIP_DIRS.has(entry) && statSync(path).isDirectory()) yield* cargoTomls(path);
  }
}

// Finds "<dep> = \"<req>\"" and `version = "<req>"` inside `{ ... }` specs.
// [package]/[workspace.package] version lines are the crate's own version, not
// a requirement, and are skipped via section tracking.
function offendingPins(manifest) {
  const hits = [];
  let section = "";
  for (const line of readFileSync(manifest, "utf8").split("\n")) {
    const header = line.match(/^\s*\[([^\]]+)\]/);
    if (header) section = header[1].trim();
    if (section === "package" || section === "workspace.package") continue;
    const dep = line.match(/^\s*([A-Za-z0-9_-]+)\s*=\s*"([^"]+)"/);
    const inline = line.match(/^\s*([A-Za-z0-9_-]+)\s*=\s*\{[^}]*version\s*=\s*"([^"]+)"/);
    const bare = line.match(/^\s*version\s*=\s*"([^"]+)"/);
    const name = dep?.[1] ?? inline?.[1] ?? null;
    const req = dep?.[2] ?? inline?.[2] ?? bare?.[1] ?? null;
    if (!req || (!req.startsWith("=") && !PRERELEASE.test(req))) continue;
    // `version = "..."` under a [dependencies.X] table uses the table name.
    const tableDep = section.match(/(?:^|\.)dependencies\.([A-Za-z0-9_-]+)$/)?.[1];
    hits.push({ dep: name ?? tableDep ?? "(unknown)", req });
  }
  return hits;
}

export function collectViolations(root) {
  const violations = [];
  for (const manifest of cargoTomls(root)) {
    // ALLOWED keys are written with forward slashes; Windows joins with `\`.
    const rel = relative(root, manifest).replaceAll("\\", "/");
    for (const hit of offendingPins(manifest)) {
      const key = `${rel}::${hit.dep}`;
      if (ALLOWED.get(key) === hit.req) continue;
      violations.push(`${rel}: ${hit.dep} = "${hit.req}"`);
    }
  }
  return violations;
}

const isMain = process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href;
if (isMain) {
  const violations = collectViolations(process.cwd());
  if (violations.length) {
    console.error("New exact or pre-release dependency pins found:");
    for (const v of violations) console.error(`  ${v}`);
    console.error(
      "Document the constraint in ALLOWED in scripts/check-dep-pins.mjs, or relax the pin.",
    );
    process.exit(1);
  }
  console.log("dep-pins ok: no undocumented exact/pre-release pins");
}
