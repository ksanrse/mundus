// Engine-side access for the importer: discovery from `engine.lock.json`, then
// authenticated `POST /v1/rpc`.
//
// The only way in is the Engine's own API (docs/write-boundary.md): this
// process never opens ark.db. Authentication is the lock-file token plus this
// process's own PID, which the Engine re-checks against the calling user — the
// token is read, never logged, and never written anywhere.

import { readFile } from "node:fs/promises";
import path from "node:path";

export const LOCK_FILE_NAME = "engine.lock.json";
const CLIENT_CLASS = "hevy-import";

/** Where the Engine keeps the lock file: the data dir, per platform. */
export function resolveDataDir({ env = process.env, platform = process.platform } = {}) {
  const override = (env.MUNDUS_DATA_DIR ?? "").trim();
  if (override !== "") return path.resolve(override);
  if (platform === "win32") {
    const appData = (env.APPDATA ?? "").trim();
    if (appData === "") throw new Error("APPDATA is not set; pass --data-dir");
    return path.join(appData, "Mundus");
  }
  if (platform === "darwin") {
    const home = (env.HOME ?? "").trim();
    if (home === "") throw new Error("HOME is not set; pass --data-dir");
    return path.join(home, "Library", "Application Support", "Mundus");
  }
  const xdg = (env.XDG_CONFIG_HOME ?? "").trim();
  if (xdg !== "") return path.join(xdg, "Mundus");
  const home = (env.HOME ?? "").trim();
  if (home === "") throw new Error("neither XDG_CONFIG_HOME nor HOME is set; pass --data-dir");
  return path.join(home, ".config", "Mundus");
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
export function createEngineClient({ lock, fetchImpl = fetch, pid = process.pid }) {
  const endpoint = `http://127.0.0.1:${lock.httpPort}/v1/rpc`;
  const headers = {
    authorization: `Bearer ${lock.authToken}`,
    "content-type": "application/json",
    "x-kosmos-client-pid": String(pid),
    "x-kosmos-api-version": lock.apiVersion,
    "x-client-class": CLIENT_CLASS,
  };
  let requestCount = 0;
  async function call(operation, params = {}) {
    // `_req_id` is not decoration: the Engine reads a top-level `id` as the
    // request id, so `objects.snapshot {id}` would arrive with no `id` at all
    // unless the request carries its own correlation id.
    requestCount += 1;
    const body = JSON.stringify({
      _req_id: `${CLIENT_CLASS}-${pid}-${requestCount}`,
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

/** The live registration, so a write sends the version the Core expects. */
export async function readWorkoutType(client, typeId) {
  const data = await client.call("types.get", { typeId });
  const version = data?.definition?.version;
  const canonicalId = data?.summary?.typeId ?? typeId;
  if (typeof version !== "string" || version === "") {
    throw new Error(`Engine returned no version for ${typeId}`);
  }
  return { typeId: canonicalId, version };
}
