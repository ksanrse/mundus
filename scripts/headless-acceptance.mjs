#!/usr/bin/env node
// Headless acceptance harness for the mundus-server binary (iroh, loopback).
//
// Everything runs on isolated temp dirs with loopback binds; no real Desktop
// profile, no personal data, no off-loopback listener. Pairing is driven
// through the shipped CLI (`pair --code-file`, mode-0600 file) exactly like
// production, and the server's background pump — not any test poll — must
// persist the peer ticket. What this proves: loopback lifecycle, control
// auth, CLI status/stop/pair, single-writer and Desktop-dir refusal, pairing
// consent, pump persistence, automatic re-admission after client restart,
// and automatic reconnect after server restart (persisted sync port keeps
// the iroh endpoint address stable so stored tickets remain valid).
// What it does NOT prove: real Mac<->Linux/WAN/relay reconnect (left to the
// parent review).
import assert from "node:assert/strict";

import { assertUnofficialBinary, readServerLock } from "../connectors/lib/data-guard.mjs";
import { spawn, spawnSync } from "node:child_process";
import { existsSync, readdirSync } from "node:fs";
import { mkdtemp, mkdir, readFile, rm, writeFile, chmod } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

const root = await mkdtemp(join(tmpdir(), "mundus-server-acceptance-"));
const binary = resolve(
  process.env.MUNDUS_SERVER_BIN ?? join(process.cwd(), "target", "debug", "mundus-server"),
);
assert.ok(
  existsSync(binary),
  `mundus-server binary not found: ${binary}; build with cargo build -p mundus-server`,
);
assertUnofficialBinary(binary);
const endpoints = [];
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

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

// Read-only SQL against an endpoint's ark.db (no HTTP to that endpoint).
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

const object = (dir, id) =>
  db(
    dir,
    "SELECT id,type_id,type_version,title,content_json,props_json,created_at,updated_at,deleted_at FROM objects WHERE id=?",
    [id],
  )[0];

function vector(dir) {
  const row = db(dir, "SELECT value FROM sync_kv WHERE key=?", ["lan_sync.version_vector"])[0];
  return row ? JSON.parse(row.value) : {};
}

function cli(args) {
  return spawnSync(binary, args, { encoding: "utf8", timeout: 30000 });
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
        "--data-dir",
        this.dir,
        "--bind",
        "loopback",
        "--device-id",
        this.deviceId,
        "--device-name",
        this.name,
        "--test-ops",
        "--log-level",
        "info",
      ],
      {
        env: { ...process.env, MUNDUS_SPACE_ID: "headless-acceptance" },
        stdio: ["ignore", "pipe", "pipe"],
      },
    );
    this.child.stdout.on("data", (c) => process.stdout.write(`[${this.name}] ${c}`));
    this.child.stderr.on("data", (c) => process.stderr.write(`[${this.name}] ${c}`));
    this.exitPromise = new Promise((r) =>
      this.child.once("exit", (code, signal) => {
        this.exited = true;
        r({ code, signal });
      }),
    );
    await waitFor(async () => {
      try {
        this.lock = readServerLock(this.dir);
        return true;
      } catch {
        return false;
      }
    }, `${this.name} lock`);
    const health = await this.request("/v1/health");
    assert.equal(health.status, 200, JSON.stringify(health.body));
    assert.equal(health.body.data.device_id, this.deviceId);
    assert.equal(health.body.data.transport, "iroh");
    assert.ok(this.lock.transport_public_key, "lock must expose the stable transport key");
  }
  async request(path, { method, body, token } = {}) {
    const lock = this.lock ?? readServerLock(this.dir);
    this.lock = lock;
    const response = await fetch(`http://127.0.0.1:${lock.http_port}${path}`, {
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
  // Production pairing path: the Manager's code travels in a mode-0600 file
  // and the CLI exits right after initiating; the pump must finish the job.
  async pairViaCli(codeFile) {
    const result = cli(["pair", "--code-file", codeFile, "--data-dir", this.dir]);
    assert.equal(result.status, 0, `pair CLI failed: ${result.stderr}`);
    assert.match(result.stdout, /pairing initiated/);
  }
  async stop() {
    if (!this.child || this.exited) return;
    // Windows has no SIGTERM delivery for console processes — Node's
    // child.kill("SIGTERM") calls TerminateProcess, which the server cannot
    // handle gracefully (exit code null, signal SIGTERM). Use the CLI stop
    // command there; it asks the control API to shut down cleanly. Unix
    // delivers SIGTERM to the tokio signal handler as expected.
    if (process.platform === "win32") {
      await this.stopViaCli();
      return;
    }
    const exited = this.exitPromise;
    this.child.kill("SIGTERM");
    const result = await Promise.race([exited, sleep(15000).then(() => null)]);
    if (!result) {
      this.child.kill("SIGKILL");
      await exited;
      throw new Error(`${this.name} did not exit after SIGTERM`);
    }
    assert.equal(result.code, 0, `${this.name} exit ${JSON.stringify(result)}`);
    await waitFor(
      () => !existsSync(join(this.dir, "mundus-server.lock.json")),
      `${this.name} lock removal`,
    );
  }
  async stopViaCli() {
    const result = cli(["stop", "--data-dir", this.dir]);
    assert.equal(result.status, 0, `stop CLI failed: ${result.stderr}`);
    await waitFor(() => this.exited, `${this.name} exit after CLI stop`, 15000);
  }
}

const peerTicketFile = (dir) => join(dir, "mundus-server-peer-ticket.json");

async function noPairingState(dir, otherDevice) {
  for (const key of ["sync.peer_transport_keys", "sync.peer_transport_kinds"]) {
    const row = db(dir, "SELECT value FROM sync_kv WHERE key=?", [key])[0];
    const map = row ? JSON.parse(row.value) : {};
    assert.equal(map[otherDevice], undefined, `${key} retained ${otherDevice}`);
  }
  assert.equal(
    db(dir, "SELECT device_id FROM device_registry_projection WHERE device_id=?", [otherDevice])
      .length,
    0,
  );
  assert.equal(existsSync(peerTicketFile(dir)), false);
}

const a = new Endpoint("a", "device-a"),
  b = new Endpoint("b", "device-b"),
  c = new Endpoint("c", "device-c");
let succeeded = false;
try {
  await a.start();
  await b.start();

  // Control auth: wrong bearer token is refused.
  const unauthenticated = await a.request("/v1/health", { token: "wrong" });
  assert.equal(unauthenticated.status, 401);
  console.log("PASS authenticated loopback control");

  // CLI status: full summary on a running server, exit 3 when not running.
  const status = cli(["status", "--data-dir", a.dir]);
  assert.equal(status.status, 0, status.stderr);
  const summary = JSON.parse(status.stdout);
  assert.equal(summary.status, "running");
  assert.equal(summary.sync.running, true);
  assert.equal(summary.sync.transport, "iroh");
  assert.ok(Array.isArray(summary.sync.peers));
  assert.equal(cli(["status", "--data-dir", join(root, "empty")]).status, 3);
  console.log("PASS CLI status summary and not-running exit code");

  // Single writer: a second instance on the same data dir refuses to start.
  const second = spawnSync(binary, ["--data-dir", a.dir, "--bind", "loopback"], {
    encoding: "utf8",
    timeout: 30000,
  });
  assert.notEqual(second.status, 0, "second instance must not start");
  assert.match(second.stderr, /singleton/i);
  console.log("PASS single-writer refusal on a busy data dir");

  // Desktop profile refusal: a dir holding engine.lock.json is never opened.
  const deskDir = join(root, "desk");
  await mkdir(deskDir, { recursive: true });
  const deskLock = join(deskDir, "engine.lock.json");
  await writeFile(deskLock, '{"official_build":true}', { mode: 0o600 });
  const official = spawnSync(binary, ["--data-dir", deskDir], { encoding: "utf8", timeout: 30000 });
  assert.match(official.stderr, /official_build/);
  assert.deepEqual(readdirSync(deskDir), ["engine.lock.json"], "nothing is created there");
  await writeFile(deskLock, '{"official_build":false}');
  const desk = spawnSync(binary, ["--data-dir", deskDir], { encoding: "utf8", timeout: 30000 });
  assert.notEqual(desk.status, 0, "desktop dir must be refused");
  assert.match(desk.stderr, /refusing to open/);
  console.log("PASS Desktop data dir refusal");

  // Pairing through the shipped CLI: A shows its code (Manager role), B
  // consumes it from a mode-0600 file, the CLI exits, A confirms.
  const shown = await a.pairShow();
  const envelope = JSON.parse(shown.pairing_ticket);
  assert.equal(envelope.v, 1);
  assert.equal(envelope.transport, "iroh");
  const codeFile = join(root, "manager-code.txt");
  await writeFile(codeFile, shown.pairing_ticket, { mode: 0o600 });
  await chmod(codeFile, 0o600);
  await b.pairViaCli(codeFile);
  await waitFor(async () => {
    const snapshot = await a.snapshot();
    return snapshot.incoming_pairing_requests.some((peer) => peer.device_id === "device-b");
  }, "B pending on A");
  await a.testOp({ op: "seed", id: "obj-a-seed", title: "A seed" });
  await sleep(300);
  assert.equal(object(b.dir, "obj-a-seed"), undefined);
  console.log("PASS unknown peer is pending and data is blocked");

  // The Manager confirms. From here on the test NEVER polls B's HTTP: the
  // background pump alone must persist B's peer ticket.
  await a.pairAccept("device-b");
  await waitFor(() => existsSync(peerTicketFile(b.dir)), "pump-persisted peer ticket on B", 45000);
  await waitFor(() => object(b.dir, "obj-a-seed"), "seed catch-up on B");
  assert.equal(
    db(b.dir, "SELECT id FROM usage_sessions WHERE id=?", ["obj-a-seed-session"]).length,
    1,
  );
  await b.put("obj-b-live", "From B");
  await waitFor(() => object(a.dir, "obj-b-live"), "live B to A change");
  console.log("PASS CLI pairing, pump persistence without polls, Mundus Core/usage replication");

  // Restart B: the stored ticket must re-admit it automatically, with no new
  // pairing and no CLI involvement.
  const beforeRestart = b.lock;
  await b.stopViaCli();
  await a.put("obj-a-offline", "Written while B down");
  await b.start();
  assert.equal(b.lock.device_id, beforeRestart.device_id);
  assert.equal(b.lock.transport_public_key, beforeRestart.transport_public_key);
  await waitFor(() => object(b.dir, "obj-a-offline"), "offline catch-up after B restart", 45000);
  await a.put("obj-a-after-restart", "After restart");
  await waitFor(
    () => object(b.dir, "obj-a-after-restart"),
    "automatic re-admission after restart",
    45000,
  );
  assert.equal((await b.snapshot()).outgoing_pairing, null);
  assert.equal(
    (await a.snapshot()).incoming_pairing_requests.some((p) => p.device_id === "device-b"),
    false,
  );
  console.log("PASS restart re-admits via stored ticket without re-pairing");

  // Server-side restart: A (the always-on node) goes down and comes back.
  // B's dial loop must reconnect automatically — no re-pairing, no CLI —
  // because A reuses its persisted sync port and iroh identity, so the
  // ticket B stored still points at a live address. Data written while A
  // was down converges both ways after reconnect.
  const aTransportKeyBefore = a.lock.transport_public_key;
  const aSyncPortBefore = parseInt(
    await readFile(join(a.dir, "mundus-server-sync-port.txt"), "utf8"),
    10,
  );
  await a.stopViaCli();
  await b.put("obj-b-while-a-down", "Written while A down");
  await a.start();
  assert.equal(a.lock.transport_public_key, aTransportKeyBefore);
  const aSyncPortAfter = parseInt(
    await readFile(join(a.dir, "mundus-server-sync-port.txt"), "utf8"),
    10,
  );
  assert.equal(aSyncPortAfter, aSyncPortBefore, "sync port must persist across restarts");
  await waitFor(
    () => object(a.dir, "obj-b-while-a-down"),
    "B's offline write reaches A after server restart",
    45000,
  );
  await a.put("obj-a-after-server-restart", "Written after A restart");
  await waitFor(
    () => object(b.dir, "obj-a-after-server-restart"),
    "A's new write reaches B after server restart reconnect",
    45000,
  );
  assert.equal(
    (await a.snapshot()).incoming_pairing_requests.some((p) => p.device_id === "device-b"),
    false,
    "no re-pairing prompt after server restart",
  );
  assert.equal((await b.snapshot()).outgoing_pairing, null);
  console.log("PASS server restart: clients reconnect via persisted port without re-pairing");

  // Decline flow: C pairs via CLI, A declines; no state persists anywhere and
  // C's pump records the decline (visible via health last_error).
  await c.start();
  await c.pairViaCli(codeFile);
  await waitFor(async () => {
    const snapshot = await a.snapshot();
    return snapshot.incoming_pairing_requests.some((peer) => peer.device_id === "device-c");
  }, "C pending on A");
  await a.pairDecline("device-c");
  await waitFor(
    async () => {
      const health = await c.request("/v1/health");
      return String(health.body.data.last_error ?? "").includes("declined");
    },
    "C pump observes the decline",
    45000,
  );
  await noPairingState(a.dir, "device-c");
  await noPairingState(c.dir, "device-a");
  console.log("PASS decline persists no pairing state; pump records last_error");

  // Tear C down here: the stale-lock scenario below restarts it from a clean
  // slate. A still-running C would make the duplicate start refuse on the
  // singleton, leave the original server holding the lock, and `status`
  // would correctly report running (exit 0) instead of not-running (exit 3).
  await c.stop();

  // Offline conflict convergence (test ops only, loopback). Full row
  // equality AND version-vector equality — title alone must not pass.
  await b.testOp({ op: "sync_stop" });
  await b.put("obj-conflict", "B concurrent");
  await a.put("obj-conflict", "A concurrent");
  assert.notDeepEqual(object(a.dir, "obj-conflict"), object(b.dir, "obj-conflict"));
  await b.testOp({ op: "sync_start" });
  await waitFor(
    () => {
      const left = object(a.dir, "obj-conflict");
      const right = object(b.dir, "obj-conflict");
      const leftVector = vector(a.dir)["obj-conflict"];
      const rightVector = vector(b.dir)["obj-conflict"];
      return (
        left &&
        right &&
        JSON.stringify(left) === JSON.stringify(right) &&
        leftVector !== undefined &&
        rightVector !== undefined &&
        JSON.stringify(leftVector) === JSON.stringify(rightVector)
      );
    },
    "offline conflict convergence",
    45000,
  );
  console.log(
    "PASS offline concurrent conflict converges to identical revisions and version vectors",
  );

  // /v1/rpc applies the same method allowlist as path routes.
  const rpcWrongMethod = await a.request("/v1/rpc", {
    method: "POST",
    body: { operation: "health" },
  });
  assert.equal(rpcWrongMethod.status, 405, JSON.stringify(rpcWrongMethod.body));
  console.log("PASS /v1/rpc enforces the method allowlist");

  // Stale lock after SIGKILL: clients report not-running (exit 3) and heal
  // the confirmed-stale lock without touching a live server's file.
  await c.start();
  c.child.kill("SIGKILL");
  await c.exitPromise;
  assert.ok(existsSync(join(c.dir, "mundus-server.lock.json")), "SIGKILL leaves the lock");
  const staleStatus = cli(["status", "--data-dir", c.dir]);
  assert.equal(staleStatus.status, 3, staleStatus.stderr);
  assert.match(staleStatus.stdout, /not running/);
  assert.equal(
    existsSync(join(c.dir, "mundus-server.lock.json")),
    false,
    "status heals the stale lock",
  );
  await c.start();
  c.child.kill("SIGKILL");
  await c.exitPromise;
  const staleStop = cli(["stop", "--data-dir", c.dir]);
  assert.equal(staleStop.status, 3, staleStop.stderr);
  assert.equal(
    existsSync(join(c.dir, "mundus-server.lock.json")),
    false,
    "stop heals the stale lock",
  );
  await c.start();
  c.child.kill("SIGKILL");
  await c.exitPromise;
  const stalePair = cli(["pair", "--code-file", codeFile, "--data-dir", c.dir]);
  assert.equal(stalePair.status, 3, stalePair.stderr);
  console.log("PASS stale lock after SIGKILL reports not-running and is healed");

  await a.stopViaCli();
  await b.stop();
  succeeded = true;
  console.log(`PASS mundus-server headless acceptance: ${root}`);
} finally {
  for (const endpoint of endpoints.reverse()) {
    try {
      await endpoint.stop();
    } catch (error) {
      console.error(`cleanup ${endpoint.name}: ${error.message}`);
    }
  }
  if (succeeded) {
    await rm(root, { recursive: true, force: true });
  } else {
    console.error(`acceptance artifacts: ${root}`);
  }
}
