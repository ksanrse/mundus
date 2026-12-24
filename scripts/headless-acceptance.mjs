#!/usr/bin/env node
import assert from "node:assert/strict";
import { spawn, spawnSync } from "node:child_process";
import { existsSync } from "node:fs";
import { mkdtemp, readFile, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { parseArgs } from "node:util";

const { values } = parseArgs({
  options: {
    impl: { type: "string" },
    binary: { type: "string" },
    keep: { type: "boolean", default: false },
  },
});
if (values.impl !== "rust-iroh") {
  throw new Error("only --impl rust-iroh is supported in this slice");
}
const root = await mkdtemp(join(tmpdir(), "mundus-headless-acceptance-"));
const binary = resolve(
  values.binary ?? process.env.MUNDUS_SYNCD_BIN ?? join(process.cwd(), "target", "debug", "mundus-syncd"),
);
assert.ok(existsSync(binary), `syncd binary not found: ${binary}; build it with cargo build -p engine --bin mundus-syncd`);
const endpoints = [];
const sleep = (ms) => new Promise((resolveSleep) => setTimeout(resolveSleep, ms));

async function waitFor(predicate, description, timeoutMs = 30000) {
  const deadline = Date.now() + timeoutMs;
  let lastError;
  while (Date.now() < deadline) {
    try {
      if (await predicate()) return;
    } catch (error) {
      lastError = error;
    }
    await sleep(100);
  }
  throw new Error(`timed out waiting for ${description}${lastError ? `: ${lastError}` : ""}`);
}

function db(dir, sql, params = []) {
  const python = [
    "import sqlite3,json,sys",
    "c=sqlite3.connect(sys.argv[1],uri=True)",
    "c.row_factory=sqlite3.Row",
    "rows=c.execute(sys.argv[2],json.loads(sys.argv[3])).fetchall()",
    "print(json.dumps([dict(r) for r in rows]))",
  ].join(";");
  const result = spawnSync(
    "python3",
    ["-c", python, `file:${join(dir, "ark.db")}?mode=ro`, sql, JSON.stringify(params)],
    { encoding: "utf8" },
  );
  assert.equal(result.status, 0, result.stderr || result.stdout);
  return JSON.parse(result.stdout);
}

function object(dir, id) {
  return db(
    dir,
    "SELECT id,type_id,type_version,title,content_json,props_json,created_at,updated_at,deleted_at FROM objects WHERE id=?",
    [id],
  )[0];
}

function vector(dir) {
  const row = db(dir, "SELECT value FROM sync_kv WHERE key=?", ["lan_sync.version_vector"])[0];
  return row ? JSON.parse(row.value) : {};
}

async function noPairingState(dir, otherDevice) {
  for (const key of ["sync.peer_transport_keys", "sync.peer_transport_kinds"]) {
    const row = db(dir, "SELECT value FROM sync_kv WHERE key=?", [key])[0];
    const map = row ? JSON.parse(row.value) : {};
    assert.equal(map[otherDevice], undefined, `${key} retained ${otherDevice}`);
  }
  assert.equal(db(dir, "SELECT device_id FROM device_registry_projection WHERE device_id=?", [otherDevice]).length, 0);
  assert.equal(existsSync(join(dir, "syncd-peer-ticket.json")), false);
}

class Endpoint {
  constructor(name, deviceId) {
    this.name = name;
    this.deviceId = deviceId;
    this.dir = join(root, name);
    this.child = null;
    this.lock = null;
    this.exited = false;
    this.exitPromise = null;
    endpoints.push(this);
  }
  async start() {
    this.exited = false;
    this.child = spawn(
      binary,
      [
        "--data-dir", this.dir,
        "--bind", "loopback",
        "--relay", "off",
        "--transport", "iroh",
        "--device-id", this.deviceId,
        "--device-name", this.name,
        "--test-ops",
        "--log-level", "info",
      ],
      {
        cwd: process.cwd(),
        env: { ...process.env, MUNDUS_SPACE_ID: "headless-acceptance" },
        stdio: ["ignore", "pipe", "pipe"],
      },
    );
    this.child.stdout.on("data", (chunk) => process.stdout.write(`[${this.name}] ${chunk}`));
    this.child.stderr.on("data", (chunk) => process.stderr.write(`[${this.name}] ${chunk}`));
    this.exitPromise = new Promise((resolveExit) => {
      this.child.once("exit", (code, signal) => {
        this.exited = true;
        resolveExit({ code, signal });
      });
    });
    await waitFor(async () => {
      try {
        this.lock = JSON.parse(await readFile(join(this.dir, "syncd.lock.json"), "utf8"));
        return true;
      } catch {
        return false;
      }
    }, `${this.name} lock`);
    const health = await this.request("/v1/health");
    assert.equal(health.status, 200, JSON.stringify(health.body));
    assert.equal(health.body.ok, true);
    assert.equal(health.body.data.device_id, this.deviceId);
    assert.equal(health.body.data.transport, "iroh");
    assert.ok(this.lock.transport_public_key, "lock must expose the stable transport key");
  }
  async request(path, { method, body, token } = {}) {
    const lock = this.lock ?? JSON.parse(await readFile(join(this.dir, "syncd.lock.json"), "utf8"));
    this.lock = lock;
    const response = await fetch(`http://127.0.0.1:${lock.control_port}${path}`, {
      method: method ?? (body === undefined ? "GET" : "POST"),
      headers: {
        authorization: `Bearer ${token ?? lock.auth_token}`,
        "content-type": "application/json",
        connection: "close",
      },
      body: body === undefined ? undefined : JSON.stringify(body),
      signal: AbortSignal.timeout(15000),
    });
    const text = await response.text();
    let parsed;
    try {
      parsed = JSON.parse(text);
    } catch {
      parsed = { raw: text };
    }
    return { status: response.status, body: parsed };
  }
  async ok(path, options) {
    const result = await this.request(path, options);
    assert.equal(result.status, 200, `${this.name} ${path}: ${JSON.stringify(result.body)}`);
    assert.equal(result.body.ok, true, `${this.name} ${path}: ${JSON.stringify(result.body)}`);
    return result.body.data;
  }
  snapshot() {
    return this.ok("/v1/sync/snapshot");
  }
  pairShow() {
    return this.ok("/v1/sync/pair/show", { body: {} });
  }
  pairConnect(ticket) {
    return this.ok("/v1/sync/pair/connect", { body: { pairing_code: ticket } });
  }
  pairAccept(deviceId) {
    return this.ok("/v1/sync/pair/accept", { body: { device_id: deviceId } });
  }
  pairDecline(deviceId) {
    return this.ok("/v1/sync/pair/decline", { body: { device_id: deviceId } });
  }
  testOp(body) {
    return this.ok("/v1/test/ops", { body });
  }
  put(id, title) {
    return this.testOp({ op: "put", id, title });
  }
  async stop() {
    if (!this.child || this.exited) return;
    const exited = this.exitPromise;
    this.child.kill("SIGTERM");
    const result = await Promise.race([exited, sleep(15000).then(() => null)]);
    if (!result) {
      this.child.kill("SIGKILL");
      await exited;
      throw new Error(`${this.name} did not exit after SIGTERM`);
    }
    assert.equal(result.code, 0, `${this.name} exit ${JSON.stringify(result)}`);
    await waitFor(() => !existsSync(join(this.dir, "syncd.lock.json")), `${this.name} lock removal`);
  }
  async adminShutdown() {
    await this.ok("/v1/admin/shutdown", { body: {} });
    const result = await Promise.race([this.exitPromise, sleep(15000).then(() => null)]);
    assert.ok(result, `${this.name} admin shutdown timed out`);
    assert.equal(result.code, 0);
  }
}

const a = new Endpoint("a", "device-a"), b = new Endpoint("b", "device-b"), c = new Endpoint("c", "device-c");
let succeeded = false;
try {
  await a.start();
  await b.start();
  const unauthenticated = await a.request("/v1/health", { token: "wrong" });
  assert.equal(unauthenticated.status, 401);
  console.log("PASS authenticated loopback readiness");

  const shown = await a.pairShow();
  const ticket = shown.pairing_ticket;
  const envelope = JSON.parse(ticket);
  assert.equal(envelope.v, 1);
  assert.equal(envelope.transport, "iroh");
  assert.ok(envelope.ticket);
  await b.pairConnect(ticket);
  await waitFor(async () => {
    const snapshot = await a.snapshot();
    return snapshot.incoming_pairing_requests.some((peer) => peer.device_id === "device-b");
  }, "B pending on A");
  assert.equal((await b.snapshot()).outgoing_pairing.status, "pending");
  await a.testOp({ op: "seed", id: "obj-a-seed", title: "A seed" });
  await sleep(300);
  assert.equal(object(b.dir, "obj-a-seed"), undefined);
  assert.equal(db(b.dir, "SELECT id FROM usage_sessions WHERE id=?", ["obj-a-seed-session"]).length, 0);
  console.log("PASS unknown peer is pending and data is blocked");

  await c.start();
  await c.pairConnect(ticket);
  await waitFor(async () => {
    const snapshot = await a.snapshot();
    return snapshot.incoming_pairing_requests.some((peer) => peer.device_id === "device-c");
  }, "C pending on A");
  await a.pairDecline("device-c");
  await waitFor(async () => (await c.snapshot()).outgoing_pairing?.status === "declined", "C decline");
  await noPairingState(a.dir, "device-c");
  await noPairingState(c.dir, "device-a");
  console.log("PASS third peer decline persists no pairing state");

  await a.pairAccept("device-b");
  await waitFor(async () => (await b.snapshot()).outgoing_pairing?.status === "connected", "B connected");
  await waitFor(() => object(b.dir, "obj-a-seed"), "seed catch-up on B");
  assert.equal(db(b.dir, "SELECT id FROM usage_sessions WHERE id=?", ["obj-a-seed-session"]).length, 1);
  assert.equal(db(b.dir, "SELECT id FROM usage_events WHERE id=?", ["obj-a-seed-event"]).length, 1);
  assert.ok(existsSync(join(b.dir, "syncd-peer-ticket.json")));
  await b.put("obj-b-live", "From B");
  await waitFor(() => object(a.dir, "obj-b-live"), "live B to A change");
  console.log("PASS explicit accept, ARK/usage replication and live change");

  const beforeRestart = b.lock;
  await b.stop();
  await a.put("obj-a-offline", "Written while B down");
  await b.start();
  assert.equal(b.lock.device_id, beforeRestart.device_id);
  assert.equal(b.lock.transport_public_key, beforeRestart.transport_public_key);
  await waitFor(() => object(b.dir, "obj-a-offline"), "offline catch-up after B restart");
  assert.equal((await a.snapshot()).incoming_pairing_requests.some((peer) => peer.device_id === "device-b"), false);
  assert.equal((await b.snapshot()).outgoing_pairing, null);
  console.log("PASS SIGTERM restart preserves identity and re-admits without pairing");

  // Keep A's loopback socket and ticket stable while B is offline. Restarting
  // both transports would give A a new ephemeral iroh port and make B's stored
  // ticket stale before conflict resolution could begin.
  await b.testOp({ op: "sync_stop" });
  await b.put("obj-conflict", "B concurrent");
  await a.put("obj-conflict", "A concurrent");
  assert.notDeepEqual(object(a.dir, "obj-conflict"), object(b.dir, "obj-conflict"));
  await b.testOp({ op: "sync_start" });
  await waitFor(() => {
    const left = object(a.dir, "obj-conflict");
    const right = object(b.dir, "obj-conflict");
    return left && right && JSON.stringify(left) === JSON.stringify(right)
      && vector(a.dir)["obj-conflict"] === vector(b.dir)["obj-conflict"];
  }, "offline conflict convergence", 45000);
  console.log("PASS offline concurrent conflict converges to identical revisions");

  await a.adminShutdown();
  await b.stop();
  await c.stop();
  succeeded = true;
  console.log(`PASS rust-iroh headless acceptance: ${root}`);
} finally {
  for (const endpoint of endpoints.reverse()) {
    try {
      await endpoint.stop();
    } catch (error) {
      console.error(`cleanup ${endpoint.name}: ${error.message}`);
    }
  }
  if (succeeded && !values.keep) {
    await rm(root, { recursive: true, force: true });
  } else {
    console.error(`acceptance artifacts: ${root}`);
  }
}
