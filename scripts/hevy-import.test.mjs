// The Engine side: what the connector decides before a write, how it talks to
// /v1/rpc, and what it will refuse to touch. A recording stub stands in for the
// Engine, so the suite needs no data dir and no running Engine.

import assert from "node:assert/strict";
import { mkdtemp, rm, writeFile } from "node:fs/promises";
import path from "node:path";
import test from "node:test";
import { SOURCE } from "../connectors/hevy/canonical.mjs";
import { readCsvRecords } from "../connectors/hevy/csv.mjs";
import { classify, runImport, stableJson } from "../connectors/hevy/import.mjs";
import { fetchHevySetRows } from "../connectors/hevy/live.mjs";
import {
  createEngineClient,
  readEngineLock,
  resolveDataDir,
} from "../connectors/lib/engine-rpc.mjs";
import { EXPORT_COLUMNS, buildWorkoutDrafts, readSetRows } from "../connectors/hevy/workout.mjs";

const root = path.resolve(import.meta.dirname, "..");
const HEADER = EXPORT_COLUMNS.join(",");

/** One draft, built the way the CLI builds it. */
function draftAt(title, start) {
  const csv = [HEADER, `${title},${start},2024-03-15 08:00:00,,Bench,,,1,normal,80,5,,,`];
  const source = readSetRows(readCsvRecords(csv.join("\n")));
  assert.deepEqual(source.problems, []);
  return buildWorkoutDrafts(source.rows).drafts[0];
}

const draft = draftAt("Push", "2024-03-15 07:32:00");

const stored = {
  typeId: "core.workout",
  typeVersion: "0.1.0",
  title: "Bench day",
  propsJson: { source: SOURCE, sourceId: "hevy:abc" },
  contentJson: {},
  createdAt: "2024-03-15T07:00:00.000Z",
  updatedAt: "2024-03-15T07:00:00.000Z",
  deletedAt: null,
};

/** Records every call and answers from a scripted table. */
function stubClient({ objects = [], snapshot = () => ({ exists: false }) } = {}) {
  const calls = [];
  return {
    calls,
    async call(operation, params) {
      calls.push({ operation, params });
      if (operation === "types.get") {
        return {
          summary: { typeId: "core.workout", currentVersion: "0.1.0" },
          definition: { typeId: "core.workout", version: "0.1.0" },
        };
      }
      if (operation === "objects.list") {
        const ids = new Set(params.ids);
        return objects.filter((object) => ids.has(object.id));
      }
      if (operation === "objects.snapshot") return snapshot(params.id);
      if (operation === "objects.upsert") return true;
      throw new Error(`stub client asked for ${operation}`);
    },
  };
}

test("classification never takes over an object it did not write", () => {
  assert.deepEqual(classify({ draft }), { action: "create" });
  const mine = { ...stored, propsJson: draft.props, contentJson: draft.content };
  assert.equal(classify({ draft, existing: mine }).action, "skip");
  const changed = { ...mine, propsJson: { ...draft.props, durationSec: 1 } };
  assert.equal(classify({ draft, existing: changed }).action, "update");
  assert.equal(classify({ draft, existing: changed, allowUpdate: false }).action, "skip");
  const otherSource = { ...mine, propsJson: { ...draft.props, source: "manual" } };
  assert.equal(classify({ draft, existing: otherSource }).action, "conflict");
  assert.equal(classify({ draft, existing: { ...mine, typeId: "core.note" } }).action, "conflict");
  const foreignId = { ...mine, propsJson: { ...draft.props, sourceId: "hevy:other" } };
  assert.equal(classify({ draft, existing: foreignId }).action, "conflict");
});

test("an import writes creates and updates only, and reports every workout", async () => {
  const drafts = [
    draftAt("Push", "2024-03-15 07:32:00"),
    draftAt("Pull", "2024-03-16 07:32:00"),
    draftAt("Legs", "2024-03-17 07:32:00"),
  ];
  const existing = [
    {
      ...stored,
      id: drafts[0].objectId,
      propsJson: drafts[0].props,
      contentJson: drafts[0].content,
    },
    { ...stored, id: drafts[1].objectId, title: "Renamed by me", propsJson: drafts[1].props },
  ];
  const client = stubClient({
    objects: existing,
    // The third workout is genuinely new; the other two are already stored.
    snapshot: (id) =>
      id === drafts[2].objectId
        ? { exists: false, typeId: null, typeVersion: null, revision: null }
        : { exists: true, typeId: "core.workout", typeVersion: "0.1.0", revision: "r1" },
  });
  const changed = { ...drafts[1], props: { ...drafts[1].props, durationSec: 60 } };
  const result = await runImport({
    client,
    drafts: [drafts[0], changed, drafts[2]],
    now: () => "2024-04-01T00:00:00.000Z",
  });

  assert.deepEqual(result.counts, { create: 1, update: 1, skip: 1, conflict: 0 });
  assert.deepEqual(result.failures, []);
  const upserts = client.calls.filter((call) => call.operation === "objects.upsert");
  assert.equal(upserts.length, 2);
  const updated = upserts.find((call) => call.params.object.id === drafts[1].objectId).params;
  assert.equal(updated.object.title, "Renamed by me");
  assert.equal(updated.object.createdAt, stored.createdAt);
  assert.equal(updated.object.updatedAt, "2024-04-01T00:00:00.000Z");
  assert.equal(updated.object.typeVersion, "0.1.0");
  assert.deepEqual(updated.expectedSnapshot, {
    exists: true,
    typeId: "core.workout",
    typeVersion: "0.1.0",
    revision: "r1",
  });
  assert.equal(stableJson(updated.object.propsJson), stableJson(changed.props));
});

test("a dry run reads the Engine and writes nothing", async () => {
  const client = stubClient();
  const result = await runImport({ client, drafts: [draft], dryRun: true });
  assert.equal(result.dryRun, true);
  assert.deepEqual(result.counts, { create: 1, update: 0, skip: 0, conflict: 0 });
  assert.deepEqual(
    client.calls.map((call) => call.operation),
    ["types.get", "objects.list"],
  );
});

test("a write that races a concurrent edit is reported, not forced through", async () => {
  const client = stubClient({
    snapshot: () => ({ exists: true, typeId: "core.workout", typeVersion: "0.1.0", revision: "x" }),
  });
  const result = await runImport({ client, drafts: [draft] });
  assert.equal(result.items[0].action, "conflict");
  assert.match(result.items[0].reason, /appeared while the import was running/);
  assert.equal(client.calls.filter((call) => call.operation === "objects.upsert").length, 0);
});

test("the client posts to /v1/rpc with the lock file's token and this pid", async () => {
  const requests = [];
  const client = createEngineClient({
    lock: { httpPort: 41234, authToken: "token-from-lock", apiVersion: "1.0.0" },
    clientClass: "hevy-import",
    pid: 4242,
    fetchImpl: async (url, init) => {
      requests.push({ url, init });
      return {
        ok: true,
        status: 200,
        text: async () => JSON.stringify({ ok: true, data: { hello: true } }),
      };
    },
  });
  assert.deepEqual(await client.call("objects.get", { id: "x" }), { hello: true });
  await client.call("objects.get", { id: "y" });
  assert.equal(requests[0].url, "http://127.0.0.1:41234/v1/rpc");
  assert.equal(requests[0].init.headers.authorization, "Bearer token-from-lock");
  assert.equal(requests[0].init.headers["x-kosmos-client-pid"], "4242");
  assert.equal(requests[0].init.headers["x-kosmos-api-version"], "1.0.0");
  assert.equal(requests[0].init.headers["x-client-class"], "hevy-import");
  // The Engine reads a top-level `id` as the request id, so the request needs
  // its own correlation key for an `id` parameter to survive.
  const sent = JSON.parse(requests[0].init.body);
  assert.equal(sent.operation, "objects.get");
  assert.equal(sent.id, "x");
  assert.match(sent._req_id, /^hevy-import-4242-1$/);
  assert.equal(JSON.parse(requests[1].init.body)._req_id, "hevy-import-4242-2");
});

test("a failed operation throws with the Engine's own error text", async () => {
  const client = createEngineClient({
    lock: { httpPort: 1, authToken: "t", apiVersion: "1.0.0" },
    clientClass: "hevy-import",
    fetchImpl: async () => ({
      ok: false,
      status: 502,
      text: async () => JSON.stringify({ ok: false, error: "Mundus Core service busy" }),
    }),
  });
  await assert.rejects(client.call("objects.upsert", {}), /Mundus Core service busy/);
});

test("the lock file is read from the data dir the Engine actually uses", async () => {
  const cases = [
    [{ MUNDUS_DATA_DIR: "C:/data" }, "win32", path.resolve("C:/data")],
    [{ APPDATA: "C:/AppData" }, "win32", path.join("C:/AppData", "Mundus Dev")],
    [{ HOME: "/home/me" }, "linux", path.join("/home/me", ".config", "Mundus Dev")],
    [{ XDG_CONFIG_HOME: "/etc/xdg" }, "linux", path.join("/etc/xdg", "Mundus Dev")],
    [
      { HOME: "/Users/me" },
      "darwin",
      path.join("/Users/me", "Library", "Application Support", "Mundus Dev"),
    ],
  ];
  for (const [env, platform, expected] of cases) {
    assert.equal(resolveDataDir({ env, platform }), expected);
  }
  assert.throws(
    () => resolveDataDir({ env: {}, platform: "linux" }),
    /neither XDG_CONFIG_HOME nor HOME/,
  );

  const dir = await mkdtemp(path.join(root, "target", "hevy-lock-"));
  try {
    const lockPath = path.join(dir, "engine.lock.json");
    const api_version = { major: 1, minor: 0, patch: 0 };
    await writeFile(
      lockPath,
      JSON.stringify({ http_port: 5000, auth_token: "abc", api_version, official_build: false }),
    );
    assert.deepEqual(await readEngineLock(lockPath), {
      httpPort: 5000,
      authToken: "abc",
      apiVersion: "1.0.0",
      pid: undefined,
    });
    await writeFile(
      lockPath,
      JSON.stringify({ http_port: 5000, api_version, official_build: false }),
    );
    await assert.rejects(readEngineLock(lockPath), /no auth_token/);
  } finally {
    await rm(dir, { recursive: true, force: true });
  }
});

test("the live adapter pages through the API and maps fields it models", async () => {
  const requested = [];
  const workout = {
    id: "w1",
    title: "Push",
    description: null,
    start_time: "2024-03-15T07:32:00Z",
    end_time: "2024-03-15T08:16:00Z",
    exercises: [
      {
        title: "Bench Press",
        notes: "elbows",
        supersets_id: 3,
        sets: [
          { index: 1, set_type: "normal", weight_kg: 80, reps: 5, duration_seconds: 45, rpe: 8 },
        ],
      },
    ],
  };
  const pages = [
    { page: 1, page_count: 2, workouts: [workout] },
    { page: 2, page_count: 2, workouts: [] },
  ];
  const source = await fetchHevySetRows({
    apiKey: "secret-key",
    fetchImpl: async (url) => {
      requested.push(url);
      const page = Number(new URL(url).searchParams.get("page"));
      return { ok: true, status: 200, json: async () => pages[page - 1] };
    },
  });
  assert.equal(requested.length, 2);
  assert.deepEqual(source.problems, []);
  const [live] = buildWorkoutDrafts(source.rows).drafts;
  assert.equal(live.props.exercises[0].sets[0].weightKg, 80);
  assert.equal(live.content.hevy.exercises[0].notes, "elbows");
  assert.equal(live.content.hevy.exercises[0].supersetId, "3");
  assert.deepEqual(live.content.hevy.exercises[0].sets[0].raw, workout.exercises[0].sets[0]);
  await assert.rejects(fetchHevySetRows({ apiKey: "" }), /HEVY_API_KEY is not set/);
  await assert.rejects(
    fetchHevySetRows({
      apiKey: "secret-key",
      fetchImpl: async () => ({ ok: false, status: 401, text: async () => "no" }),
    }),
    /Hevy API answered 401/,
  );
});
