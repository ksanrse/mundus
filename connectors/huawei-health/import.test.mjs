// The Engine side: what the connector decides before a write, and what it
// will refuse to touch. A recording stub stands in for the Engine, so the
// suite needs no data dir and no running Engine.

import assert from "node:assert/strict";
import test from "node:test";
import { SOURCE } from "./canonical.mjs";
import { readExport } from "./export.mjs";
import { classify, formatReport, runImport, stableJson } from "./import.mjs";
import { buildWorkoutDrafts } from "./workout.mjs";

const START = Date.UTC(2024, 2, 15, 7, 32, 0);

/** One draft, built the way the CLI builds it. */
function draftAt(startTime, overrides = {}) {
  const entry = {
    sportType: 4,
    startTime,
    totalTime: 44 * 60 * 1000,
    totalDistance: 7000,
    totalCalories: 350000,
    ...overrides,
  };
  const source = readExport(JSON.stringify([entry]));
  assert.deepEqual(source.problems, []);
  return buildWorkoutDrafts(source.rows).drafts[0];
}

const draft = draftAt(START);

const stored = {
  typeId: "core.workout",
  typeVersion: "0.1.0",
  title: "Morning run",
  propsJson: { source: SOURCE, sourceId: "huawei-health:abc" },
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
  const foreignId = { ...mine, propsJson: { ...draft.props, sourceId: "huawei-health:other" } };
  assert.equal(classify({ draft, existing: foreignId }).action, "conflict");
});

test("an import writes creates and updates only, and reports every workout", async () => {
  const drafts = [draftAt(START), draftAt(START + 86400000), draftAt(START + 2 * 86400000)];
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

  const report = formatReport(result);
  assert.match(report, /create 1, update 1, skip 1, conflict 0/);
  assert.match(report, new RegExp(drafts[2].objectId));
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
