#!/usr/bin/env node
// Headless acceptance harness for the P2P node-management slice (scenarios
// 14-21 of the p2p-mgmt design): `mundus-server status --node <device-id>`
// over the existing iroh sync transport, with capability negotiation,
// permission checks, correlation, deadlines and old-peer compatibility.
//
// Kept in a separate script from scripts/headless-acceptance.mjs (scenarios
// 1-13) because that file already sits at the repo's 500-line source-size
// limit; both scripts share the same conventions: isolated temp dirs,
// loopback binds, pairing driven through the shipped CLI, no real profile.
//
// Every endpoint runs with MUNDUS_AUTH_SECRET set: the mgmt_v1 capability is
// only selected when the capability negotiation is HMAC-authenticated, so an
// unauthenticated pair would correctly never negotiate management. The
// secret is a public test value, not a credential.
//
// Run: MUNDUS_SERVER_BIN=.../mundus-server.exe MUNDUS_LOCK_PERMISSIONS_DISABLED=1 \
//      node scripts/headless-acceptance-mgmt.mjs
import assert from "node:assert/strict";
import { spawn, spawnSync } from "node:child_process";
import { existsSync } from "node:fs";
import { mkdtemp, readFile, rm, writeFile, chmod } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

const root = await mkdtemp(join(tmpdir(), "mundus-mgmt-acceptance-"));
const binary = resolve(
  process.env.MUNDUS_SERVER_BIN ?? join(process.cwd(), "target", "debug", "mundus-server"),
);
assert.ok(existsSync(binary), `mundus-server binary not found: ${binary}`);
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

const object = (dir, id) => db(dir, "SELECT id FROM objects WHERE id=?", [id])[0];

function cli(args) {
  return spawnSync(binary, args, { encoding: "utf8", timeout: 40000 });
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
    this.stderrLog = "";
    this.extraEnv = {};
    endpoints.push(this);
  }
  async start() {
    this.exited = false;
    this.stderrLog = "";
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
        env: {
          ...process.env,
          MUNDUS_SPACE_ID: "headless-mgmt-acceptance",
          // Public test value: mgmt_v1 is only selected under HMAC-
          // authenticated capability negotiation.
          MUNDUS_AUTH_SECRET: "headless-mgmt-acceptance-secret",
          // Test hatch that admits the mgmt_hold fault-injection op.
          MUNDUS_MGMT_TEST_OPS: "1",
          ...this.extraEnv,
        },
        stdio: ["ignore", "pipe", "pipe"],
      },
    );
    this.child.stdout.on("data", (c) => process.stdout.write(`[${this.name}] ${c}`));
    this.child.stderr.on("data", (c) => {
      this.stderrLog += c;
      process.stderr.write(`[${this.name}] ${c}`);
    });
    this.exitPromise = new Promise((r) =>
      this.child.once("exit", (code, signal) => {
        this.exited = true;
        r({ code, signal });
      }),
    );
    await waitFor(async () => {
      try {
        this.lock = JSON.parse(await readFile(join(this.dir, "mundus-server.lock.json"), "utf8"));
        return true;
      } catch {
        return false;
      }
    }, `${this.name} lock`);
    const health = await this.request("/v1/health");
    assert.equal(health.status, 200, JSON.stringify(health.body));
    assert.equal(health.body.data.device_id, this.deviceId);
  }
  async request(path, { method, body, token, timeoutMs } = {}) {
    const lock =
      this.lock ?? JSON.parse(await readFile(join(this.dir, "mundus-server.lock.json"), "utf8"));
    this.lock = lock;
    const response = await fetch(`http://127.0.0.1:${lock.http_port}${path}`, {
      method: method ?? (body === undefined ? "GET" : "POST"),
      headers: {
        authorization: `Bearer ${token ?? lock.auth_token}`,
        "content-type": "application/json",
        connection: "close",
      },
      body: body === undefined ? undefined : JSON.stringify(body),
      signal: AbortSignal.timeout(timeoutMs ?? 15000),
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
  async pairViaCli(codeFile) {
    const result = cli(["pair", "--code-file", codeFile, "--data-dir", this.dir]);
    assert.equal(result.status, 0, `pair CLI failed: ${result.stderr}`);
  }
  async stop() {
    if (!this.child || this.exited) return;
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
  }
  async stopViaCli() {
    const result = cli(["stop", "--data-dir", this.dir]);
    assert.equal(result.status, 0, `stop CLI failed: ${result.stderr}`);
    await waitFor(() => this.exited, `${this.name} exit after CLI stop`, 15000);
  }
}

const peerTicketFile = (dir) => join(dir, "mundus-server-peer-ticket.json");

// `status --node` through the shipped CLI: exit code + parsed stdout envelope.
function nodeStatusCli(endpoint, node) {
  const result = cli(["status", "--node", node, "--data-dir", endpoint.dir]);
  let body = null;
  try {
    body = JSON.parse(result.stdout);
  } catch {
    /* leave null; assertions below report the raw output */
  }
  return { code: result.status, body, stdout: result.stdout, stderr: result.stderr };
}

const a = new Endpoint("a", "device-a"),
  b = new Endpoint("b", "device-b"),
  c = new Endpoint("c", "device-c");
let succeeded = false;
try {
  await a.start();
  await b.start();

  // ── Setup: pair A<->B through the shipped CLI, exactly like the main ──
  // ── harness; mgmt scenarios build on a real admitted iroh session. ─────
  const shown = await a.pairShow();
  const codeFile = join(root, "manager-code.txt");
  await writeFile(codeFile, shown.pairing_ticket, { mode: 0o600 });
  await chmod(codeFile, 0o600);
  await b.pairViaCli(codeFile);
  await waitFor(async () => {
    const snapshot = await a.snapshot();
    return snapshot.incoming_pairing_requests.some((peer) => peer.device_id === "device-b");
  }, "B pending on A");
  await a.pairAccept("device-b");
  await waitFor(() => existsSync(peerTicketFile(b.dir)), "pump-persisted peer ticket on B", 45000);
  await a.put("obj-mgmt-seed", "seed");
  await waitFor(() => object(b.dir, "obj-mgmt-seed"), "seed catch-up on B", 45000);
  console.log("PASS setup: A<->B paired over iroh with authenticated negotiation");

  // Device C pairs and is declined by A (scenario 16's unpaired peer).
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
  await c.stop();
  console.log("PASS setup: device C declined by A");

  // ── Scenario 14: remote status, both directions. ───────────────────────
  const ab = nodeStatusCli(a, "device-b");
  assert.equal(ab.code, 0, `A->B exit ${ab.code}: ${ab.stdout} ${ab.stderr}`);
  assert.equal(ab.body?.ok, true, ab.stdout);
  assert.equal(ab.body?.data?.ok, true, ab.stdout);
  assert.equal(ab.body?.data?.status?.device_id, "device-b", ab.stdout);
  const ba = nodeStatusCli(b, "device-a");
  assert.equal(ba.code, 0, `B->A exit ${ba.code}: ${ba.stdout} ${ba.stderr}`);
  assert.equal(ba.body?.data?.status?.device_id, "device-a", ba.stdout);
  console.log("PASS 14 mgmt status remote: A->B and B->A return the target's own status");

  // ── Scenario 16 (early: A's decline memory is time-boxed): the declined ──
  // ── peer is refused as unauthorized before any frame is sent. ──────────
  const ac = nodeStatusCli(a, "device-c");
  assert.equal(ac.code, 4, `A->C exit ${ac.code}: ${ac.stdout} ${ac.stderr}`);
  assert.match(ac.stdout, /unauthorized/, ac.stdout);
  console.log("PASS 16 unpaired/declined peer (device C) -> unauthorized, exit 4");

  // ── Scenario 15: a completely unknown node id fails closed. ─────────────
  const az = nodeStatusCli(a, "device-zzz");
  assert.equal(az.code, 4, `A->zzz exit ${az.code}: ${az.stdout} ${az.stderr}`);
  assert.equal(az.body?.ok, false, az.stdout);
  assert.match(az.stdout, /peer_offline|unauthorized/, az.stdout);
  console.log("PASS 15 unknown node id fails closed with exit 4");

  // ── Scenario 19: no third-party routing in v1 — B has no path to C. ────
  const bc = nodeStatusCli(b, "device-c");
  assert.equal(bc.code, 4, `B->C exit ${bc.code}: ${bc.stdout} ${bc.stderr}`);
  assert.match(bc.stdout, /peer_offline|unauthorized/, bc.stdout);
  console.log("PASS 19 no third-party relay: B->C fails closed (peer_offline), exit 4");

  // ── Scenario 20: concurrent both-direction requests correlate correctly. ──
  const [ra, rb] = await Promise.all([
    a.request("/v1/node/status", { body: { node: "device-b" } }),
    b.request("/v1/node/status", { body: { node: "device-a" } }),
  ]);
  assert.equal(ra.status, 200, JSON.stringify(ra.body));
  assert.equal(rb.status, 200, JSON.stringify(rb.body));
  assert.equal(ra.body.data.status.device_id, "device-b", JSON.stringify(ra.body));
  assert.equal(rb.body.data.status.device_id, "device-a", JSON.stringify(rb.body));
  assert.notEqual(ra.body.data.request_id, rb.body.data.request_id);
  console.log("PASS 20 two concurrent opposite-direction requests correlate without cross-talk");

  // ── Scenario 21: the mgmt_hold test op exceeds the deadline -> timeout. ──
  const holdStart = Date.now();
  const hold = await a.request("/v1/node/status", {
    body: { node: "device-b", op: "mgmt_hold" },
    timeoutMs: 30000,
  });
  const holdElapsed = Date.now() - holdStart;
  assert.equal(hold.status, 504, JSON.stringify(hold.body));
  assert.match(String(hold.body.error ?? ""), /timeout/, JSON.stringify(hold.body));
  assert.ok(holdElapsed >= 9000, `timeout fired too early: ${holdElapsed}ms`);
  assert.ok(holdElapsed < 25000, `timeout fired too late: ${holdElapsed}ms`);
  console.log(`PASS 21 mgmt_hold exceeds the deadline -> timeout (504) after ${holdElapsed}ms`);

  // ── Scenario 17: paired but offline target -> peer_offline within 15s. ──
  await b.stopViaCli();
  await waitFor(
    async () => {
      const snapshot = await a.snapshot();
      const peer = snapshot.peers.find((p) => p.device_id === "device-b");
      return peer && peer.status === "offline";
    },
    "A observes B offline",
    45000,
  );
  const offlineStart = Date.now();
  const offline = nodeStatusCli(a, "device-b");
  const offlineElapsed = Date.now() - offlineStart;
  assert.equal(offline.code, 4, `A->B(offline) exit ${offline.code}: ${offline.stdout}`);
  assert.match(offline.stdout, /peer_offline/, offline.stdout);
  assert.ok(offlineElapsed < 15000, `peer_offline took ${offlineElapsed}ms`);
  console.log(`PASS 17 target offline -> peer_offline, exit 4 in ${offlineElapsed}ms`);
  await b.start();
  await a.put("obj-mgmt-after-17", "after 17");
  await waitFor(() => object(b.dir, "obj-mgmt-after-17"), "B re-admitted after restart", 45000);

  // ── Scenario 18: capability mismatch via MUNDUS_DISABLE_MGMT=1 on the ──
  // ── target -> capability_missing, and the target received ZERO frames. ──
  await a.stopViaCli();
  await b.stopViaCli();
  b.extraEnv = { MUNDUS_DISABLE_MGMT: "1" };
  await a.start();
  await b.start();
  await a.put("obj-mgmt-gated", "gated");
  await waitFor(
    () => object(b.dir, "obj-mgmt-gated"),
    "gated B re-admitted (data still flows)",
    60000,
  );
  const gated = nodeStatusCli(a, "device-b");
  assert.equal(gated.code, 4, `A->B(gated) exit ${gated.code}: ${gated.stdout}`);
  assert.match(gated.stdout, /capability_missing/, gated.stdout);
  assert.ok(
    !b.stderrLog.includes("mgmt request"),
    "the mgmt-disabled target must receive zero mgmt frames",
  );
  console.log(
    "PASS 18 capability mismatch -> capability_missing, exit 4, zero mgmt frames at target",
  );
  // Restore the normal configuration for the final state.
  await a.stopViaCli();
  await b.stopViaCli();
  b.extraEnv = {};
  await a.start();
  await b.start();
  await a.put("obj-mgmt-restored", "restored");
  await waitFor(() => object(b.dir, "obj-mgmt-restored"), "B re-admitted after restore", 60000);
  const restored = nodeStatusCli(a, "device-b");
  assert.equal(restored.code, 0, `A->B(restored) exit ${restored.code}: ${restored.stdout}`);
  console.log("PASS 18 restore: mgmt works again without the gate");

  await a.stopViaCli();
  await b.stopViaCli();
  succeeded = true;
  console.log(`PASS mundus-server mgmt headless acceptance: ${root}`);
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
