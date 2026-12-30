#!/usr/bin/env node
// The one way to the NSH CLI: the Manager is an NSH app, and the CLI that
// packages it must be the release its `nsh-core` pin names.
//
//   node desktop/scripts/nsh-cli.mjs package [windows|macos]
//   node desktop/scripts/nsh-cli.mjs install DIR   # CI: fetch the pinned CLI
import { execFileSync, spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { existsSync, mkdirSync, readFileSync } from "node:fs";
import { homedir } from "node:os";
import path from "node:path";
import process from "node:process";
import { fileURLToPath } from "node:url";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../..");
export const MANAGER_UI = path.join(root, "manager", "ui");
const EXE = process.platform === "win32" ? "nsh.exe" : "nsh";

export function nshVersion() {
  const manifest = readFileSync(path.join(root, "manager", "Cargo.toml"), "utf8");
  const pin = /^nsh-core = "=([\d.]+)"$/m.exec(manifest);
  if (!pin) throw new Error("manager/Cargo.toml has no exact nsh-core pin");
  return pin[1];
}

function versionOf(cli) {
  const probe = spawnSync(cli, ["--version"], { encoding: "utf8", windowsHide: true });
  return probe.status === 0 ? /\d+\.\d+\.\d+/.exec(probe.stdout)?.[0] : undefined;
}

/** `NSH_BIN`, else the first installed CLI of the pinned version. */
export function findNsh(env = process.env) {
  const version = nshVersion();
  const minor = version.split(".").slice(0, 2).join(".");
  const candidates = env.NSH_BIN
    ? [env.NSH_BIN]
    : [
        path.join(homedir(), ".nsh", "bin", EXE),
        path.join(homedir(), `.nsh-${minor}`, "bin", EXE),
        EXE,
      ];
  const found = candidates.find((cli) => versionOf(cli) === version);
  if (!found) {
    throw new Error(`no NSH CLI ${version} (tried ${candidates.join(", ")}); set NSH_BIN`);
  }
  return found;
}

/** `nsh package` for the Manager; returns the directory or `.app` it wrote. */
export function packageManager(target, env = process.env) {
  const result = spawnSync(findNsh(env), ["package", "--target", target, "."], {
    cwd: MANAGER_UI,
    stdio: "inherit",
    windowsHide: true,
    // NSH looks for the runner it built in its own target directory, so a
    // shared dependency cache would hide it.
    env: { ...env, CARGO_SHARED_DEPS: "0" },
  });
  if (result.status !== 0) throw new Error(`nsh package failed (${result.status})`);
  const name = target === "macos" ? "Mundus.app" : "Mundus";
  const built = path.join(MANAGER_UI, ".nsh", "out", name);
  if (!existsSync(built)) throw new Error(`nsh package wrote no ${built}`);
  return built;
}

/** The release archive for this machine, checked against its published sum. */
function install(dir) {
  const os = { darwin: "macos", win32: "windows" }[process.platform];
  const arch = process.arch === "arm64" ? "arm64" : "x86_64";
  const asset = `nsh-${os}-${arch}.${os === "windows" ? "zip" : "tar.gz"}`;
  const base = `https://github.com/longbridge/nsh/releases/download/v${nshVersion()}`;
  mkdirSync(dir, { recursive: true });
  const archive = path.join(dir, asset);
  execFileSync("curl", ["-fsSL", "--retry", "3", "-o", archive, `${base}/${asset}`]);
  const sum = execFileSync("curl", ["-fsSL", "--retry", "3", `${base}/${asset}.sha256`], {
    encoding: "utf8",
  }).split(/\s+/)[0];
  const actual = createHash("sha256").update(readFileSync(archive)).digest("hex");
  if (actual !== sum.toLowerCase()) throw new Error(`checksum of ${asset} does not match`);
  // Windows' own tar (bsdtar) reads zip; the GNU tar of Git Bash does not.
  const tar = os === "windows" ? path.join(process.env.SystemRoot, "System32", "tar.exe") : "tar";
  execFileSync(tar, ["-xf", archive, "-C", dir], { stdio: "inherit" });
  return path.join(dir, "nsh", "bin", EXE);
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const [command, argument] = process.argv.slice(2);
  if (command === "install" && argument) console.log(install(path.resolve(argument)));
  else if (command === "package") {
    const host = process.platform === "win32" ? "windows" : "macos";
    packageManager(argument ?? host);
  } else {
    console.error("usage: nsh-cli.mjs install DIR | package [windows|macos]");
    process.exit(2);
  }
}
