// Engine-side access for connector scripts: discovery from `engine.lock.json`,
// then authenticated `POST /v1/rpc`.
//
// The only way in is the Engine's own API (docs/write-boundary.md): this
// process never opens ark.db. Authentication is the lock-file token plus this
// process's own PID, which the Engine re-checks against the calling user — the
// token is read, never logged, and never written anywhere.
//
// Generic over the caller: `clientClass` identifies the script in the
// `x-client-class` header and the request correlation id, so each connector
// reports itself instead of inheriting another connector's name.

import { readFile } from "node:fs/promises";
import path from "node:path";

import { assertNotLive, assertUnofficialLock } from "./data-guard.mjs";

export const LOCK_FILE_NAME = "engine.lock.json";

/**
 * Where a dev Engine keeps the lock file: the data dir, per platform. Scripts
 * run from source, so the installed product's `Mundus` folder is refused.
 */
export function resolveDataDir(options) {
  return assertNotLive(requestedDataDir(options));
}

function requestedDataDir({ env = process.env, platform = process.platform } = {}) {
  const override = (env.MUNDUS_DATA_DIR ?? "").trim();
  if (override !== "") return path.resolve(override);
  if (platform === "win32") {
    const appData = (env.APPDATA ?? "").trim();
    if (appData === "") throw new Error("APPDATA is not set; pass --data-dir");
    return path.join(appData, "Mundus Dev");
  }
  if (platform === "darwin") {
    const home = (env.HOME ?? "").trim();
    if (home === "") throw new Error("HOME is not set; pass --data-dir");
    return path.join(home, "Library", "Application Support", "Mundus Dev");
  }
  const xdg = (env.XDG_CONFIG_HOME ?? "").trim();
  if (xdg !== "") return path.join(xdg, "Mundus Dev");
  const home = (env.HOME ?? "").trim();
  if (home === "") throw new Error("neither XDG_CONFIG_HOME nor HOME is set; pass --data-dir");
  return path.join(home, ".config", "Mundus Dev");
}

export class EngineRpcError extends Error {
  constructor(message, { operation, status, code } = {}) {
    super(message);
    this.name = "EngineRpcError";
    this.operation = operation;
    this.status = status;
    this.code = code;
  }
}

function apiVersionOf(lock) {
  const version = lock.api_version;
  if (typeof version === "string") return version;
  if (version && typeof version === "object") {
    return `${version.major}.${version.minor}.${version.patch}`;
  }
  throw new Error(`${LOCK_FILE_NAME} has no api_version; is this a Mundus Engine lock file?`);
}

/**
 * Reads the lock file. Returns the fields the client needs and nothing that
 * ends up in a log or a report.
 */
export async function readEngineLock(lockPath) {
  assertNotLive(lockPath);
  let raw;
  try {
    raw = await readFile(lockPath, "utf8");
  } catch (error) {
    throw new Error(
      `cannot read ${lockPath} (${error.code ?? error.message}); is the Engine running?`,
    );
  }
  let lock;
  try {
    lock = JSON.parse(raw);
  } catch {
    throw new Error(`${lockPath} is not JSON; the Engine may be starting up`);
  }
  assertUnofficialLock(lock, lockPath);
  if (typeof lock.auth_token !== "string" || lock.auth_token === "") {
    throw new Error(`${lockPath} holds no auth_token`);
  }
  const httpPort = Number(lock.http_port);
  if (!Number.isInteger(httpPort) || httpPort <= 0) {
    throw new Error(`${lockPath} holds no usable http_port`);
  }
  return { httpPort, authToken: lock.auth_token, apiVersion: apiVersionOf(lock), pid: lock.pid };
}

/**
 * `call(operation, params)` resolves to the operation's `data`. A failed
 * operation — `ok: false` — throws, because a silent partial import is worse
 * than a stopped one.
 */
export function createEngineClient({ lock, clientClass, fetchImpl = fetch, pid = process.pid }) {
  if (typeof clientClass !== "string" || clientClass.trim() === "") {
    throw new Error("createEngineClient needs a clientClass; it is sent as x-client-class");
  }
  const endpoint = `http://127.0.0.1:${lock.httpPort}/v1/rpc`;
  const headers = {
    authorization: `Bearer ${lock.authToken}`,
    "content-type": "application/json",
    "x-kosmos-client-pid": String(pid),
    "x-kosmos-api-version": lock.apiVersion,
    "x-client-class": clientClass,
  };
  let requestCount = 0;
  async function call(operation, params = {}) {
    // `_req_id` is not decoration: the Engine reads a top-level `id` as the
    // request id, so `objects.snapshot {id}` would arrive with no `id` at all
    // unless the request carries its own correlation id.
    requestCount += 1;
    const body = JSON.stringify({
      _req_id: `${clientClass}-${pid}-${requestCount}`,
      operation,
      ...params,
    });
    let response;
    try {
      response = await fetchImpl(endpoint, {
        method: "POST",
        headers,
        body,
        redirect: "error",
        signal: AbortSignal.timeout(30000),
      });
    } catch (error) {
      throw new EngineRpcError(`Engine unreachable at ${endpoint}: ${error.message}`, {
        operation,
        code: "unreachable",
      });
    }
    const text = await response.text();
    let payload;
    try {
      payload = JSON.parse(text);
    } catch {
      throw new EngineRpcError(`Engine answered ${response.status} with non-JSON`, {
        operation,
        status: response.status,
        code: "bad_response",
      });
    }
    if (!response.ok || payload.ok !== true) {
      const detail = payload.error ?? "no error text";
      throw new EngineRpcError(`${operation} failed (${response.status}): ${detail}`, {
        operation,
        status: response.status,
        code: payload.error ?? "failed",
      });
    }
    return payload.data;
  }
  return { call, endpoint };
}
