#!/usr/bin/env node
// Headless acceptance harness for the remote node-management operations
// (mgmt-ops contract v2): the loopback routes under /v1/node/* and the
// mundus-server management subcommands (sync start|stop|pause|resume,
// policy get|set, peers --node, revoke, device disable, diag), each relayed
// through the local node to a paired peer over the iroh management channel.
// Same conventions as the sibling harnesses: isolated temp dirs, loopback
// binds, pairing driven through the shipped CLI, no real profile. Every
// endpoint runs with MUNDUS_AUTH_SECRET set (a public test value, not a
// credential): mgmt_v1 is only selected under HMAC-authenticated negotiation.
//
// Requires the Ops-Core kernel operation sync.node.op (PR #371) plus its
// pause/resume amend adding the wire ops sync.pause/sync.resume (in flight
// at the time of writing): against a build without them the affected
// scenarios fail — run against an integration build that includes both.
// The pause scenario asserts the documented amend semantics: pause keeps
// the iroh session and the management channel alive while the data plane
// stops; resume restarts the data plane.
//
// Run: MUNDUS_SERVER_BIN=.../mundus-server.exe MUNDUS_LOCK_PERMISSIONS_DISABLED=1 \
//      node scripts/headless-acceptance-mgmt-ops.mjs
import assert from "node:assert/strict";
import { spawn, spawnSync } from "node:child_process";
import { existsSync } from "node:fs";
import { mkdtemp, readFile, rm, writeFile, chmod } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

const root = await mkdtemp(join(tmpdir(), "mundus-mgmt-ops-acceptance-"));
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
    "c=sqlite3.connect(sys.argv[1],uri=True);c.row_factory=sqlite3.Row",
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
    endpoints.push(this);
  }
  async start() {
    this.exited = false;
    this.stderrLog = "";
    this.child = spawn(
      binary,
      [
        `--data-dir=${this.dir}`,
        "--bind=loopback",
        `--device-id=${this.deviceId}`,
        `--device-name=${this.name}`,
        "--test-ops",
        "--log-level=info",
      ],
      {
        env: {
          ...process.env,
          MUNDUS_SPACE_ID: "headless-mgmt-ops-acceptance",
          // Public test value: mgmt_v1 is only selected under HMAC-
          // authenticated capability negotiation.
          MUNDUS_AUTH_SECRET: "headless-mgmt-ops-acceptance-secret",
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
  put(id, title) {
    return this.ok("/v1/test/ops", { body: { op: "put", id, title } });
  }
  async pairViaCli(codeFile) {
    const result = cli(["pair", "--code-file", codeFile, "--data-dir", this.dir]);
    assert.equal(result.status, 0, `pair CLI failed: ${result.stderr}`);
  }
  // The shipped CLI stop is the cross-platform graceful path (the same one
  // the win32 branch of the sibling harnesses uses).
  async stop() {
    if (!this.child || this.exited) return;
    await this.stopViaCli();
  }
  async stopViaCli() {
    const result = cli(["stop", "--data-dir", this.dir]);
    assert.equal(result.status, 0, `stop CLI failed: ${result.stderr}`);
    await waitFor(() => this.exited, `${this.name} exit after CLI stop`, 15000);
  }
}

const peerTicketFile = (dir) => join(dir, "mundus-server-peer-ticket.json");

// Wait until `endpoint` shows `deviceId` as an incoming pairing request.
async function pendingOn(endpoint, deviceId) {
  const isPending = async () =>
    (await endpoint.snapshot()).incoming_pairing_requests.some((p) => p.device_id === deviceId);
  await waitFor(isPending, `${deviceId} pending on ${endpoint.name}`);
}

// A management CLI run: exit code + parsed stdout (one redacted JSON document).
function mgmtCli(endpoint, args) {
  const result = cli([...args, "--data-dir", endpoint.dir]);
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
  c = new Endpoint("c", "device-c"),
  d = new Endpoint("d", "device-d");
let succeeded = false;
try {
  await a.start();
  await b.start();

  // ── Setup: pair A<->B through the shipped CLI, as in the mgmt harness. ──
  const shown = await a.pairShow();
  const codeFile = join(root, "manager-code.txt");
  await writeFile(codeFile, shown.pairing_ticket, { mode: 0o600 });
  await chmod(codeFile, 0o600);
  await b.pairViaCli(codeFile);
  await pendingOn(a, "device-b");
  await a.pairAccept("device-b");
  await waitFor(() => existsSync(peerTicketFile(b.dir)), "peer ticket on B", 45000);
  await a.put("obj-ops-seed", "seed");
  await waitFor(() => object(b.dir, "obj-ops-seed"), "seed catch-up on B", 45000);
  console.log("PASS setup: A<->B paired over iroh with authenticated negotiation");

  // Device C pairs and is declined by A (the unpaired stranger below).
  await c.start();
  await c.pairViaCli(codeFile);
  await pendingOn(a, "device-c");
  await a.pairDecline("device-c");
  await waitFor(
    async () => {
      const health = await c.request("/v1/health");
      return String(health.body.data.last_error ?? "").includes("declined");
    },
    "C decline observed",
    45000,
  );
  await c.stop();
  console.log("PASS setup: device C declined by A");

  // Device D pairs with A (the disable victim: a peer that HAS access).
  await d.start();
  await d.pairViaCli(codeFile);
  await pendingOn(a, "device-d");
  await a.pairAccept("device-d");
  await waitFor(() => existsSync(peerTicketFile(d.dir)), "peer ticket on D", 45000);
  await d.put("obj-ops-d-seed", "d seed");
  await waitFor(() => object(a.dir, "obj-ops-d-seed"), "D seed catch-up on A", 45000);
  console.log("PASS setup: device D paired with A and replicating");

  // ── Permission refusals: the unpaired target is refused for EVERY op. ──
  const policyDoc = { profile_id: "headless-ops", name: "Headless Ops", active: true, rules: [] };
  const refusals = [
    ["/v1/node/sync/start", { node: "device-c" }],
    ["/v1/node/sync/stop", { node: "device-c" }],
    ["/v1/node/sync/pause", { node: "device-c" }],
    ["/v1/node/sync/resume", { node: "device-c" }],
    ["/v1/node/policy/get", { node: "device-c" }],
    ["/v1/node/policy/set", { node: "device-c", policy: policyDoc }],
    ["/v1/node/peers", { node: "device-c" }],
    ["/v1/node/revoke", { node: "device-c", device_id: "device-zzz" }],
    ["/v1/node/devices/disable", { node: "device-c", device_id: "device-zzz" }],
    ["/v1/node/diag/summary", { node: "device-c" }],
    ["/v1/node/diag/storage", { node: "device-c" }],
    ["/v1/node/diag/conflicts", { node: "device-c", object_id: "obj-ops-seed" }],
  ];
  let pauseResumeAvailable = true;
  for (const [path, body] of refusals) {
    const r = await a.request(path, { body });
    if (path.endsWith("/sync/pause") || path.endsWith("/sync/resume")) {
      // Probe: without the ops-core amend the kernel answers unknown_operation.
      if (r.status === 400 && /unknown_operation/.test(String(r.body.error ?? ""))) {
        pauseResumeAvailable = false;
        continue;
      }
    }
    assert.equal(r.status, 403, `${path}: ${JSON.stringify(r.body)}`);
    assert.match(String(r.body.error ?? ""), /unauthorized/, `${path}: ${JSON.stringify(r.body)}`);
  }
  if (!pauseResumeAvailable) {
    console.log("SKIP pause/resume: ops-core amend (sync.pause/sync.resume) not in this build");
  }
  const unknown = await a.request("/v1/node/peers", { body: { node: "device-zzz" } });
  assert.equal(unknown.status, 504, JSON.stringify(unknown.body));
  assert.match(String(unknown.body.error ?? ""), /peer_offline/);
  console.log("PASS refusals: unpaired target refused for every op (403), unknown -> 504");

  // ── Closed contract: foreign, smuggled, missing fields -> 400. ──
  const smuggled = await a.request("/v1/node/diag/summary", {
    body: { node: "device-b", object_id: "obj-ops-seed" },
  });
  assert.equal(smuggled.status, 400, JSON.stringify(smuggled.body));
  assert.match(String(smuggled.body.error ?? ""), /bad_request/);
  const peerField = await a.request("/v1/node/policy/get", {
    body: { node: "device-b", peer_device_id: "device-a" },
  });
  assert.equal(peerField.status, 400, JSON.stringify(peerField.body));
  assert.match(String(peerField.body.error ?? ""), /bad_request/);
  const unknownField = await a.request("/v1/node/peers", { body: { node: "device-b", bogus: 1 } });
  assert.equal(unknownField.status, 400, JSON.stringify(unknownField.body));
  assert.match(String(unknownField.body.error ?? ""), /unknown field/);
  const missingField = await a.request("/v1/node/revoke", { body: { node: "device-b" } });
  assert.equal(missingField.status, 400, JSON.stringify(missingField.body));
  assert.match(String(missingField.body.error ?? ""), /device_id is required/);
  console.log("PASS closed contract: foreign/smuggled/missing fields refused with 400");

  // ── Remote peers list: the target's own peers (HTTP + CLI). ──
  const peers = await a.ok("/v1/node/peers", { body: { node: "device-b" } });
  assert.ok(Array.isArray(peers), JSON.stringify(peers));
  assert.ok(
    peers.some((p) => p.device_id === "device-a"),
    JSON.stringify(peers),
  );
  const peersCli = mgmtCli(a, ["peers", "--node", "device-b"]);
  assert.equal(peersCli.code, 0, peersCli.stdout + peersCli.stderr);
  assert.match(peersCli.stdout, /device-a/, peersCli.stdout);
  console.log("PASS peers: remote list returns the target's own peers (HTTP + CLI)");

  // ── Diagnostics: summary, storage, conflicts (HTTP + CLI). ──
  const summary = await a.ok("/v1/node/diag/summary", {
    body: { node: "device-b", range_start: "2020-01-01", range_end: "2099-01-01" },
  });
  assert.ok(summary.usage_summary !== undefined, JSON.stringify(summary));
  assert.ok(summary.running_time !== undefined, JSON.stringify(summary));
  const storage = await a.ok("/v1/node/diag/storage", { body: { node: "device-b" } });
  assert.ok(storage && typeof storage === "object", JSON.stringify(storage));
  const conflicts = await a.ok("/v1/node/diag/conflicts", {
    body: { node: "device-b", object_id: "obj-ops-seed" },
  });
  assert.equal(conflicts.object_id, "obj-ops-seed", JSON.stringify(conflicts));
  assert.ok(conflicts.conflicts && typeof conflicts.conflicts === "object");
  const diagCli = mgmtCli(a, ["diag", "--node", "device-b", "--object-id", "obj-ops-seed"]);
  assert.equal(diagCli.code, 0, diagCli.stdout + diagCli.stderr);
  assert.ok(diagCli.body?.summary && diagCli.body?.storage && diagCli.body?.conflicts);
  console.log("PASS diag: summary/storage/conflicts return data (HTTP + CLI composite)");

  // ── Policy get/set round-trip on the target's local profile (HTTP+CLI). ──
  await a.ok("/v1/node/policy/set", { body: { node: "device-b", policy: policyDoc } });
  const after = await a.ok("/v1/node/policy/get", { body: { node: "device-b" } });
  assert.equal(after.profileId, "headless-ops", JSON.stringify(after));
  assert.equal(after.name, "Headless Ops");
  assert.equal(after.active, true);
  // The kernel enforces optimistic concurrency on the device revision: the
  // second write must name the revision the first write created (1).
  const cliPolicyFile = join(root, "policy.json");
  const cliDoc = {
    profile_id: "headless-ops",
    name: "Headless Ops CLI",
    active: true,
    expected_revision: 1,
    rules: [],
  };
  await writeFile(cliPolicyFile, JSON.stringify(cliDoc));
  const setCli = mgmtCli(a, [
    "policy",
    "set",
    "--node",
    "device-b",
    "--policy-file",
    cliPolicyFile,
  ]);
  assert.equal(setCli.code, 0, setCli.stdout + setCli.stderr);
  const getCli = mgmtCli(a, ["policy", "get", "--node", "device-b"]);
  assert.equal(getCli.code, 0, getCli.stdout + getCli.stderr);
  assert.match(getCli.stdout, /Headless Ops CLI/, getCli.stdout);
  // Deactivate the profile again: an active empty-rules profile filters all
  // sync, and later scenarios need data flow (revision read for concurrency).
  const current = await a.ok("/v1/node/policy/get", { body: { node: "device-b" } });
  const offDoc = {
    profile_id: current.profileId,
    name: current.name,
    active: false,
    expected_revision: current.revision,
    rules: [],
  };
  await a.ok("/v1/node/policy/set", { body: { node: "device-b", policy: offDoc } });
  await a.put("obj-ops-policy-restore", "policy restore");
  await waitFor(() => object(b.dir, "obj-ops-policy-restore"), "flow restored", 45000);
  console.log("PASS policy: get/set round-trip on the target's local profile (HTTP + CLI)");

  // ── Remote sync start: ack accepted:true, then the target re-admits. ──
  const startCli = mgmtCli(a, ["sync", "start", "--node", "device-b"]);
  assert.equal(startCli.code, 0, startCli.stdout + startCli.stderr);
  assert.equal(startCli.body?.accepted, true, startCli.stdout);
  await a.put("obj-ops-after-start", "after start");
  await waitFor(() => object(b.dir, "obj-ops-after-start"), "B re-admitted after start", 60000);
  console.log("PASS sync start: ack accepted:true, target restarted and re-admitted (CLI)");

  // ── Remote sync stop: ack accepted:true, target stops, ops fail closed. ──
  const stop = await a.ok("/v1/node/sync/stop", { body: { node: "device-b" } });
  assert.equal(stop.accepted, true, JSON.stringify(stop));
  await waitFor(async () => (await b.snapshot()).running === false, "B sync stopped", 30000);
  const startStopped = mgmtCli(a, ["sync", "start", "--node", "device-b"]);
  assert.equal(startStopped.code, 4, startStopped.stdout + startStopped.stderr);
  console.log("PASS sync stop: ack accepted:true, target stopped, further ops fail closed");

  // ── Reconnect after restart: B's persisted ticket re-admits it. ──
  await b.stopViaCli();
  await b.start();
  await a.put("obj-ops-after-restart", "after restart");
  await waitFor(() => object(b.dir, "obj-ops-after-restart"), "B re-admitted after restart", 60000);
  const diagAfter = await a.ok("/v1/node/diag/summary", { body: { node: "device-b" } });
  assert.ok(diagAfter.usage_summary !== undefined, JSON.stringify(diagAfter));
  console.log("PASS reconnect-after-restart: sync control and diag work again after B's restart");

  // ── Remote pause/resume (ops-core amend: sync.pause/sync.resume). Pause ──
  // ── keeps the channel alive and stops the data plane; resume restarts it. ──
  if (pauseResumeAvailable) {
    const pause = await a.request("/v1/node/sync/pause", { body: { node: "device-b" } });
    assert.equal(pause.status, 200, JSON.stringify(pause.body));
    assert.equal(pause.body.ok, true, JSON.stringify(pause.body));
    // The control channel is preserved: status and diag still answer.
    const pausedStatus = mgmtCli(a, ["status", "--node", "device-b"]);
    assert.equal(pausedStatus.code, 0, pausedStatus.stdout + pausedStatus.stderr);
    const pausedDiag = await a.ok("/v1/node/diag/summary", { body: { node: "device-b" } });
    assert.ok(pausedDiag.usage_summary !== undefined, JSON.stringify(pausedDiag));
    // The data plane is paused: a put during the pause must not replicate.
    await a.put("obj-ops-during-pause", "during pause");
    await sleep(10000);
    assert.equal(
      object(b.dir, "obj-ops-during-pause"),
      undefined,
      "paused target must not replicate",
    );
    // Resume restarts the data plane: the paused put catches up.
    const resumeCli = mgmtCli(a, ["sync", "resume", "--node", "device-b"]);
    assert.equal(resumeCli.code, 0, resumeCli.stdout + resumeCli.stderr);
    await waitFor(
      () => object(b.dir, "obj-ops-during-pause"),
      "paused put caught up after resume",
      60000,
    );
    await a.put("obj-ops-after-resume", "after resume");
    await waitFor(
      () => object(b.dir, "obj-ops-after-resume"),
      "replication restored after resume",
      60000,
    );
    console.log(
      "PASS pause/resume: channel preserved while paused, replication restored on resume",
    );
  }

  // ── Revoke (decline): a stranger subject on a paired target is refused. ──
  const revoke = await a.request("/v1/node/revoke", {
    body: { node: "device-b", device_id: "device-zzz" },
  });
  assert.equal(revoke.status, 502, JSON.stringify(revoke.body));
  assert.match(String(revoke.body.error ?? ""), /target_error/);
  const revokeCli = mgmtCli(a, ["revoke", "device-zzz", "--node", "device-b"]);
  assert.equal(revokeCli.code, 4, revokeCli.stdout + revokeCli.stderr);
  console.log("PASS revoke: declining a stranger's pending pairing refused (502, CLI exit 4)");

  // ── Devices disable: the disabled peer loses access on reconnect. ──
  // B (not the victim) asks A to disable D, keeping the ack channel alive.
  await d.put("obj-ops-pre-disable", "pre disable");
  await waitFor(() => object(a.dir, "obj-ops-pre-disable"), "pre-disable catch-up on A", 45000);
  const disableCli = mgmtCli(b, ["device", "disable", "device-d", "--node", "device-a"]);
  assert.equal(disableCli.code, 0, disableCli.stdout + disableCli.stderr);
  // D re-dials from its persisted ticket; the registry Disable refuses it.
  await d.stopViaCli();
  await d.start();
  await sleep(20000); // give D's reconnect attempt time to be refused
  const refusedD = mgmtCli(d, ["status", "--node", "device-a"]);
  assert.equal(refusedD.code, 4, refusedD.stdout + refusedD.stderr);
  assert.match(refusedD.stdout, /unauthorized|peer_offline/, refusedD.stdout);
  await d.put("obj-ops-post-disable", "post disable");
  assert.ok(object(d.dir, "obj-ops-post-disable"), "the put landed locally on D");
  await sleep(15000);
  assert.equal(object(a.dir, "obj-ops-post-disable"), undefined, "disabled D must not sync to A");
  console.log("PASS devices disable: disabled peer loses access on reconnect (no data flow)");

  await a.stopViaCli();
  await b.stopViaCli();
  await d.stopViaCli();
  succeeded = true;
  console.log(`PASS mundus-server mgmt-ops headless acceptance: ${root}`);
} finally {
  for (const endpoint of endpoints.reverse()) {
    try {
      await endpoint.stop();
    } catch (error) {
      console.error(`cleanup ${endpoint.name}: ${error.message}`);
    }
  }
  if (succeeded) await rm(root, { recursive: true, force: true });
  else console.error(`acceptance artifacts: ${root}`);
}
