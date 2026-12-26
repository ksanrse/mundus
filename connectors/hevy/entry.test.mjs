// The in-node hevy entry, exercised end to end: synthetic CSV text parsed by
// the real pure modules (csv.mjs, rows.mjs), fed to entry.js in a vm sandbox
// with a permission-enforcing mock of the mundus SDK, workouts written and
// read back. Parity with the Node path (workout.mjs buildWorkoutDrafts) is
// asserted directly: same ids, same props, same content.

import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import path from "node:path";
import test from "node:test";
import { readCsvRecords } from "./csv.mjs";
import { buildWorkoutDrafts } from "./workout.mjs";
import { readSetRows } from "./rows.mjs";
import {
  SDK_OPERATIONS,
  calledSdkOps,
  findNodeApis,
  loadEntry,
  makeMockMundus,
  makeStore,
  runMain,
} from "../lib/entry-harness.mjs";

const here = path.resolve(import.meta.dirname);
const root = path.resolve(here, "../..");
const entryPath = path.join(here, "entry.js");
const manifest = JSON.parse(readFileSync(path.join(here, "connector.json"), "utf8"));
const workoutDefinition = JSON.parse(
  readFileSync(path.join(root, "core/crates/domain/src/type/definitions/workout.json"), "utf8"),
);

// Non-empty synthetic export: two workouts, three sets, a quoted cell with a
// comma, one distance/duration row.
const CSV = [
  "title,start_time,end_time,description,exercise_title,superset_id,exercise_notes,set_index,set_type,weight_kg,reps,distance_km,duration_seconds,rpe",
  'Push,2024-03-15 07:32:00,2024-03-15 08:00:00,"Note, with comma",Bench,,elbows tucked,1,normal,80,5,,,',
  "Push,2024-03-15 07:32:00,2024-03-15 08:00:00,,Bench,,,2,normal,80,5,,,",
  "Run,2024-03-16 09:00:00,2024-03-16 09:30:00,,Treadmill,,,1,normal,0,1,5.5,1800,",
].join("\n");

function rowsFrom(csv) {
  const parsed = readSetRows(readCsvRecords(csv));
  assert.deepEqual(parsed.problems, []);
  return parsed.rows;
}

function harness(permissions = manifest.permissions) {
  const store = makeStore();
  const calls = [];
  const mock = makeMockMundus({ store, permissions, connectorId: manifest.id, calls });
  const { source, context } = loadEntry(entryPath, mock.mundus);
  return { store, calls, source, context };
}

test("connector.json carries the Rust package manifest shape", () => {
  assert.equal(manifest.id, "hevy");
  assert.equal(manifest.name, "Hevy");
  assert.match(manifest.version, /^\d+\.\d+\.\d+$/);
  assert.equal(manifest.entry, "entry.js");
  assert.equal(typeof manifest.entrySha256, "undefined"); // computed at build time
  assert.ok(Array.isArray(manifest.permissions) && manifest.permissions.length > 0);
  for (const permission of manifest.permissions) {
    assert.ok(SDK_OPERATIONS.includes(permission), `unknown permission ${permission}`);
  }
  assert.ok(readFileSync(path.join(here, manifest.entry), "utf8").length > 0);
});

test("the entry is plain script: no Node APIs, and it defines main", () => {
  const { source, context } = harness();
  assert.deepEqual(findNodeApis(source), []);
  assert.equal(typeof context.main, "function");
});

test("permissions declare exactly the SDK ops the entry calls", () => {
  const { source } = harness();
  assert.deepEqual(calledSdkOps(source), [...manifest.permissions].sort());
});

test("synthetic CSV writes workouts and they read back, identical to the Node path", () => {
  const rows = rowsFrom(CSV);
  assert.equal(rows.length, 3);
  const nodeDrafts = buildWorkoutDrafts(rows).drafts;
  assert.equal(nodeDrafts.length, 2);

  const { store, context } = harness();
  const result = runMain(context, rows);
  assert.equal(result.ok, true, result.error);
  assert.deepEqual(result.counts, { create: 2, update: 0, skip: 0, conflict: 0, failed: 0 });
  assert.equal(store.size, 2);

  // Read back what was written, and compare with the Node path's drafts.
  const expectedIds = ["Push\u00002024-03-15 07:32:00", "Run\u00002024-03-16 09:00:00"].map(
    (identity) =>
      "hevy-workout-" + createHash("sha256").update(identity, "utf8").digest("hex").slice(0, 32),
  );
  assert.deepEqual([...store.keys()].sort(), [...expectedIds].sort());
  assert.deepEqual(
    nodeDrafts.map((draft) => draft.objectId).sort(),
    [...expectedIds].sort(),
    "entry ids must match the Node path",
  );
  for (const draft of nodeDrafts) {
    const stored = store.get(draft.objectId);
    assert.ok(stored, `missing ${draft.objectId}`);
    assert.match(stored.id, /^hevy-workout-[0-9a-f]{32}$/);
    assert.equal(stored.typeId, "core.workout");
    assert.equal(stored.typeVersion, workoutDefinition.version);
    assert.equal(stored.title, draft.title);
    assert.deepEqual(stored.propsJson, JSON.parse(JSON.stringify(draft.props)));
    assert.deepEqual(stored.contentJson, JSON.parse(JSON.stringify(draft.content)));
  }
  const push = store.get(nodeDrafts[0].objectId);
  assert.equal(push.propsJson.activity, "strength");
  assert.equal(push.propsJson.durationSec, 28 * 60);
  assert.equal(push.propsJson.exercises[0].sets.length, 2);
  assert.equal(push.contentJson.hevy.workout.description, "Note, with comma");
});

test("repeat import writes nothing: no duplicates", () => {
  const rows = rowsFrom(CSV);
  const { store, calls, context } = harness();
  runMain(context, rows);
  const upsertsAfterFirst = calls.filter((call) => call.op === "objects.upsert").length;
  assert.equal(upsertsAfterFirst, 2);
  const second = runMain(context, rows);
  assert.equal(second.ok, true);
  assert.deepEqual(second.counts, { create: 0, update: 0, skip: 2, conflict: 0, failed: 0 });
  assert.equal(calls.filter((call) => call.op === "objects.upsert").length, upsertsAfterFirst);
  assert.equal(store.size, 2);
});

test("changed data updates in place under the same ids", () => {
  const { store, context } = harness();
  const first = runMain(context, rowsFrom(CSV));
  assert.equal(first.counts.create, 2);
  const ids = [...store.keys()].sort();
  const changed = CSV.replace("1,normal,80,5,,,", "1,normal,82.5,5,,,");
  const second = runMain(context, rowsFrom(changed));
  assert.equal(second.ok, true, second.error);
  assert.deepEqual(second.counts, { create: 0, update: 1, skip: 1, conflict: 0, failed: 0 });
  assert.deepEqual([...store.keys()].sort(), ids);
  assert.equal(store.size, 2);
});

test("an undeclared permission is refused with the SDK's stable message", () => {
  const rows = rowsFrom(CSV);
  const { context } = harness(["objects.list"]);
  const result = runMain(context, rows);
  assert.equal(result.ok, true);
  assert.equal(result.counts.failed, 2);
  assert.match(result.items[0].reason, /has not declared permission "objects\.upsert"/);
});

test("bad input is reported, nothing is written", () => {
  const { store, calls, context } = harness();
  assert.equal(runMain(context, undefined).ok, false);
  assert.equal(runMain(context, []).ok, false);
  const badRows = rowsFrom(CSV);
  badRows[0] = { ...badRows[0], startRaw: "yesterday" };
  const result = runMain(context, badRows);
  assert.equal(result.ok, false);
  assert.ok(result.problems.length > 0);
  assert.equal(store.size, 0);
  assert.equal(calls.filter((call) => call.op === "objects.upsert").length, 0);
});

test("a foreign object at a draft id is a conflict, never taken over", () => {
  const rows = rowsFrom(CSV);
  const nodeDrafts = buildWorkoutDrafts(rows).drafts;
  const { store, context } = harness();
  const target = nodeDrafts[0];
  store.set(target.objectId, {
    id: target.objectId,
    typeId: "core.workout",
    typeVersion: "0.1.0",
    title: "mine",
    propsJson: { source: "manual", sourceId: "manual:1" },
    contentJson: {},
    createdAt: "2024-01-01T00:00:00.000Z",
    updatedAt: "2024-01-01T00:00:00.000Z",
    deletedAt: null,
  });
  const result = runMain(context, rows);
  assert.equal(result.ok, true);
  assert.equal(result.counts.conflict, 1);
  assert.equal(result.counts.create, 1);
  assert.equal(store.get(target.objectId).propsJson.source, "manual");
});

test("the inline sha256 matches node:crypto on vectors", () => {
  const { context } = harness();
  const vectors = [
    "",
    "abc",
    "a".repeat(56),
    "a".repeat(1000),
    "Привет, мир",
    "Push\u00002024-03-15 07:32:00",
  ];
  for (const vector of vectors) {
    const expected = createHash("sha256").update(vector, "utf8").digest("hex");
    const actual = context.sha256Hex(vector);
    assert.equal(actual, expected, `vector ${JSON.stringify(vector.slice(0, 20))}`);
  }
});
