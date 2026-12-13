// Keeps `manager/ui/bundle.js` in step with the pages before the Manager is
// built.
//
// The Manager embeds the bundle at compile time (`include_str!`), so a stale
// file is a stale window: `just demo` and `just dev` both used to show whatever
// was committed last, however old. Both call this first; a checkout without an
// `nsh` toolchain keeps the committed bundle, which is why it lives in the tree.
import { copyFileSync, existsSync } from "node:fs";
import { spawn, spawnSync } from "node:child_process";
import net from "node:net";
import path from "node:path";

const UI = path.join("manager", "ui");

/** True when the `nsh` toolchain answers, so the pages can be compiled here. */
function hasNsh() {
  const probe = spawnSync("nsh", ["--version"], { encoding: "utf8" });
  return probe.status === 0;
}

/**
 * Rebuilds the pages into `manager/ui/bundle.js`. Resolves to whether this run
 * compiled them; without `nsh` it says so and leaves the committed file alone.
 */
export function refreshBundle({ root, log = (line) => console.error(line) } = {}) {
  if (!hasNsh()) {
    log("ui: no `nsh` on PATH; the committed manager/ui/bundle.js is what gets built in");
    return false;
  }
  const ui = path.join(root, UI);
  const build = spawnSync("nsh", ["build", "."], { cwd: ui, stdio: "inherit", windowsHide: true });
  if (build.status !== 0) {
    log(
      `ui: \`nsh build\` failed (${build.status ?? build.error?.message}); keeping the committed bundle`,
    );
    return false;
  }
  const built = path.join(ui, ".nsh", "out", "bundle.js");
  if (!existsSync(built)) {
    log(`ui: no ${built}; keeping the committed bundle`);
    return false;
  }
  copyFileSync(built, path.join(ui, "bundle.js"));
  return true;
}

/// Resolves once `port` accepts a connection; rejects when it never does.
function waitForPort(port, attempts, pollMs) {
  return new Promise((resolve, reject) => {
    let left = attempts;
    const probe = () => {
      const socket = net.connect({ port, host: "127.0.0.1" });
      socket.once("connect", () => {
        socket.destroy();
        resolve();
      });
      socket.once("error", () => {
        socket.destroy();
        left -= 1;
        if (left <= 0) reject(new Error(`nothing listening on 127.0.0.1:${port}`));
        else setTimeout(probe, pollMs);
      });
    };
    probe();
  });
}

/**
 * Starts `nsh dev --server-only`: it compiles the pages and serves them, and a
 * host that points at it (`MUNDUS_NSH_DEV_SERVER=ws://127.0.0.1:<port>/ws`)
 * reloads a page the moment it is saved. Resolves to the child; a caller that
 * exits kills it, so no server is left behind.
 */
export async function startDevServer({ root, port = 8790, waitMs = 60_000 }) {
  const child = spawn("nsh", ["dev", "--server-only", "--port", String(port)], {
    cwd: path.join(root, UI),
    stdio: "ignore",
    windowsHide: true,
  });
  try {
    await waitForPort(port, Math.ceil(waitMs / 500), 500);
  } catch (error) {
    child.kill();
    throw new Error(`${error.message}; is another \`nsh dev\` running?`);
  }
  return child;
}
