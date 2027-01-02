// The in-node huawei-health entry, exercised end to end under the turn-3
// contract: main(input) takes {fileName, text, id?} — the raw export JSON
// text — parses it minimally in-entry (JSON.parse), and writes through
// mundus.objects.upsert({id, typeId, title?, props, content?}) into a
// permission-enforcing mock whose write gate mirrors the PR #392 validating
// host (type allowlist + the closed core.workout schema from the real
// workout.json). Remote activation (no input) answers ready without
// importing. Props parity with the Node path (workout.mjs
// buildWorkoutDrafts) is asserted for the shapes the in-node slice reads;
// the partTimeMap repair and the attribute-marker summary are Node-path
// only and are asserted to be refused honestly in-node.

import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import path from "node:path";
import test from "node:test";
import { readExport } from "./export.mjs";
import { buildWorkoutDrafts } from "./workout.mjs";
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

const START_RUN = 1710466320000; // 2024-03-15T07:32:00.000Z
const START_WALK = 1710552000000; // 2024-03-16T09:20:00.000Z

// Non-empty synthetic export in the shapes the in-node slice reads: a
// day-grouped entry (motionPathData) with flat fields, and a flat entry
// whose summary travels as a JSON string in summaryData.
const EXPORT_TEXT = JSON.stringify([
  {
    recordDay: 20240315,
    motionPathData: [
      {
        sportType: 4,
        startTime: START_RUN,
        totalTime: 2640000,
        timeZone: "+0300",
        totalDistance: 7000,
        totalCalories: 350000,
      },
    ],
  },
  {
    sportType: 5,
    startTime: START_WALK,
    timeZone: "+0300",
    summaryData: JSON.stringify({ totalTime: 1800000, totalDistance: 3000, totalCalories: 150000 }),
  },
]);

// The partTimeMap quoting quirk: invalid JSON until the Node-path repair.
const QUIRK_TEXT =
  '[{"sportType":4,"startTime":' +
  START_RUN +
  ',"totalTime":2640000,"partTimeMap":{1710466320000:{hr:120}}}]';

// A summary that exists only inside the attribute simplify marker — read by
// the Node path, not in-node.
const ATTRIBUTE_TEXT = JSON.stringify([
  {
    sportType: 4,
    startTime: START_RUN,
    attribute:
      "HW_EXT_TRACK_DETAIL@isTRACK&&HW_EXT_TRACK_SIMPLIFY@is" +
      JSON.stringify({ totalTime: 2640000 }).replace(/"/g, '\\"'),
  },
]);

function nodeDrafts(text = EXPORT_TEXT) {
  const parsed = readExport(text);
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

function localRun(context, text = EXPORT_TEXT, extra = {}) {
  return runMain(context, { fileName: "export.json", text, ...extra });
}

test("connector.json carries the Rust package manifest shape", () => {
  assert.equal(manifest.id, "huawei-health");
  assert.equal(manifest.name, "Huawei Health");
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
  for (const input of [undefined, null, {}, { fileName: "export.json" }, "text", ["rows"]]) {
    const result = runMain(context, input);
    assert.deepEqual(result, {
      status: "ready",
      connector: "huawei-health",
      version: manifest.version,
    });
  }
  assert.equal(calls.length, 0, "activation must not call the SDK");
  assert.equal(store.size, 0);
});

test("a local run parses the raw export text in-entry and writes workouts", () => {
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
    assert.equal(stored.id, draft.objectId);
    assert.equal(stored.typeId, "core.workout");
    assert.equal(stored.typeVersion, workoutDefinition.version);
    assert.deepEqual(stored.propsJson, JSON.parse(JSON.stringify(draft.props)));
  }
  const run = [...store.values()].find((object) => object.propsJson.activity === "run");
  assert.equal(run.propsJson.durationSec, 44 * 60);
  assert.equal(run.propsJson.distanceM, 7000);
  assert.equal(run.propsJson.calories, 350);
  assert.deepEqual(run.propsJson.exercises, []);
  // Content carries the raw entry plus the extracted scalars.
  assert.equal(run.contentJson.huaweiHealth.fileName, "export.json");
  assert.equal(run.contentJson.huaweiHealth.workout.timeZone, "+0300");
  assert.equal(run.contentJson.huaweiHealth.recordDay, 20240315);
  assert.equal(run.contentJson.huaweiHealth.raw.sportType, 4);
  const walk = [...store.values()].find((object) => object.propsJson.activity === "walk");
  assert.equal(walk.propsJson.durationSec, 30 * 60);
  assert.equal(walk.contentJson.huaweiHealth.recordDay, null);
});

test("same content under two different file names: no new objects, same ids", () => {
  const { store, context } = harness();
  const first = localRun(context, EXPORT_TEXT, { fileName: "first.json" });
  assert.equal(first.ok, true, first.error);
  assert.equal(first.counts.create, 2);
  assert.equal(store.size, 2);
  const idsBefore = [...store.keys()].sort();
  // fileName is metadata: it lands in content and never affects the id.
  for (const object of store.values()) {
    assert.equal(object.contentJson.huaweiHealth.fileName, "first.json");
    assert.match(object.id, /^huawei-health-workout-[0-9a-f]{32}$/);
  }
  // Proof (a): the same records under a DIFFERENT file name create nothing
  // and keep the same object ids. fileName rides in content, so the import
  // may refresh that metadata via update — never a new object.
  const second = localRun(context, EXPORT_TEXT, { fileName: "second.json" });
  assert.equal(second.ok, true, second.error);
  assert.equal(second.counts.create, 0);
  assert.equal(second.counts.conflict, 0);
  assert.equal(second.counts.failed, 0);
  assert.deepEqual([...store.keys()].sort(), idsBefore);
  assert.equal(store.size, 2);
  for (const object of store.values()) {
    assert.equal(
      object.contentJson.huaweiHealth.fileName,
      "second.json",
      "metadata refreshes via update",
    );
  }
  // The removed id field is not read at all: passing it changes nothing.
  const third = localRun(context, EXPORT_TEXT, { fileName: "third.json", id: "ignored-seed" });
  assert.equal(third.ok, true, third.error);
  assert.equal(third.counts.create, 0);
  assert.deepEqual([...store.keys()].sort(), idsBefore);
  assert.equal(store.size, 2);
  for (const id of store.keys()) assert.match(id, /^huawei-health-workout-[0-9a-f]{32}$/);
});

test("overlapping exports converge: shared records keep their objects", () => {
  const root = JSON.parse(EXPORT_TEXT);
  const walkEntry = root[1]; // the flat summaryData entry
  const swimEntry = {
    sportType: 102,
    startTime: 1710638400000, // 2024-03-17T10:00:00.000Z
    totalTime: 1500000,
    totalDistance: 1000,
    totalCalories: 200000,
  };
  const { store, context } = harness();
  // File A: Run + Walk. File B (a later, overlapping export): Walk + Swim.
  const first = localRun(context, EXPORT_TEXT, { fileName: "a.json" });
  assert.equal(first.ok, true, first.error);
  assert.equal(first.counts.create, 2);
  const walkIdBefore = [...store.values()].find((o) => o.propsJson.activity === "walk").id;
  const second = localRun(context, JSON.stringify([walkEntry, swimEntry]), { fileName: "b.json" });
  assert.equal(second.ok, true, second.error);
  // Proof (b): only the new Swim activity is created; the shared Walk
  // record keeps its object (a metadata refresh via update is allowed).
  assert.equal(second.counts.create, 1);
  assert.equal(second.counts.conflict, 0);
  assert.equal(second.counts.failed, 0);
  assert.equal(store.size, 3);
  const walkObjects = [...store.values()].filter((object) => object.propsJson.activity === "walk");
  assert.equal(walkObjects.length, 1, "the shared activity must not duplicate");
  assert.equal(walkObjects[0].id, walkIdBefore, "the shared activity keeps its object id");
});

test("a re-export with edited metadata updates the same object, never duplicates", () => {
  const root = JSON.parse(EXPORT_TEXT);
  // Metadata edit only: same startTime + sportType (the identity), new timeZone.
  const walkEntry = { ...root[1], timeZone: "+0500" };
  const { store, context } = harness();
  const first = localRun(context, EXPORT_TEXT);
  assert.equal(first.ok, true, first.error);
  assert.equal(first.counts.create, 2);
  const idsBefore = [...store.keys()].sort();
  const second = localRun(context, JSON.stringify([root[0], walkEntry]), {
    fileName: "reexport.json",
  });
  assert.equal(second.ok, true, second.error);
  // Same identity (startTime + sportType), edited metadata -> converges onto
  // the same objects (update), never duplicates.
  assert.equal(second.counts.create, 0);
  assert.equal(second.counts.conflict, 0);
  assert.equal(second.counts.failed, 0);
  assert.deepEqual([...store.keys()].sort(), idsBefore, "same object ids after the edit");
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
  const changed = EXPORT_TEXT.replace("2640000", "2700000");
  const second = localRun(context, changed);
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

test("Node-path-only file quirks are refused honestly in-node", () => {
  const { store, calls, context } = harness();
  const quirk = localRun(context, QUIRK_TEXT);
  assert.equal(quirk.ok, false);
  assert.match(quirk.error, /not readable JSON in-node/);
  const attribute = localRun(context, ATTRIBUTE_TEXT);
  assert.equal(attribute.ok, false);
  assert.match(attribute.problems.join(" "), /totalTime is missing/);
  assert.equal(store.size, 0);
  assert.equal(calls.filter((call) => call.op === "objects.upsert").length, 0);
});

test("bad input is reported, nothing is written", () => {
  const { store, calls, context } = harness();
  const cases = [
    ["", /not readable JSON in-node/],
    ["{}", /root is not an array/],
    [JSON.stringify([{ sportType: 4, startTime: START_RUN }]), /totalTime is missing/],
    [JSON.stringify([{ sportType: 4, startTime: 120, totalTime: 1000 }]), /plausible/],
    [
      JSON.stringify([{ sportType: "run", startTime: START_RUN, totalTime: 1000 }]),
      /cannot be imported/,
    ],
  ];
  for (const [text, pattern] of cases) {
    const result = localRun(context, text);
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

test("the inline digest matches SHA-256 prefix (pinned vectors)", () => {
  const { context } = harness();
  const vectors = [
    ["", "e3b0c44298fc1c149afbf4c8996fb924"],
    ["abc", "ba7816bf8f01cfea414140de5dae2223"],
    [`${START_RUN}\u00004`, "ebd0349711c7b8666482720cadd1c1ac"],
    ["Привет, мир", "2a2e76364df5ab8f0441d9c88bf7688f"],
  ];
  for (const [input, expected] of vectors) {
    assert.equal(context.digestOf(input), expected, `vector ${JSON.stringify(input)}`);
  }
});

test("cloud sync mode refuses cleanly when account is not connected", () => {
  const { context } = harness();
  const result = runMain(context, { mode: "sync" });
  assert.equal(result.ok, false);
  assert.equal(result.mode, "sync");
  assert.match(result.error, /не подключён/i);
});

test("cloud sync mode ingests dry-fact legacy and point streams and skips archive and derived streams", () => {
  const account = "a".repeat(64);
  const store = makeStore();
  const calls = [];
  const kv = new Map();
  const seenPaths = [];
  const seenIngest = [];
  const mock = makeMockMundus({
    store,
    permissions: manifest.permissions,
    connectorId: manifest.id,
    calls,
    kv,
    authInfo: {
      id: "huawei-health",
      connected: true,
      account,
      dataOrigin: "sportdata-dre.things.dbankcloud.com",
      siteId: 7,
    },
    httpPost: (req) => {
      seenPaths.push(req.path);
      seenIngest.push(req.ingest && req.ingest.stream);
      if (req.path === "common/getSyncVersions") {
        const versions = req.params.syncKeys.map((k, idx) => ({
          type: k.type,
          version: idx === 0 ? 10 : 0,
        }));
        return { resultCode: 0, body: { resultCode: 0, versions }, size: 128 };
      }
      const cursor = req.params.version;
      return {
        resultCode: 0,
        currentVersion: 10,
        count: cursor === 0 ? 3 : 0,
        metricsWritten: cursor === 0 ? 5 : 0,
        objectsWritten: cursor === 0 ? 1 : 0,
        size: 1024,
      };
    },
  });
  const { context } = loadEntry(entryPath, mock.mundus);
  const first = runMain(context, { mode: "sync" });
  assert.equal(first.ok, true, first.error);
  assert.equal(first.mode, "sync");
  assert.equal(first.account, account);
  assert.equal(first.streamsSynced, 2);
  assert.equal(first.pagesSynced, 4);
  assert.equal(first.metricsWritten, 10);
  assert.equal(first.objectsWritten, 2);
  assert.equal(first.recordsCount, 6);
  assert.ok(seenPaths.includes("sport/getSportsDataByVersion"));
  assert.ok(seenPaths.includes("health/getHealthDataByVersion"));
  assert.ok(!seenPaths.includes("sequence/getSampleSequenceByVersion"));
  assert.ok(!seenPaths.includes("health/getHealthStatisticsByVersion"));
  assert.ok(!seenPaths.includes("report/getPersonalReport"));
  assert.ok(seenIngest.includes("legacy-1"));
  assert.ok(seenIngest.includes("point-10002"));
  assert.ok(kv.has(`mundus.connector.huawei-health.v2.${account}.last_success`));
  // Second run skips streams whose checkpoint already reached target version.
  const second = runMain(context, { mode: "sync" });
  assert.equal(second.ok, true, second.error);
  assert.equal(second.pagesSynced, 0);
});
