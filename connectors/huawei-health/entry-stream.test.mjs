// Streaming tests for the in-node huawei-health entry under contract v4
// (variant Б, two-phase import). One node:vm context per session, like the
// host's load_entry once + call_main per window, with the import-session host
// simulated around the entry: phase 1 stages per-activity records through
// mundus.import.stage (gated by objects.upsert); the host groups spool records
// by identityKey (first-appearance order, file order within an identity);
// phase 2 group windows answer {ok, decision, upsert?, item?}; publish applies
// ALL upserts as one atomic batch (receipt data.applied); the finish answer
// mirrors compose_finish_answer (done result + host decision counts +
// items capped 200 + totalItems + applied), so chunked == one-shot compares
// the store, the normalized counts and the items. Any phase error discards
// the spool: published ZERO.

import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import path from "node:path";
import test from "node:test";
import {
  loadEntry,
  makeMockMundus,
  makeStore,
  runMain,
  validateWriteParams,
} from "../lib/entry-harness.mjs";
const here = path.resolve(import.meta.dirname);
const entryPath = path.join(here, "entry.js");
const manifest = JSON.parse(readFileSync(path.join(here, "connector.json"), "utf8"));

const START_RUN = 1710466320000; // 2024-03-15T07:32:00.000Z
const START_WALK = 1710552000000; // 2024-03-16T09:20:00.000Z
// Day-grouped entry plus a flat entry whose summary travels as a JSON string.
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
// Escapes inside strings (summaryData carries \"), nesting (motionPathData),
// multibyte text, and CRLF whitespace between tokens.
const TRICKY_TEXT = JSON.stringify(
  [
    {
      recordDay: 20240315,
      motionPathData: [
        {
          sportType: 4,
          startTime: START_RUN,
          totalTime: 2640000,
          note: 'quote " backslash \\ unicode Привет 💪',
        },
      ],
    },
    {
      sportType: 5,
      startTime: START_WALK,
      summaryData: JSON.stringify({ totalTime: 1800000, note: 'a "quoted" value' }),
    },
  ],
  null,
  2,
).replace(/\n/g, "\r\n");
// --- simulated import-session host (same shape as the hevy suite) ---------
function makeSession(store = makeStore(), permissions = manifest.permissions) {
  const calls = [];
  const mock = makeMockMundus({ store, permissions, connectorId: manifest.id, calls });
  const spool = [];
  mock.mundus.import = {
    stage: (record) => {
      if (!permissions.includes("objects.upsert")) {
        throw new Error(`connector "${manifest.id}" has not declared permission "objects.upsert"`);
      }
      calls.push({ op: "import.stage", params: JSON.parse(JSON.stringify(record)) });
      spool.push(JSON.parse(JSON.stringify(record)));
      return { ok: true, staged: 1 };
    },
  };
  const { context } = loadEntry(entryPath, mock.mundus);
  return { store, calls, spool, context };
}

function streamCall(context, seq, text, done, fileName = "e.json", totalBytes = text.length) {
  return runMain(context, { stream: { seq, text, done, fileName, totalBytes } });
}

// The host feed pattern (connector_import.rs chunk + finish): every chunk
// window goes with done:false, then finish feeds ONE separate done window
// with empty text and seq = nextSeq.
function feedPhase1(session, windows, fileName) {
  const totalBytes = windows.reduce((n, text) => n + text.length, 0);
  windows.forEach((text, seq) => {
    streamCall(session.context, seq, text, false, fileName, totalBytes);
  });
  return streamCall(session.context, windows.length, "", true, fileName, totalBytes);
}

function groupSpool(spool) {
  const groups = new Map();
  for (const record of spool) {
    if (!groups.has(record.identityKey)) groups.set(record.identityKey, []);
    groups.get(record.identityKey).push(record.payload);
  }
  return [...groups.entries()].map(([identityKey, rows], groupIndex) => ({
    identityKey,
    rows,
    groupIndex,
    groupCount: groups.size,
  }));
}

function runPhase2(context, groups, perWindow) {
  const publish = [];
  for (const g of groups) {
    for (let i = 0; i < g.rows.length; i += perWindow) {
      const rows = g.rows.slice(i, i + perWindow);
      const done = i + perWindow >= g.rows.length;
      const group = { identityKey: g.identityKey, rows, done };
      group.groupIndex = g.groupIndex;
      group.groupCount = g.groupCount;
      const answer = runMain(context, { group });
      if (answer.ok !== true) return { error: answer };
      if (done) publish.push(answer);
    }
  }
  return { publish };
}

function publishBatch(store, publish) {
  const stored = publish.filter((a) => a.upsert).map((a) => validateWriteParams(a.upsert));
  for (const object of stored) store.set(object.id, JSON.parse(JSON.stringify(object)));
  return { ok: true, applied: stored.length };
}

function normalizeError(error) {
  return {
    ok: false,
    connector: error.connector,
    error: error.error,
    problems: error.problems || [],
    counts: null,
    items: [],
  };
}
// The host finish answer (connector_import_publish.rs compose_finish_answer):
// the entry's done-result keys plus the host-aggregated decision counts, the
// publish-spool items capped at 200 with the full totalItems, and applied.
const DECISION_COUNT_KEY = {
  create: "created",
  update: "updated",
  skip: "skipped",
  conflict: "conflicts",
  failed: "failed",
};
function finishAnswer(done, publish, applied) {
  const answer = { ...done, ok: true };
  const counts = { ...(done.counts || {}) };
  const items = [];
  for (const a of publish) {
    const key = DECISION_COUNT_KEY[a.decision];
    counts[key] = (counts[key] || 0) + 1;
    if (a.item) items.push(a.item);
  }
  answer.counts = counts;
  answer.items = items.slice(0, 200);
  answer.totalItems = items.length;
  answer.applied = applied;
  return answer;
}
function completeSession(session, phase1, perWindow = Infinity) {
  if (phase1.ok !== true) {
    session.spool.length = 0;
    return { answer: phase1, published: 0, decisions: [] };
  }
  const phase2 = runPhase2(session.context, groupSpool(session.spool), perWindow);
  session.spool.length = 0;
  if (phase2.error) return { answer: normalizeError(phase2.error), published: 0, decisions: [] };
  let receipt;
  try {
    receipt = publishBatch(session.store, phase2.publish);
  } catch (error) {
    const answer = { ok: false, connector: phase1.connector, error: String(error.message) };
    return { answer: normalizeError(answer), published: 0, decisions: [] };
  }
  return {
    answer: finishAnswer(phase1, phase2.publish, receipt.applied),
    published: phase2.publish.length,
    decisions: phase2.publish,
  };
}
function runSession(session, windows, fileName, perWindow) {
  return completeSession(session, feedPhase1(session, windows, fileName), perWindow);
}

function oneShot(session, text, fileName = "export.json") {
  return runMain(session.context, { fileName, text });
}

function storeSignature(store) {
  return [...store.values()]
    .map((o) => {
      const { id, typeId, title, propsJson, contentJson } = o;
      return { id, typeId, title, propsJson, contentJson };
    })
    .sort((a, b) => (a.id < b.id ? -1 : 1));
}

// chunked == one-shot: the raw answer JSON cannot match — the host composes
// the streaming finish answer from the done result plus its own aggregated
// decision keys, totalItems and applied — so the comparison is the store,
// the normalized decision counts and the items.
const LEGACY_COUNT_KEY = {
  created: "create",
  updated: "update",
  skipped: "skip",
  conflicts: "conflict",
  failed: "failed",
};

function normalizedCounts(answer) {
  // The one-shot counts carry the full legacy vocabulary zero-initialized;
  // the host-aggregated counts carry only the decisions that occurred.
  const counts = { create: 0, update: 0, skip: 0, conflict: 0, failed: 0 };
  for (const [key, value] of Object.entries(answer.counts)) {
    if (key !== "rows") counts[LEGACY_COUNT_KEY[key] || key] = value;
  }
  return counts;
}

function assertSameImport(answer, baseline, store, baseStore, message) {
  assert.deepEqual(storeSignature(store), storeSignature(baseStore), message);
  assert.deepEqual(normalizedCounts(answer), baseline.counts, message);
  assert.deepEqual(answer.items, baseline.items, message);
  assert.equal(answer.totalItems, baseline.items.length, message);
  assert.equal(answer.applied, baseline.counts.create + baseline.counts.update, message);
}

function windowsOf(text, size) {
  const points = Array.from(text);
  const windows = [];
  for (let i = 0; i < points.length; i += size) {
    windows.push(points.slice(i, i + size).join(""));
  }
  if (windows.length === 0) windows.push("");
  return windows;
}

function splitAt(text, point) {
  return [text.slice(0, point), text.slice(point)];
}

test("chunked import equals one-shot at every single split position", () => {
  const base = makeSession();
  const baseline = oneShot(base, EXPORT_TEXT);
  assert.equal(baseline.ok, true, baseline.error);
  assert.equal(baseline.counts.create, 2);
  for (let point = 1; point < EXPORT_TEXT.length; point += 1) {
    const session = makeSession();
    const { answer } = runSession(session, splitAt(EXPORT_TEXT, point), "export.json");
    assertSameImport(answer, baseline, session.store, base.store, `split at ${point}`);
  }
  const single = makeSession();
  const { answer } = runSession(single, [EXPORT_TEXT], "export.json");
  assertSameImport(answer, baseline, single.store, base.store, "single window");
});

test("char-by-char windows parse escapes, nesting and CRLF whitespace identically", () => {
  const base = makeSession();
  const baseline = oneShot(base, TRICKY_TEXT);
  assert.equal(baseline.ok, true, baseline.error);
  assert.equal(baseline.counts.create, 2);
  for (const size of [1, 2, 3, 7, 64]) {
    const session = makeSession();
    const { answer } = runSession(session, windowsOf(TRICKY_TEXT, size), "export.json");
    assertSameImport(answer, baseline, session.store, base.store, `window size ${size}`);
  }
});

test("a BOM at the file start is stripped at any window split", () => {
  const text = "\uFEFF" + EXPORT_TEXT;
  const base = makeSession();
  const baseline = oneShot(base, text);
  assert.equal(baseline.ok, true, baseline.error);
  for (const point of [1, 2, 5, 40]) {
    const session = makeSession();
    const { answer } = runSession(session, splitAt(text, point), "export.json");
    assertSameImport(answer, baseline, session.store, base.store, `split at ${point}`);
  }
});

test("an empty export array refuses identically one-shot and chunked", () => {
  const base = makeSession();
  const baseline = oneShot(base, "[ ]");
  assert.equal(baseline.ok, false);
  assert.match(baseline.error, /no activity/);
  const session = makeSession();
  const { answer, published } = runSession(session, windowsOf("[ ]", 1), "export.json");
  assert.deepEqual(answer, baseline);
  assert.equal(published, 0);
  assert.equal(session.store.size, 0);
});

test("a re-sent seq is a no-op and post-done calls replay the cached result", () => {
  const session = makeSession();
  const windows = windowsOf(EXPORT_TEXT, 60);
  assert.equal(streamCall(session.context, 0, windows[0], false).ok, true);
  const stagedBefore = session.spool.length;
  const resent = streamCall(session.context, 0, "garbage", false);
  assert.equal(resent.ok, true);
  assert.equal(session.spool.length, stagedBefore, "a re-sent seq must not stage twice");
  for (let seq = 1; seq < windows.length; seq += 1) {
    streamCall(session.context, seq, windows[seq], false);
  }
  const phase1 = streamCall(session.context, windows.length, "", true);
  assert.equal(phase1.ok, true, phase1.error);
  assert.deepEqual(phase1.counts, { rows: 2 });
  const { answer } = completeSession(session, phase1);
  assert.equal(answer.counts.created, 2);
  assert.equal(session.store.size, 2);
  const callsAfter = session.calls.length;
  const replay = streamCall(session.context, 99, "more", true);
  assert.deepEqual(replay, phase1);
  assert.equal(session.calls.length, callsAfter, "replay must not touch the SDK");
});

test("chunked re-import and overlapping exports converge: no duplicates", () => {
  const store = makeStore();
  const first = runSession(makeSession(store), windowsOf(EXPORT_TEXT, 70), "a.json");
  assert.equal(first.answer.ok, true, first.answer.error);
  assert.deepEqual(first.answer.counts, { rows: 2, created: 2 });
  const idsBefore = [...store.keys()].sort();
  const second = runSession(makeSession(store), windowsOf(EXPORT_TEXT, 23), "b.json");
  assert.equal(second.answer.ok, true, second.answer.error);
  // A different fileName rides in content, so the re-import converges as
  // updates on the same ids — never duplicates.
  assert.deepEqual(second.answer.counts, { rows: 2, updated: 2 });
  assert.deepEqual([...store.keys()].sort(), idsBefore);
  const swim = JSON.stringify([
    JSON.parse(EXPORT_TEXT)[0],
    { sportType: 102, startTime: 1710633600000, totalTime: 1500000 },
  ]);
  const third = runSession(makeSession(store), windowsOf(swim, 31), "c.json");
  assert.equal(third.answer.ok, true, third.answer.error);
  assert.deepEqual(third.answer.counts, { rows: 2, updated: 1, created: 1 });
  assert.equal(store.size, 3);
  for (const id of idsBefore) assert.ok(store.has(id), `shared object ${id} kept`);
});

test("malformed exports are refused chunked, nothing is published", () => {
  const cases = [
    ["", /root is not an array|no activity/],
    ["{}", /root is not an array/],
    ["[1,2", /not closed|ends inside/],
    ['[{"sportType":4},]', /malformed separator|not readable JSON/],
    ["[] trailing", /unexpected text/],
    [EXPORT_TEXT.slice(0, -3), /not closed|ends inside/],
  ];
  for (const [text, pattern] of cases) {
    const session = makeSession();
    const { answer, published } = runSession(session, windowsOf(text, 5), "e.json");
    assert.equal(answer.ok, false, `expected refusal for ${JSON.stringify(text).slice(0, 40)}`);
    assert.match(answer.error + " " + (answer.problems || []).join(" "), pattern);
    assert.equal(published, 0);
    assert.equal(session.store.size, 0);
    assert.equal(session.spool.length, 0);
  }
});

test("streaming stages enforce the manifest permission with the SDK's stable message", () => {
  const session = makeSession(makeStore(), ["objects.list"]);
  const { answer, published } = runSession(session, windowsOf(EXPORT_TEXT, 80), "e.json");
  assert.equal(answer.ok, false);
  assert.match(answer.error, /has not declared permission "objects\.upsert"/);
  assert.equal(published, 0);
  assert.equal(session.store.size, 0);
});

test("a one-shot run on the same VM does not disturb an open stream session", () => {
  const session = makeSession();
  const windows = windowsOf(EXPORT_TEXT, 70);
  assert.equal(streamCall(session.context, 0, windows[0], false, "s.json").ok, true);
  const solo = oneShot(session, EXPORT_TEXT, "solo.json");
  assert.equal(solo.ok, true, solo.error);
  assert.equal(solo.counts.create, 2);
  assert.equal(session.store.size, 2);
  for (let seq = 1; seq < windows.length; seq += 1) {
    streamCall(session.context, seq, windows[seq], false, "s.json");
  }
  const phase1 = streamCall(session.context, windows.length, "", true, "s.json");
  const { answer } = completeSession(session, phase1);
  assert.equal(answer.ok, true, answer.error);
  // fileName rides in content, so the shared activities converge as updates.
  assert.deepEqual(answer.counts, { rows: 2, updated: 2 });
  assert.equal(session.store.size, 2);
});

test("remote activation on a VM with an open stream still answers ready", () => {
  const session = makeSession();
  const windows = windowsOf(EXPORT_TEXT, 70);
  streamCall(session.context, 0, windows[0], false, "s.json");
  const callsBefore = session.calls.length;
  assert.deepEqual(runMain(session.context, undefined), {
    status: "ready",
    connector: "huawei-health",
    version: manifest.version,
  });
  assert.equal(session.calls.length, callsBefore, "activation must not call the SDK");
});

test("phase 1 stages one record per activity with identityKey and parsed payload", () => {
  const session = makeSession();
  const { answer, decisions } = runSession(session, windowsOf(EXPORT_TEXT, 50), "e.json");
  assert.equal(answer.ok, true, answer.error);
  const staged = session.calls.filter((c) => c.op === "import.stage").map((c) => c.params);
  assert.equal(staged.length, 2);
  assert.deepEqual(
    staged.map((r) => r.seq),
    [0, 1],
  );
  assert.equal(staged[0].identityKey, `${START_RUN}\u00004`);
  assert.equal(staged[1].identityKey, `${START_WALK}\u00005`);
  assert.equal(staged[0].payload.label, "entry 1 activity 1");
  assert.equal(staged[0].payload.recordDay, 20240315);
  assert.equal(staged[0].payload.raw.sportType, 4);
  assert.equal(staged[1].payload.label, "entry 2");
  assert.equal(staged[1].payload.recordDay, null);
  assert.equal(decisions.length, 2);
  for (const d of decisions) {
    assert.equal(d.decision, "create");
    assert.match(d.upsert.id, /^huawei-health-workout-[0-9a-f]{16}$/);
    assert.equal(d.upsert.typeId, "core.workout");
  }
});

test("one wrapper element with two activities stages two records and two workouts", () => {
  const text = JSON.stringify([
    {
      recordDay: 20240315,
      motionPathData: [
        { sportType: 4, startTime: START_RUN, totalTime: 2640000 },
        { sportType: 5, startTime: START_WALK, totalTime: 1800000 },
      ],
    },
  ]);
  const session = makeSession();
  const { answer } = runSession(session, windowsOf(text, 40), "e.json");
  assert.equal(answer.ok, true, answer.error);
  assert.deepEqual(answer.counts, { rows: 2, created: 2 });
  assert.equal(session.store.size, 2);
  const staged = session.calls.filter((c) => c.op === "import.stage").map((c) => c.params);
  assert.equal(staged.length, 2);
  assert.equal(staged[0].payload.label, "entry 1 activity 1");
  assert.equal(staged[1].payload.label, "entry 1 activity 2");
});

test("a duplicate identity across elements is refused in phase 2, nothing published", () => {
  const root = JSON.parse(EXPORT_TEXT);
  const dup = JSON.stringify([root[1], root[1]]);
  const session = makeSession();
  const { answer, published } = runSession(session, windowsOf(dup, 40), "e.json");
  assert.equal(answer.ok, false);
  assert.match(answer.error + " " + answer.problems.join(" "), /duplicates/);
  assert.equal(published, 0);
  assert.equal(session.store.size, 0);
  const base = makeSession();
  assert.deepEqual(answer, oneShot(base, dup, "e.json"));
});

test("a staged update preserves a user-side rename", () => {
  const store = makeStore();
  const first = runSession(makeSession(store), windowsOf(EXPORT_TEXT, 50), "a.json");
  assert.equal(first.answer.ok, true, first.answer.error);
  const target = [...store.values()].find((o) => o.propsJson.activity === "run");
  store.set(target.id, { ...target, title: "Renamed by user" });
  const changed = EXPORT_TEXT.replace("2640000", "2700000");
  const second = runSession(makeSession(store), windowsOf(changed, 50), "a.json");
  assert.equal(second.answer.ok, true, second.answer.error);
  assert.deepEqual(second.answer.counts, { rows: 2, updated: 1, skipped: 1 });
  const decision = second.decisions.find((d) => d.item.id === target.id);
  assert.equal(decision.upsert.title, "Renamed by user");
  assert.equal(store.get(target.id).title, "Renamed by user");
});
