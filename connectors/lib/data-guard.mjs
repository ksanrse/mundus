// Scripts run from source are unofficial builds: they never touch the user's
// live Mundus data and never start an official Mundus binary. Same rules as
// core/crates/data-guard.
import { readFileSync, readlinkSync, statSync } from "node:fs";
import os from "node:os";
import path from "node:path";

// MIGRATION(KOS-267): Kosmos is the pre-rename folder.
const LIVE_NAMES = ["Mundus", "Kosmos", "mundus-server"];
const UNOFFICIAL_MARKER = ["mundus-build:", "unofficial"].join(" ");
const MAX_LINKS = 40;

// The home directory comes from the system (getpwuid / the user profile), so
// overriding HOME or APPDATA does not move the fence.
function liveRoots(home = os.userInfo().homedir, env = process.env) {
  // An unknown home would turn the fence into relative paths: refuse instead.
  if (!home || !path.isAbsolute(home)) {
    throw new Error("Не удалось определить домашнюю папку: скрипт из исходников не работает.");
  }
  const bases = [path.join(home, ".config"), path.join(home, ".local", "share")];
  if (process.platform === "darwin") {
    bases.push(path.join(home, "Library", "Application Support"));
  }
  if (process.platform === "win32") {
    bases.push(path.join(home, "AppData", "Roaming"), path.join(home, "AppData", "Local"));
    bases.push(env.APPDATA, env.LOCALAPPDATA);
  } else if (process.platform !== "darwin") {
    bases.push(env.XDG_CONFIG_HOME, env.XDG_DATA_HOME);
  }
  return bases.filter(Boolean).flatMap((base) => LIVE_NAMES.map((name) => path.join(base, name)));
}

// Absolute, with `..` and every symlink (dangling ones too) resolved; the part
// that does not exist yet is kept as written.
function resolveLinks(input) {
  let pending = path.resolve(input).split(path.sep);
  let resolved = `${pending.shift()}${path.sep}`;
  let links = 0;
  while (pending.length > 0) {
    const part = pending.shift();
    if (part === "" || part === ".") continue;
    if (part === "..") {
      resolved = path.dirname(resolved);
      continue;
    }
    const next = path.join(resolved, part);
    let target;
    try {
      target = readlinkSync(next);
    } catch {
      resolved = next;
      continue;
    }
    links += 1;
    if (links > MAX_LINKS) return null;
    const rest = target.split(path.sep);
    if (path.isAbsolute(target)) resolved = `${rest.shift()}${path.sep}`;
    pending = [...rest, ...pending];
  }
  return resolved;
}

function names(input) {
  const folded = ["darwin", "win32"].includes(process.platform) ? input.toLowerCase() : input;
  return folded.split(path.sep).filter(Boolean);
}

function startsWith(target, prefix) {
  return prefix.every((part, index) => target[index] === part);
}

function identity(target) {
  try {
    const { dev, ino } = statSync(target, { bigint: true });
    return `${dev}:${ino}`;
  } catch {
    return null;
  }
}

function ancestors(target) {
  const list = [target];
  while (path.dirname(list.at(-1)) !== list.at(-1)) list.push(path.dirname(list.at(-1)));
  return list;
}

// Whether `target` is `root` or below it, by name or by file identity.
function inside(target, root) {
  if (startsWith(names(target), names(root))) return true;
  const anchor = ancestors(root).find((entry) => identity(entry) !== null);
  if (anchor === undefined) return false;
  const tail = names(path.relative(anchor, root));
  const anchorId = identity(anchor);
  return ancestors(target)
    .filter((entry) => identity(entry) === anchorId)
    .some((entry) => startsWith(names(path.relative(entry, target)), tail));
}

/** Whether `target` is a live data folder, lies inside one, or contains one. */
export function touchesLiveData(target, roots = liveRoots()) {
  const resolved = resolveLinks(target);
  if (resolved === null) return true;
  return roots.some((root) => {
    const real = resolveLinks(root);
    return real === null || inside(resolved, real) || inside(real, resolved);
  });
}

// The first lock or official marker at or above `target` that does not say it is
// unofficial: a custom folder the official program works with.
function foreignLock(target) {
  for (const folder of ancestors(resolveLinks(target) ?? path.resolve(target))) {
    for (const name of ["engine.lock.json", "mundus-server.lock.json", "official-data.json"]) {
      const lock = path.join(folder, name);
      try {
        if (JSON.parse(readFileSync(lock, "utf8"))?.official_build === false) continue;
      } catch (error) {
        if (error.code === "ENOENT" || error.code === "ENOTDIR") continue;
      }
      return lock;
    }
  }
  return null;
}

/** Returns `target`, or throws when a script must not touch it. */
export function assertNotLive(target, roots) {
  if (touchesLiveData(target, roots)) {
    throw new Error(
      `Скрипт из исходников не открывает рабочие данные Mundus: ${target}. ` +
        "Они доступны только официальной сборке. Укажите другую папку (MUNDUS_DATA_DIR или --data-dir).",
    );
  }
  const lock = foreignLock(target);
  if (lock !== null) {
    throw new Error(
      `Скрипт из исходников не открывает эту папку: в ${lock} нет "official_build": false. ` +
        "Укажите другую папку.",
    );
  }
  return target;
}

/**
 * Returns `binary`, or throws unless it is an unofficial build. The file is read,
 * never run: binaries older than `--build-info` ignore the flag and start.
 */
export function assertUnofficialBinary(binary) {
  if (!readFileSync(binary).includes(UNOFFICIAL_MARKER)) {
    throw new Error(
      `Скрипт из исходников не запускает официальный Engine: ${binary}. ` +
        "Соберите программу из этой копии репозитория.",
    );
  }
  return binary;
}

/**
 * Returns `lock`, or throws unless an unofficial build wrote it: a copied lock,
 * or the installed Engine on another folder, would still lead to live data.
 */
export function assertUnofficialLock(lock, lockPath) {
  if (lock.official_build !== false) {
    throw new Error(
      `Скрипт из исходников не подключается к этому Engine (${lockPath}): в lock-файле нет ` +
        '"official_build": false. Запустите Engine, собранный из этой копии репозитория.',
    );
  }
  return lock;
}

/** The local server's lock in `directory`, only if an unofficial server wrote it. */
export function readServerLock(directory) {
  const lockPath = path.join(assertNotLive(directory), "mundus-server.lock.json");
  return assertUnofficialLock(JSON.parse(readFileSync(lockPath, "utf8")), lockPath);
}
