import { createHash } from "node:crypto";
import { promises as fs } from "node:fs";
import path from "node:path";

export function fail(message) {
  throw new Error(message);
}

export function canonical(value) {
  if (Array.isArray(value)) return value.map(canonical);
  if (value && Object.prototype.toString.call(value) === "[object Object]") {
    return Object.fromEntries(
      Object.keys(value)
        .sort()
        .map((key) => [key, canonical(value[key])]),
    );
  }
  return value;
}

export function bytes(value) {
  return Buffer.from(`${JSON.stringify(canonical(value))}\n`, "utf8");
}

export async function readJson(file) {
  const value = JSON.parse(await fs.readFile(file, "utf8"));
  if (!value || Object.prototype.toString.call(value) !== "[object Object]" || Array.isArray(value))
    fail("input must be a JSON object");
  return value;
}

export async function writeAtomic(file, data) {
  const absolute = path.resolve(file);
  await fs.mkdir(path.dirname(absolute), { recursive: true });
  const temp = `${absolute}.${process.pid}.${Date.now()}.tmp`;
  try {
    await fs.writeFile(temp, data, { flag: "wx", mode: 0o600 });
    await fs.rename(temp, absolute);
  } finally {
    await fs.rm(temp, { force: true });
  }
}

export function requireArgs(argv, names) {
  const args = {};
  for (let i = 2; i < argv.length; i += 1) {
    const key = argv[i];
    if (!key.startsWith("--") || i + 1 >= argv.length || argv[i + 1].startsWith("--"))
      fail(`missing value for ${key}`);
    args[key.slice(2)] = argv[++i];
  }
  for (const name of names) if (!args[name]) fail(`required argument --${name}`);
  return args;
}

export function integer(value, name) {
  const n = Number(value);
  if (!Number.isSafeInteger(n) || n < 0) fail(`${name} must be a non-negative integer`);
  return n;
}

export function semver(value, name) {
  if (
    Object.prototype.toString.call(value) !== "[object String]" ||
    !/^\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?(?:\+[0-9A-Za-z.-]+)?$/.test(value)
  )
    fail(`${name} must be semantic version`);
  return value;
}

/**
 * Semver precedence, prerelease included: `-1`, `0`, `1`. `a.split(".")` with
 * `Number` — the shape this replaced — turns `0.11.0-nightly.1` into `NaN`, and
 * every comparison against `NaN` is false, so a nightly silently passed a
 * "strictly newer" gate it had not met. Build metadata is ignored, as semver
 * says.
 */
export function compareSemver(a, b) {
  const parse = (value) => {
    const [core, pre = ""] = String(value).trim().split("+")[0].split("-", 2);
    const numbers = core.split(".").map(Number);
    return { numbers, pre: pre === "" ? [] : pre.split(".") };
  };
  const left = parse(a);
  const right = parse(b);
  for (let i = 0; i < 3; i += 1) {
    const l = left.numbers[i] ?? 0;
    const r = right.numbers[i] ?? 0;
    if (l !== r) return l < r ? -1 : 1;
  }
  // A release outranks its own prereleases.
  if (left.pre.length === 0 || right.pre.length === 0) {
    return left.pre.length === right.pre.length ? 0 : left.pre.length === 0 ? 1 : -1;
  }
  for (let i = 0; i < Math.max(left.pre.length, right.pre.length); i += 1) {
    const l = left.pre[i];
    const r = right.pre[i];
    if (l === undefined) return -1;
    if (r === undefined) return 1;
    if (l === r) continue;
    const lNumeric = /^\d+$/.test(l);
    const rNumeric = /^\d+$/.test(r);
    if (lNumeric && rNumeric) return Number(l) < Number(r) ? -1 : 1;
    if (lNumeric !== rNumeric) return lNumeric ? -1 : 1;
    return l < r ? -1 : 1;
  }
  return 0;
}

export function sha256(value, name) {
  if (Object.prototype.toString.call(value) !== "[object String]" || !/^[a-f0-9]{64}$/.test(value))
    fail(`${name} must be lowercase SHA-256`);
  return value;
}

export function documentHash(data) {
  return createHash("sha256").update(data).digest("hex");
}
