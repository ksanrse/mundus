// Streaming tests for the in-node hevy entry under contract v4 (variant Б,
// two-phase import). The harness reuses one node:vm context per session,
// exactly like the host's load_entry once + call_main per window, and
// simulates the import-session host around the entry:
// - phase 1: stream windows; the entry stages per-row records through
//   mundus.import.stage into a spool (gated by the objects.upsert permission);
// - the host groups spool records by identityKey (first-appearance order,
//   file order within an identity — A,B,A rows merge into ONE group);
// - phase 2: group windows via main({group:{...}}), rows possibly split
//   across windows; the entry answers {ok, decision, upsert?, item?};
// - publish: every upsert is validated like connector_writes.rs and ALL are
//   applied as one atomic batch (the receipt reads data.applied); the finish
//   answer mirrors connector_import_publish.rs compose_finish_answer — the
//   done result plus host-aggregated decision counts (created/updated/...),
//   items capped at 200 with totalItems, and applied — so chunked == one-shot
//   compares the store, the normalized counts and the items. Any phase error
//   discards the spool: published ZERO.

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

// Compact valid export: two workouts (Push has two sets), one quoted cell
// with a comma. Metric columns, ISO-like timestamps.
const CSV = [
  "title,start_time,end_time,exercise_title,set_index,weight_kg,reps",
  'Push,2024-03-15 07:32:00,2024-03-15 08:00:00,"Bench, wide",1,80,5',
  "Push,2024-03-15 07:32:00,2024-03-15 08:00:00,Bench,2,80,5",
  "Run,2024-03-16 09:00:00,2024-03-16 09:30:00,Treadmill,1,0,1",
].join("\n");

// CRLF endings, an escaped "" pair inside a quoted cell, and a quoted cell
// whose embedded CRLF must NOT end the record.
const TRICKY =
  "title,start_time,end_time,exercise_title,set_index,weight_kg,reps,description\r\n" +
  'Push,2024-03-15 07:32:00,2024-03-15 08:00:00,"Bench ""wide"", incline",1,80,5,"first line\r\n' +
  'second, line"\r\n' +
  "Push,2024-03-15 07:32:00,2024-03-15 08:00:00,Bench,2,80,5,plain\r\n" +
  "Run,2024-03-16 09:00:00,2024-03-16 09:30:00,Treadmill,1,0,1,z";

// --- simulated import-session host -------------------------------------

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

function streamCall(context, seq, text, done, fileName = "w.csv", totalBytes = text.length) {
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

// Group spool records by identityKey: first-appearance group order, file
// order within an identity (host memory, not VM).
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

// Publish: validate every envelope like connector_writes.rs, then apply ALL
// in one atomic batch (all-or-nothing); the receipt answers data.applied.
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

function oneShot(session, text, fileName = "workouts.csv") {
  return runMain(session.context, { fileName, text });
}

// Deterministic store comparison (createdAt/updatedAt timestamps excluded).
function storeSignature(store) {
  return [...store.values()]
    .map((o) => ({
      id: o.id,
      typeId: o.typeId,
      title: o.title,
      propsJson: o.propsJson,
      contentJson: o.contentJson,
    }))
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

// Split at code-point boundaries — the host guarantees UTF-8-safe windows.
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
  const baseline = oneShot(base, CSV);
  assert.equal(baseline.ok, true, baseline.error);
  assert.equal(baseline.counts.create, 2);
  for (let point = 1; point < CSV.length; point += 1) {
    const session = makeSession();
    const { answer } = runSession(session, splitAt(CSV, point), "workouts.csv");
    assertSameImport(answer, baseline, session.store, base.store, `split at ${point}`);
  }
  const single = makeSession();
  const { answer } = runSession(single, [CSV], "workouts.csv");
  assertSameImport(answer, baseline, single.store, base.store, "single window");
});

test("char-by-char windows parse CRLF, quoted newlines and escaped quotes identically", () => {
  const base = makeSession();
  const baseline = oneShot(base, TRICKY);
  assert.equal(baseline.ok, true, baseline.error);
  const push = [...base.store.values()].find((o) => o.title === "Push");
  assert.ok(push.contentJson.hevy.rows[1].includes("first line\r\nsecond, line"));
  assert.ok(push.contentJson.hevy.rows[1].includes('Bench "wide", incline'));
  for (const size of [1, 2, 3, 7, 64]) {
    const session = makeSession();
    const { answer } = runSession(session, windowsOf(TRICKY, size), "workouts.csv");
    assertSameImport(answer, baseline, session.store, base.store, `window size ${size}`);
  }
});

test("multibyte characters split across windows parse identically", () => {
  const text = CSV.replaceAll("Push", "Жим 💪").replaceAll("Run", "Бег");
  const base = makeSession();
  const baseline = oneShot(base, text);
  assert.equal(baseline.ok, true, baseline.error);
  for (const size of [1, 2, 5, 31]) {
    const session = makeSession();
    const { answer } = runSession(session, windowsOf(text, size), "workouts.csv");
    assertSameImport(answer, baseline, session.store, base.store, `window size ${size}`);
    assert.equal(session.store.size, 2, `window size ${size}`);
  }
});

test("a BOM at the file start is stripped at any window split", () => {
  const text = "\uFEFF" + CSV;
  const base = makeSession();
  const baseline = oneShot(base, text);
  assert.equal(baseline.ok, true, baseline.error);
  for (const point of [1, 2, 5, 40]) {
    const session = makeSession();
    const { answer } = runSession(session, splitAt(text, point), "workouts.csv");
    assertSameImport(answer, baseline, session.store, base.store, `split at ${point}`);
  }
});

test("a re-sent seq is a no-op and post-done calls replay the cached result", () => {
  const session = makeSession();
  const windows = windowsOf(CSV, 40);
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
  assert.deepEqual(phase1.counts, { rows: 3 });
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
  const first = runSession(makeSession(store), windowsOf(CSV, 50), "a.csv");
  assert.equal(first.answer.ok, true, first.answer.error);
  assert.equal(first.answer.counts.created, 2);
  const idsBefore = [...store.keys()].sort();
  const second = runSession(makeSession(store), windowsOf(CSV, 17), "b.csv");
  assert.equal(second.answer.ok, true, second.answer.error);
  // A different fileName rides in content, so the re-import converges as
  // updates on the same ids — never duplicates.
  assert.deepEqual(second.answer.counts, { rows: 3, updated: 2 });
  assert.deepEqual([...store.keys()].sort(), idsBefore);
  const lines = CSV.split("\n");
  const swim = "Swim,2024-03-17 10:00:00,2024-03-17 10:45:00,Laps,1,0,1";
  const overlap = [lines[0], lines[1], lines[2], swim].join("\n");
  const third = runSession(makeSession(store), windowsOf(overlap, 23), "c.csv");
  assert.equal(third.answer.ok, true, third.answer.error);
  assert.deepEqual(third.answer.counts, { rows: 3, updated: 1, created: 1 });
  assert.equal(store.size, 3);
  for (const id of idsBefore) assert.ok(store.has(id), `shared object ${id} kept`);
});

test("a stream ending inside a quoted cell is refused, nothing is published", () => {
  const session = makeSession();
  const { answer, published } = runSession(session, windowsOf(CSV + '\n"unclosed', 30), "w.csv");
  assert.equal(answer.ok, false);
  assert.match(answer.error, /quoted cell/);
  assert.equal(published, 0);
  assert.equal(session.store.size, 0);
  assert.equal(session.spool.length, 0, "the host discards the staged rows");
});

test("streaming stages enforce the manifest permission with the SDK's stable message", () => {
  const session = makeSession(makeStore(), ["objects.list"]);
  const { answer, published } = runSession(session, windowsOf(CSV, 60), "w.csv");
  assert.equal(answer.ok, false);
  assert.match(answer.error, /has not declared permission "objects\.upsert"/);
  assert.equal(published, 0);
  assert.equal(session.store.size, 0);
  assert.equal(session.spool.length, 0);
});

test("a one-shot run on the same VM does not disturb an open stream session", () => {
  const session = makeSession();
  const windows = windowsOf(CSV, 50);
  assert.equal(streamCall(session.context, 0, windows[0], false, "s.csv").ok, true);
  const solo = oneShot(session, CSV, "solo.csv");
  assert.equal(solo.ok, true, solo.error);
  assert.equal(solo.counts.create, 2);
  assert.equal(session.store.size, 2);
  for (let seq = 1; seq < windows.length; seq += 1) {
    streamCall(session.context, seq, windows[seq], false, "s.csv");
  }
  const phase1 = streamCall(session.context, windows.length, "", true, "s.csv");
  const { answer } = completeSession(session, phase1);
  assert.equal(answer.ok, true, answer.error);
  // fileName rides in content, so the shared workouts converge as updates.
  assert.deepEqual(answer.counts, { rows: 3, updated: 2 });
  assert.equal(session.store.size, 2);
});

test("an empty done window flushes a trailing undecided CR", () => {
  const text = CSV.split("\n").join("\r\n");
  const cut = text.indexOf("\r\n") + 1;
  const session = makeSession();
  const name = "workouts.csv";
  assert.equal(streamCall(session.context, 0, text.slice(0, cut), false, name).ok, true);
  assert.equal(streamCall(session.context, 1, text.slice(cut), false, name).ok, true);
  const phase1 = streamCall(session.context, 2, "", true, name);
  const { answer } = completeSession(session, phase1);
  const base = makeSession();
  const baseline = oneShot(base, text);
  assertSameImport(answer, baseline, session.store, base.store, "trailing CR");
});

test("remote activation on a VM with an open stream still answers ready", () => {
  const session = makeSession();
  const windows = windowsOf(CSV, 50);
  streamCall(session.context, 0, windows[0], false, "s.csv");
  const callsBefore = session.calls.length;
  assert.deepEqual(runMain(session.context, undefined), {
    status: "ready",
    connector: "hevy",
    version: manifest.version,
  });
  assert.equal(session.calls.length, callsBefore, "activation must not call the SDK");
});

test("A,B,A rows inside one CSV merge into two workouts, A keeping both set blocks", () => {
  const lines = CSV.split("\n");
  const aba = [lines[0], lines[1], lines[3], lines[2]].join("\n");
  const session = makeSession();
  const { answer, published, decisions } = runSession(session, windowsOf(aba, 25), "aba.csv", 1);
  assert.equal(answer.ok, true, answer.error);
  assert.deepEqual(answer.counts, { rows: 3, created: 2 });
  assert.equal(published, 2);
  assert.equal(session.store.size, 2);
  const push = [...session.store.values()].find((o) => o.title === "Push");
  const sets = push.propsJson.exercises.reduce((n, e) => n + e.sets.length, 0);
  assert.equal(sets, 2, "both A blocks merged into one workout");
  assert.equal(push.contentJson.hevy.rows.length, 3, "header plus both A row blocks");
  const staged = session.calls.filter((c) => c.op === "import.stage").map((c) => c.params);
  assert.equal(staged.length, 3);
  assert.equal(new Set(staged.map((r) => r.identityKey)).size, 2);
  assert.equal(decisions.length, 2);
});

test("phase 1 stages one record per row; phase 2 answers carry decision, upsert, item", () => {
  const session = makeSession();
  const { answer, decisions } = runSession(session, windowsOf(CSV, 50), "w.csv");
  assert.equal(answer.ok, true, answer.error);
  const staged = session.calls.filter((c) => c.op === "import.stage").map((c) => c.params);
  assert.equal(staged.length, 3);
  assert.deepEqual(
    staged.map((r) => r.seq),
    [0, 1, 2],
  );
  assert.equal(staged[0].identityKey, "Push\u00002024-03-15 07:32:00");
  assert.equal(staged[2].identityKey, "Run\u00002024-03-16 09:00:00");
  assert.equal(staged[0].payload.exerciseTitle, "Bench, wide");
  assert.equal(staged[0].payload.setIndex, 1);
  assert.ok(staged[0].payload.start.iso.endsWith("Z"));
  assert.equal(decisions.length, 2);
  for (const d of decisions) {
    assert.equal(d.decision, "create");
    assert.match(d.upsert.id, /^hevy-workout-[0-9a-f]{16}$/);
    assert.equal(d.upsert.typeId, "core.workout");
    assert.deepEqual(Object.keys(d.item).sort(), ["action", "id", "reason", "title"]);
  }
});

test("a staged update preserves a user-side rename", () => {
  const store = makeStore();
  const first = runSession(makeSession(store), windowsOf(CSV, 50), "a.csv");
  assert.equal(first.answer.ok, true, first.answer.error);
  const target = [...store.values()].find((o) => o.title === "Push");
  store.set(target.id, { ...target, title: "Renamed by user" });
  const changed = CSV.replace("1,80,5", "1,82.5,5");
  const second = runSession(makeSession(store), windowsOf(changed, 50), "a.csv");
  assert.equal(second.answer.ok, true, second.answer.error);
  assert.deepEqual(second.answer.counts, { rows: 3, updated: 1, skipped: 1 });
  const decision = second.decisions.find((d) => d.item.id === target.id);
  assert.equal(decision.upsert.title, "Renamed by user");
  assert.equal(store.get(target.id).title, "Renamed by user");
});

test("a phase-2 refusal publishes nothing, even for groups already decided", () => {
  const lines = CSV.split("\n");
  const pull = lines[1].replace("Push", "Pull").replace("08:00:00", "08:30:00");
  const clash = [lines[0], lines[1], pull].join("\n");
  const session = makeSession();
  const { answer, published } = runSession(session, windowsOf(clash, 40), "clash.csv");
  assert.equal(answer.ok, false);
  assert.match(answer.error + " " + answer.problems.join(" "), /shares its start time/);
  assert.equal(published, 0);
  assert.equal(session.store.size, 0, "the first group's upsert is never published");
  const base = makeSession();
  assert.deepEqual(answer, oneShot(base, clash, "clash.csv"));
});
