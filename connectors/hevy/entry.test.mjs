// The in-node hevy entry, exercised end to end under the turn-3 contract:
// main(input) takes {fileName, text, id?} — the raw CSV text — parses it
// minimally in-entry, and writes through mundus.objects.upsert({id, typeId,
// title?, props, content?}) into a permission-enforcing mock whose write gate
// mirrors the PR #392 validating host (type allowlist + the closed
// core.workout schema from the real workout.json). Remote activation
// (no input) answers ready without importing. Props parity with the Node
// path (workout.mjs buildWorkoutDrafts) is asserted for metric ISO input;
// content intentionally diverges (raw rows in-node, canonical Node-side).

import assert from "node:assert/strict";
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
  validateWriteParams,
} from "../lib/entry-harness.mjs";

const here = path.resolve(import.meta.dirname);
const root = path.resolve(here, "../..");
const entryPath = path.join(here, "entry.js");
const manifest = JSON.parse(readFileSync(path.join(here, "connector.json"), "utf8"));
const workoutDefinition = JSON.parse(
  readFileSync(path.join(root, "core/crates/domain/src/type/definitions/workout.json"), "utf8"),
);

// Non-empty synthetic export: two workouts, three sets, a quoted cell with a
// comma, one distance/duration row. Metric columns, ISO-like timestamps.
const CSV = [
  "title,start_time,end_time,description,exercise_title,superset_id,exercise_notes,set_index,set_type,weight_kg,reps,distance_km,duration_seconds,rpe",
  'Push,2024-03-15 07:32:00,2024-03-15 08:00:00,"Note, with comma",Bench,,elbows tucked,1,normal,80,5,,,',
  "Push,2024-03-15 07:32:00,2024-03-15 08:00:00,,Bench,,,2,normal,80,5,,,",
  "Run,2024-03-16 09:00:00,2024-03-16 09:30:00,,Treadmill,,,1,normal,0,1,5.5,1800,",
].join("\n");

function nodeDrafts(csv = CSV) {
  const parsed = readSetRows(readCsvRecords(csv));
  assert.deepEqual(parsed.problems, []);
  return buildWorkoutDrafts(parsed.rows).drafts;
}

function harness(permissions = manifest.permissions) {
  const store = makeStore();
  const calls = [];
  const mock = makeMockMundus({ store, permissions, connectorId: manifest.id, calls });
  const { source, context } = loadEntry(entryPath, mock.mundus);
  return { store, calls, source, context };
}

function localRun(context, extra = {}) {
  return runMain(context, { fileName: "workouts.csv", text: CSV, ...extra });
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

test("remote activation (no input) answers ready without importing", () => {
  const { store, calls, context } = harness();
  for (const input of [undefined, null, {}, { fileName: "workouts.csv" }, "text", ["rows"]]) {
    const result = runMain(context, input);
    assert.deepEqual(result, {
      status: "ready",
      connector: "hevy",
      version: manifest.version,
    });
  }
  assert.equal(calls.length, 0, "activation must not call the SDK");
  assert.equal(store.size, 0);
});

test("a local run parses the raw CSV text in-entry and writes workouts", () => {
  const drafts = nodeDrafts();
  assert.equal(drafts.length, 2);
  const { store, context } = harness();
  const result = localRun(context);
  assert.equal(result.ok, true, result.error);
  assert.deepEqual(result.counts, { create: 2, update: 0, skip: 0, conflict: 0, failed: 0 });
  assert.equal(store.size, 2);

  for (const draft of drafts) {
    const stored = [...store.values()].find((object) => object.title === draft.title);
    assert.ok(stored, `missing workout titled ${draft.title}`);
    assert.match(stored.id, /^hevy-workout-[0-9a-f]{16}$/);
    assert.equal(stored.typeId, "core.workout");
    // The host owns the envelope; the mock mirrors it from the real
    // workout.json, so this pins the entry to the host contract.
    assert.equal(stored.typeVersion, workoutDefinition.version);
    // Props parity with the Node path for metric ISO input: the in-entry
    // minimal reading must agree with the full pipeline. sourceId is
    // excluded — its digest differs from the Node path's sha256 (the
    // documented id divergence); everything else must match exactly.
    const expectedProps = JSON.parse(JSON.stringify(draft.props));
    assert.match(stored.propsJson.sourceId, /^hevy:[0-9a-f]{16}$/);
    expectedProps.sourceId = stored.propsJson.sourceId;
    assert.deepEqual(stored.propsJson, expectedProps);
  }
  const push = [...store.values()].find((object) => object.title === "Push");
  assert.equal(push.propsJson.activity, "strength");
  assert.equal(push.propsJson.durationSec, 28 * 60);
  assert.equal(push.propsJson.exercises[0].sets.length, 2);
  // Content carries the raw export rows (header first) — the quoted cell
  // with a comma survives the in-entry CSV parser intact.
  assert.deepEqual(push.contentJson.hevy.rows[0], readCsvRecords(CSV).headers);
  assert.ok(push.contentJson.hevy.rows[1].includes("Note, with comma"));
  assert.equal(push.contentJson.hevy.fileName, "workouts.csv");
});

test("same content under two different file names: no new objects, same ids", () => {
  const { store, context } = harness();
  const first = runMain(context, { fileName: "first.csv", text: CSV });
  assert.equal(first.ok, true, first.error);
  assert.equal(first.counts.create, 2);
  assert.equal(store.size, 2);
  const idsBefore = [...store.keys()].sort();
  // fileName is metadata: it lands in content and never affects the id.
  for (const object of store.values()) {
    assert.equal(object.contentJson.hevy.fileName, "first.csv");
    assert.match(object.id, /^hevy-workout-[0-9a-f]{16}$/);
  }
  // Proof (a): the same records under a DIFFERENT file name create nothing
  // and keep the same object ids. fileName rides in content, so the import
  // may refresh that metadata via update — never a new object.
  const second = runMain(context, { fileName: "second.csv", text: CSV });
  assert.equal(second.ok, true, second.error);
  assert.equal(second.counts.create, 0);
  assert.equal(second.counts.conflict, 0);
  assert.equal(second.counts.failed, 0);
  assert.deepEqual([...store.keys()].sort(), idsBefore);
  assert.equal(store.size, 2);
  for (const object of store.values()) {
    assert.equal(object.contentJson.hevy.fileName, "second.csv", "metadata refreshes via update");
  }
  // The removed id field is not read at all: passing it changes nothing.
  const third = runMain(context, { fileName: "third.csv", text: CSV, id: "ignored-seed" });
  assert.equal(third.ok, true, third.error);
  assert.equal(third.counts.create, 0);
  assert.deepEqual([...store.keys()].sort(), idsBefore);
  assert.equal(store.size, 2);
  for (const id of store.keys()) assert.match(id, /^hevy-workout-[0-9a-f]{16}$/);
});

test("overlapping exports converge: shared records keep their objects", () => {
  const lines = CSV.split("\n");
  const header = lines[0];
  const pushRows = lines.slice(1, 3);
  const swimRow = "Swim,2024-03-17 10:00:00,2024-03-17 10:45:00,,Laps,,,1,normal,0,1,1.5,2700,";
  const { store, context } = harness();
  // File A: Push + Run. File B (a later, overlapping export): Push + Swim.
  const first = runMain(context, { fileName: "a.csv", text: CSV });
  assert.equal(first.ok, true, first.error);
  assert.equal(first.counts.create, 2);
  const pushIdBefore = [...store.values()].find((object) => object.title === "Push").id;
  const second = runMain(context, {
    fileName: "b.csv",
    text: [header, ...pushRows, swimRow].join("\n"),
  });
  assert.equal(second.ok, true, second.error);
  // Proof (b): only the new Swim workout is created; the shared Push
  // records keep their object (a metadata refresh via update is allowed).
  assert.equal(second.counts.create, 1);
  assert.equal(second.counts.conflict, 0);
  assert.equal(second.counts.failed, 0);
  assert.equal(store.size, 3);
  const pushObjects = [...store.values()].filter((object) => object.title === "Push");
  assert.equal(pushObjects.length, 1, "the shared workout must not duplicate");
  assert.equal(pushObjects[0].id, pushIdBefore, "the shared workout keeps its object id");
});

test("A,B,A rows inside one CSV merge into two workouts, A keeping both set blocks", () => {
  const lines = CSV.split("\n");
  // Push set 1, Run, Push set 2 — the two Push blocks are NOT contiguous.
  const aba = [lines[0], lines[1], lines[3], lines[2]].join("\n");
  const { store, context } = harness();
  const result = runMain(context, { fileName: "aba.csv", text: aba });
  assert.equal(result.ok, true, result.error);
  assert.deepEqual(result.counts, { create: 2, update: 0, skip: 0, conflict: 0, failed: 0 });
  assert.equal(store.size, 2);
  const push = [...store.values()].find((object) => object.title === "Push");
  const sets = push.propsJson.exercises.reduce((n, e) => n + e.sets.length, 0);
  assert.equal(sets, 2, "both A blocks merged into one workout");
  assert.equal(push.contentJson.hevy.rows.length, 3, "header plus both A row blocks");
});

test("a re-export with edited metadata updates the same object, never duplicates", () => {
  const { store, context } = harness();
  const first = localRun(context);
  assert.equal(first.ok, true, first.error);
  assert.equal(first.counts.create, 2);
  const idsBefore = [...store.keys()].sort();
  // Hevy-side rename: same start time and sets, new title. The title is
  // NOT part of the object identity, so this must converge onto the same
  // object (update) instead of creating a duplicate.
  const renamed = CSV.split("\n")
    .map((line, index) => (index === 1 || index === 2 ? line.replace("Push,", "Push day,") : line))
    .join("\n");
  const second = runMain(context, { fileName: "reexport.csv", text: renamed });
  assert.equal(second.ok, true, second.error);
  assert.equal(second.counts.create, 0);
  assert.equal(second.counts.conflict, 0);
  assert.equal(second.counts.failed, 0);
  assert.deepEqual([...store.keys()].sort(), idsBefore, "same object ids after the rename");
  assert.equal(store.size, 2);
});

test("repeat import of the same file writes nothing: no duplicates", () => {
  const { store, calls, context } = harness();
  localRun(context);
  const upsertsAfterFirst = calls.filter((call) => call.op === "objects.upsert").length;
  assert.equal(upsertsAfterFirst, 2);
  const second = localRun(context);
  assert.equal(second.ok, true);
  assert.deepEqual(second.counts, { create: 0, update: 0, skip: 2, conflict: 0, failed: 0 });
  assert.equal(calls.filter((call) => call.op === "objects.upsert").length, upsertsAfterFirst);
  assert.equal(store.size, 2);
});

test("changed data updates in place under the same ids", () => {
  const { store, context } = harness();
  localRun(context);
  const ids = [...store.keys()].sort();
  const changed = CSV.replace("1,normal,80,5,,,", "1,normal,82.5,5,,,");
  const second = runMain(context, { fileName: "workouts.csv", text: changed });
  assert.equal(second.ok, true, second.error);
  assert.deepEqual(second.counts, { create: 0, update: 1, skip: 1, conflict: 0, failed: 0 });
  assert.deepEqual([...store.keys()].sort(), ids);
  assert.equal(store.size, 2);
});

test("an undeclared permission is refused with the SDK's stable message", () => {
  const { context } = harness(["objects.list"]);
  const result = localRun(context);
  assert.equal(result.ok, true);
  assert.equal(result.counts.failed, 2);
  assert.match(result.items[0].reason, /has not declared permission "objects\.upsert"/);
});

test("bad input is reported, nothing is written", () => {
  const { store, calls, context } = harness();
  const cases = [
    ["", /no header row/],
    ["a,b\n1,2", /missing required column/],
    [CSV.replace("weight_kg", "weight_lbs"), /not converted in-node/],
    [CSV.replace("2024-03-15 07:32:00", '"15 Mar 2024, 07:32"'), /cannot be imported/],
    [CSV.replace("1,normal,80,5,,,", "1,normal,abc,5,,,"), /cannot be imported/],
  ];
  for (const [text, pattern] of cases) {
    const result = runMain(context, { fileName: "bad.csv", text });
    assert.equal(result.ok, false, `expected refusal for ${pattern}`);
    assert.match(result.error + " " + (result.problems || []).join(" "), pattern);
  }
  assert.equal(store.size, 0);
  assert.equal(calls.filter((call) => call.op === "objects.upsert").length, 0);
});

test("a foreign object at a draft id is a conflict, never taken over", () => {
  const { store, context } = harness();
  localRun(context);
  const targetId = [...store.keys()].sort()[0];
  const foreign = { ...store.get(targetId), propsJson: { source: "manual", sourceId: "manual:1" } };
  store.set(targetId, foreign);
  const result = localRun(context);
  assert.equal(result.ok, true);
  assert.equal(result.counts.conflict, 1);
  assert.equal(result.counts.skip, 1);
  assert.equal(store.get(targetId).propsJson.source, "manual");
});

test("the mock write gate mirrors the host: schema, allowlist, envelope", () => {
  const valid = {
    id: "w1",
    typeId: "core.workout",
    props: {
      activity: "run",
      startedAt: "2026-01-01T10:00:00.000Z",
      durationSec: 1800,
      source: "hevy",
      sourceId: "hevy:1",
    },
  };
  const stored = validateWriteParams(valid);
  assert.equal(stored.typeVersion, workoutDefinition.version);
  assert.equal(stored.title, "run", "title defaults to props.activity");
  assert.throws(
    () => validateWriteParams({ ...valid, typeId: "core.note" }),
    /limited to "core\.workout"/,
  );
  assert.throws(
    () =>
      validateWriteParams({
        ...valid,
        props: { ...valid.props, invented: 1 },
      }),
    /schema/,
    "the closed schema refuses unknown props fields",
  );
  assert.throws(
    () =>
      validateWriteParams({
        ...valid,
        props: { ...valid.props, durationSec: undefined },
      }),
    /schema/,
    "required props fields are enforced",
  );
  assert.throws(() => validateWriteParams({ ...valid, id: "" }), /non-empty string/);
});

test("the inline digest is deterministic (pinned vectors)", () => {
  const { context } = harness();
  const vectors = [
    ["", "488bdcb81aee8d83"],
    ["abc", "7a91f9f91ac18c8d"],
    ["Push\u00002024-03-15 07:32:00", "42d8a30cff9963e3"],
    ["Привет, мир", "21dcc05d54b44d04"],
  ];
  for (const [input, expected] of vectors) {
    assert.equal(context.digestOf(input), expected, `vector ${JSON.stringify(input)}`);
  }
});
