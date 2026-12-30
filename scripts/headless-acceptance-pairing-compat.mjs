#!/usr/bin/env node
// Headless acceptance for pairing-derived negotiation authentication across
// the upgrade boundary (kept separate from scripts/headless-acceptance-mgmt.mjs
// because that file sits near the repo's 500-line source-size limit).
//
// Scenarios, all with NO MUNDUS_AUTH_SECRET anywhere unless stated:
//   1. Two PRE-CHANGE (base) binaries pair and sync without a secret;
//      `status --node` fails closed (capability_missing) — base behavior.
//   2. Upgrading ONE side in place (same data dir, same keys) keeps sync
//      re-admission working; mgmt stays fail-closed while one side is old.
//   3. Upgrading BOTH sides in place makes `status --node` work in both
//      directions with no secret and NO re-pairing — the persisted pairing
//      bindings created by the base build are the trust material.
//   4. A legacy secret added after pairing on ONE side only (mismatched)
//      still does not break re-admission or mgmt.
//
// Run: MUNDUS_SERVER_BIN=.../mundus-server.exe \
//      MUNDUS_SERVER_BASE_BIN=.../mundus-server-base.exe \
//      MUNDUS_LOCK_PERMISSIONS_DISABLED=1 node scripts/headless-acceptance-pairing-compat.mjs
import assert from "node:assert/strict";

import { assertUnofficialBinary } from "../connectors/lib/data-guard.mjs";
import { spawn, spawnSync } from "node:child_process";
import { existsSync } from "node:fs";
import { mkdtemp, readFile, rm, writeFile, chmod } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

const root = await mkdtemp(join(tmpdir(), "mundus-pairing-compat-"));
const binary = resolve(
  process.env.MUNDUS_SERVER_BIN ?? join(process.cwd(), "target", "debug", "mundus-server"),
);
const baseBinary = resolve(
  process.env.MUNDUS_SERVER_BASE_BIN ??
    join(process.cwd(), "target", "base-bin", "mundus-server-base.exe"),
);
assert.ok(existsSync(binary), `mundus-server binary not found: ${binary}`);
assert.ok(existsSync(baseBinary), `base mundus-server binary not found: ${baseBinary}`);
assertUnofficialBinary(binary);
assertUnofficialBinary(baseBinary);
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

function cli(args, bin) {
  return spawnSync(bin, args, { encoding: "utf8", timeout: 40000 });
}

class Endpoint {
  constructor(name, deviceId, bin) {
    this.name = name;
    this.deviceId = deviceId;
    this.bin = bin;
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
    const env = {
      ...process.env,
      MUNDUS_SPACE_ID: "headless-pairing-compat",
      ...this.extraEnv,
    };
    if (!this.extraEnv.MUNDUS_AUTH_SECRET) delete env.MUNDUS_AUTH_SECRET;
    this.child = spawn(
      this.bin,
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
      { env, stdio: ["ignore", "pipe", "pipe"] },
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
  pairAccept(deviceId) {
    return this.ok("/v1/sync/pair/accept", { body: { device_id: deviceId } });
  }
  testOp(body) {
    return this.ok("/v1/test/ops", { body });
  }
  put(id, title) {
    return this.testOp({ op: "put", id, title });
  }
  async pairViaCli(codeFile) {
    const result = cli(["pair", "--code-file", codeFile, "--data-dir", this.dir], this.bin);
    assert.equal(result.status, 0, `pair CLI failed: ${result.stderr}`);
  }
  async stop() {
    if (!this.child || this.exited) return;
    await this.stopViaCli();
  }
  async stopViaCli() {
    const result = cli(["stop", "--data-dir", this.dir], this.bin);
    assert.equal(result.status, 0, `stop CLI failed: ${result.stderr}`);
    await waitFor(() => this.exited, `${this.name} exit after CLI stop`, 15000);
  }
}

const peerTicketFile = (dir) => join(dir, "mundus-server-peer-ticket.json");

function nodeStatusCli(endpoint, node) {
  const result = cli(["status", "--node", node, "--data-dir", endpoint.dir], endpoint.bin);
  let body = null;
  try {
    body = JSON.parse(result.stdout);
  } catch {
    /* assertions below report the raw output */
  }
  return { code: result.status, body, stdout: result.stdout, stderr: result.stderr };
}

const d = new Endpoint("d", "device-d", baseBinary);
const e = new Endpoint("e", "device-e", baseBinary);
let succeeded = false;
try {
  // ── Scenario 1: base pair syncs with no secret; mgmt fails closed. ──────
  await d.start();
  await e.start();
  const shown = await d.ok("/v1/sync/pair/show", { body: {} });
  const codeFile = join(root, "base-code.txt");
  await writeFile(codeFile, shown.pairing_ticket, { mode: 0o600 });
  await chmod(codeFile, 0o600);
  await e.pairViaCli(codeFile);
  await waitFor(async () => {
    const snapshot = await d.snapshot();
    return snapshot.incoming_pairing_requests.some((peer) => peer.device_id === "device-e");
  }, "E pending on D");
  await d.pairAccept("device-e");
  await waitFor(() => existsSync(peerTicketFile(e.dir)), "base pair ticket on E", 45000);
  await d.put("obj-compat-seed", "seed");
  await waitFor(() => object(e.dir, "obj-compat-seed"), "base sync without secret", 45000);
  const baseStatus = nodeStatusCli(d, "device-e");
  assert.equal(baseStatus.code, 4, `base D->E exit ${baseStatus.code}: ${baseStatus.stdout}`);
  assert.match(baseStatus.stdout, /capability_missing/, baseStatus.stdout);
  console.log("PASS 1 base pair syncs with no secret; mgmt fails closed (capability_missing)");

  // ── Scenario 2: one-sided upgrade keeps sync; mgmt fail-closed. ─────────
  await e.stopViaCli();
  e.bin = binary;
  await e.start();
  await d.put("obj-compat-half", "half upgraded");
  await waitFor(() => object(e.dir, "obj-compat-half"), "sync after one-sided upgrade", 60000);
  const halfDe = nodeStatusCli(d, "device-e");
  assert.equal(halfDe.code, 4, `half D->E exit ${halfDe.code}: ${halfDe.stdout}`);
  const halfEd = nodeStatusCli(e, "device-d");
  assert.equal(halfEd.code, 4, `half E->D exit ${halfEd.code}: ${halfEd.stdout}`);
  console.log("PASS 2 one-sided upgrade keeps sync; mgmt fail-closed both ways (exit 4)");

  // ── Scenario 3: both upgraded in place -> mgmt both ways, no re-pairing. ─
  await d.stopViaCli();
  d.bin = binary;
  await d.start();
  await d.put("obj-compat-full", "fully upgraded");
  await waitFor(() => object(e.dir, "obj-compat-full"), "sync after both upgraded", 60000);
  await waitFor(
    async () => {
      const snapshot = await d.snapshot();
      const peer = snapshot.peers.find((p) => p.device_id === "device-e");
      return peer && peer.status === "online";
    },
    "D sees E online after both upgraded",
    60000,
  );
  const fullDe = nodeStatusCli(d, "device-e");
  assert.equal(fullDe.code, 0, `upgraded D->E exit ${fullDe.code}: ${fullDe.stdout}`);
  assert.equal(fullDe.body?.data?.status?.device_id, "device-e", fullDe.stdout);
  const fullEd = nodeStatusCli(e, "device-d");
  assert.equal(fullEd.code, 0, `upgraded E->D exit ${fullEd.code}: ${fullEd.stdout}`);
  assert.equal(fullEd.body?.data?.status?.device_id, "device-d", fullEd.stdout);
  console.log(
    "PASS 3 both sides upgraded in place: mgmt works both ways, no secret, no re-pairing",
  );

  // ── Scenario 4: one-sided late secret must not break re-admission/mgmt. ─
  await d.stopViaCli();
  await e.stopViaCli();
  d.extraEnv = { MUNDUS_AUTH_SECRET: "late-secret-d" };
  await d.start();
  await e.start();
  await d.put("obj-compat-late-secret", "late secret");
  await waitFor(
    () => object(e.dir, "obj-compat-late-secret"),
    "re-admission with a one-sided late secret",
    60000,
  );
  const lateDe = nodeStatusCli(d, "device-e");
  assert.equal(lateDe.code, 0, `late-secret D->E exit ${lateDe.code}: ${lateDe.stdout}`);
  const lateEd = nodeStatusCli(e, "device-d");
  assert.equal(lateEd.code, 0, `late-secret E->D exit ${lateEd.code}: ${lateEd.stdout}`);
  console.log("PASS 4 one-sided late secret keeps re-admission and mgmt working");

  await d.stopViaCli();
  await e.stopViaCli();
  succeeded = true;
  console.log(`PASS mundus-server pairing-auth compat acceptance: ${root}`);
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
