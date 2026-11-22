// KOS-378: inside-out signing for Mundus Manager.app. `codesign --deep` is
// the deprecated one-shot form; signing every nested Mach-O explicitly and
// sealing the bundle last is the order Apple's tooling expects, and it is the
// only arrangement where a post-sign edit is impossible to miss.
//
// Ad-hoc (`--sign -`) is the unsigned-release path: valid seal, no identity.
// Gatekeeper on macOS <=15 then offers the "unverified developer / Open
// Anyway" flow; on macOS 26 quarantined unnotarized apps are blocked either
// way, so first-install guidance lives in docs + the release notes, not in
// the signature. When CODESIGN_IDENTITY lands (KOS-349) the same plan gains
// hardened runtime + secure timestamp for notarization.
import { spawnSync } from "node:child_process";
import { openSync, readSync, closeSync, readdirSync, statSync } from "node:fs";
import path from "node:path";

export const BUNDLE_ID = "computer.mundus.app";

const MACHO_MAGICS = new Set([0xfeedface, 0xfeedfacf, 0xcafebabe, 0xcafebabf]);

export function isMachO(file) {
  const fd = openSync(file, "r");
  try {
    const buf = Buffer.alloc(4);
    if (readSync(fd, buf, 0, 4, 0) < 4) return false;
    // Thin magics are little-endian on disk (cf fa ed fe); fat magics are
    // big-endian (ca fe ba be). Check both interpretations.
    return MACHO_MAGICS.has(buf.readUInt32BE(0)) || MACHO_MAGICS.has(buf.readUInt32LE(0));
  } finally {
    closeSync(fd);
  }
}

/** Every Mach-O inside the bundle, deepest paths first (inside-out order). */
export function listMachOFiles(appRoot) {
  const found = [];
  const walk = (dir, depth) => {
    for (const name of readdirSync(dir)) {
      const file = path.join(dir, name);
      const stat = statSync(file);
      if (stat.isDirectory()) walk(file, depth + 1);
      else if (stat.isFile() && isMachO(file)) found.push({ file, depth });
    }
  };
  walk(appRoot, 0);
  return found.sort((a, b) => b.depth - a.depth).map(({ file }) => file);
}

/** Every nested `.app` bundle inside `appRoot`, deepest paths first. */
export function listNestedBundles(appRoot) {
  const found = [];
  const walk = (dir, depth) => {
    for (const name of readdirSync(dir)) {
      const entry = path.join(dir, name);
      if (!statSync(entry).isDirectory()) continue;
      if (name.endsWith(".app")) found.push({ entry, depth });
      walk(entry, depth + 1);
    }
  };
  walk(appRoot, 0);
  return found.sort((a, b) => b.depth - a.depth).map(({ entry }) => entry);
}

/**
 * The ordered codesign invocations for `appRoot`. Every Mach-O except the
 * main executable is signed first, then any nested `.app` bundles deepest
 * first; the outer bundle seal (which re-signs the main executable and writes
 * CodeResources) is always last so no file can change after the seal exists.
 * `identity` undefined selects the ad-hoc path.
 */
export function signingCommands({
  appRoot,
  machos,
  nestedBundles = [],
  mainExecutableName,
  identity,
  keychain,
  timestamp,
  hardened = true,
  requirement,
}) {
  const mainExe = path.join(appRoot, "Contents", "MacOS", mainExecutableName);
  const stamp = timestamp ?? (identity ? "--timestamp" : "--timestamp=none");
  // The hardened runtime refuses the microphone without an audio-input
  // entitlement, and this build carries no entitlements file yet. A local
  // identity therefore signs without it; a Developer ID (KOS-349) brings
  // both.
  const runtime = identity && hardened ? ["--options", "runtime"] : [];
  const flags = identity ? [...runtime, stamp] : ["--timestamp=none"];
  // A signing identity kept outside the login keychain is passed explicitly:
  // codesign searches only the keychains in the user's search list.
  const store = keychain ? ["--keychain", keychain] : [];
  const sign = identity ?? "-";
  const commands = machos
    .filter((file) => file !== mainExe)
    .map((target) => {
      const name = path.basename(target).replace(/[^A-Za-z0-9.-]/g, "-");
      return {
        target,
        args: [
          "--force",
          ...flags,
          ...store,
          "--sign",
          sign,
          "--identifier",
          `${BUNDLE_ID}.${name}`,
          target,
        ],
      };
    });
  for (const bundle of nestedBundles) {
    commands.push({
      target: bundle,
      args: ["--force", ...flags, ...store, "--sign", sign, bundle],
    });
  }
  commands.push({
    target: appRoot,
    args: [
      "--force",
      ...flags,
      ...store,
      // macOS remembers a privacy grant by this requirement, so naming the
      // certificate itself keeps the grant across rebuilds.
      // One argument: codesign reads a space-separated requirement as a file
      // name and answers «invalid requirement specification».
      ...(requirement ? [`-r=${requirement}`] : []),
      "--sign",
      sign,
      "--identifier",
      BUNDLE_ID,
      appRoot,
    ],
  });
  return commands;
}

function run(cmd, args) {
  const result = spawnSync(cmd, args, { stdio: "inherit" });
  if ((result.status ?? 1) !== 0) {
    throw new Error(`${cmd} ${args[0] ?? ""} failed (exit ${result.status})`);
  }
}
/**
 * Sign `appRoot` inside-out and prove the seal before returning. Detritus
 * xattrs are stripped first: FinderInfo/resource-fork leftovers make
 * `codesign --strict` fail with "detritus not allowed".
 */
export function signMacosApp(
  appRoot,
  { mainExecutableName, identity, keychain, timestamp, hardened, requirement } = {},
) {
  const probe = spawnSync("xattr", ["-cr", appRoot], { stdio: "ignore" });
  if ((probe.status ?? 1) !== 0) throw new Error(`xattr -cr failed on ${appRoot}`);
  for (const { args } of signingCommands({
    appRoot,
    machos: listMachOFiles(appRoot),
    nestedBundles: listNestedBundles(appRoot),
    mainExecutableName,
    identity,
    keychain,
    timestamp,
    hardened,
    requirement,
  })) {
    run("codesign", args);
  }
  verifyMacosAppSignature(appRoot);
}

/**
 * Log the Gatekeeper assessment for `appRoot`. An unnotarized ad-hoc app is
 * expected to be rejected by spctl — that is the "unverified developer"
 * path, not a build failure. The verdict text is logged so nightly output
 * shows which Gatekeeper bucket the artifact lands in; codesign --verify is
 * the fail-closed check.
 */
export function logGatekeeperAssessment(appRoot) {
  for (const args of [
    ["spctl", "--assess", "--type", "execute", "-vvv", appRoot],
    ["syspolicy_check", "distribution", appRoot],
  ]) {
    const result = spawnSync(args[0], args.slice(1), { encoding: "utf8" });
    const out = `${result.stdout ?? ""}${result.stderr ?? ""}`.trim();
    console.log(`[macos-sign] $ ${args.join(" ")}\n${out || "(no output)"}`);
  }
}

/** Fail the build unless the deep+strict seal verifies end to end. */
export function verifyMacosAppSignature(appRoot) {
  const result = spawnSync("codesign", ["--verify", "--deep", "--strict", "--verbose=2", appRoot], {
    encoding: "utf8",
  });
  if ((result.status ?? 1) !== 0) {
    throw new Error(
      `codesign --verify --deep --strict failed for ${appRoot}:\n${result.stderr ?? ""}`,
    );
  }
}
