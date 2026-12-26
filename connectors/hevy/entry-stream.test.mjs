// Streaming (contract v3) tests for the in-node hevy entry: main receives
// {stream:{seq,text,done,fileName,totalBytes}} once per window on ONE
// persisted VM — the harness reuses the same node:vm context across calls,
// exactly like the host's load_entry once + call_main per window. Proves
// chunked == one-shot at every split position, quote/CRLF/escape/UTF-8
// splits across windows, seq idempotency, post-done replay, and
// no-duplicate convergence when a chunked import is repeated.

import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import path from "node:path";
import test from "node:test";
import { loadEntry, makeMockMundus, makeStore, runMain } from "../lib/entry-harness.mjs";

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

function harness(store = makeStore(), permissions = manifest.permissions) {
  const calls = [];
  const mock = makeMockMundus({ store, permissions, connectorId: manifest.id, calls });
  const { context } = loadEntry(entryPath, mock.mundus);
  return { store, calls, context };
}

function oneShot(context, text, fileName = "workouts.csv") {
  return runMain(context, { fileName, text });
}

// Feed every window on the SAME context; the last window carries done:true.
function streamRun(context, windows, fileName = "workouts.csv") {
  let result;
  windows.forEach((text, seq) => {
    result = runMain(context, {
      stream: { seq, text, done: seq === windows.length - 1, fileName, totalBytes: text.length },
    });
  });
  return result;
}

// Split at code-point boundaries — the host guarantees UTF-8-safe windows,
// so a window never starts or ends inside a multibyte character.
function windowsOf(text, size) {
  const points = Array.from(text);
  const windows = [];
  for (let i = 0; i < points.length; i += size) {
    windows.push(points.slice(i, i + size).join(""));
  }
  if (windows.length === 0) windows.push(""); // the host's empty final window
  return windows;
}

function splitAt(text, point) {
  return [text.slice(0, point), text.slice(point)];
}

test("chunked import equals one-shot at every single split position", () => {
  const baseline = oneShot(harness().context, CSV);
  assert.equal(baseline.ok, true, baseline.error);
  assert.equal(baseline.counts.create, 2);
  for (let point = 1; point < CSV.length; point += 1) {
    const { context, store } = harness();
    const result = streamRun(context, splitAt(CSV, point));
    assert.deepEqual(result, baseline, `split at ${point}`);
    assert.equal(store.size, 2, `split at ${point}`);
  }
  // A single done window through the stream path is the one-shot result too.
  const single = streamRun(harness().context, [CSV]);
  assert.deepEqual(single, baseline);
});

test("char-by-char windows parse CRLF, quoted newlines and escaped quotes identically", () => {
  const baselineHarness = harness();
  const baseline = oneShot(baselineHarness.context, TRICKY);
  assert.equal(baseline.ok, true, baseline.error);
  // The embedded CRLF inside the quoted description survives as cell content.
  const push = [...baselineHarness.store.values()].find((object) => object.title === "Push");
  assert.ok(push.contentJson.hevy.rows[1].includes("first line\r\nsecond, line"));
  assert.ok(push.contentJson.hevy.rows[1].includes('Bench "wide", incline'));
  for (const size of [1, 2, 3, 7, 64]) {
    const { context, store } = harness();
    const result = streamRun(context, windowsOf(TRICKY, size));
    assert.deepEqual(result, baseline, `window size ${size}`);
    assert.equal(store.size, 2, `window size ${size}`);
  }
});

test("multibyte characters split across windows parse identically", () => {
  const text = CSV.replaceAll("Push", "Жим 💪").replaceAll("Run", "Бег");
  const baseline = oneShot(harness().context, text);
  assert.equal(baseline.ok, true, baseline.error);
  for (const size of [1, 2, 5, 31]) {
    const { context, store } = harness();
    const result = streamRun(context, windowsOf(text, size));
    assert.deepEqual(result, baseline, `window size ${size}`);
    assert.equal(store.size, 2, `window size ${size}`);
  }
});

test("a BOM at the file start is stripped at any window split", () => {
  const text = "\uFEFF" + CSV;
  const baseline = oneShot(harness().context, text);
  assert.equal(baseline.ok, true, baseline.error);
  for (const point of [1, 2, 5, 40]) {
    const { context } = harness();
    const result = streamRun(context, splitAt(text, point));
    assert.deepEqual(result, baseline, `split at ${point}`);
  }
});

test("a re-sent seq is a no-op and post-finish calls replay the cached result", () => {
  const { context, calls, store } = harness();
  const windows = windowsOf(CSV, 40);
  const first = runMain(context, {
    stream: { seq: 0, text: windows[0], done: false, fileName: "w.csv", totalBytes: CSV.length },
  });
  assert.equal(first.ok, true);
  // Re-send seq 0 with different text: idempotent no-op, no state change.
  const resent = runMain(context, {
    stream: { seq: 0, text: "garbage", done: false, fileName: "w.csv", totalBytes: 7 },
  });
  assert.equal(resent.ok, true);
  let result;
  for (let seq = 1; seq < windows.length; seq += 1) {
    result = runMain(context, {
      stream: {
        seq,
        text: windows[seq],
        done: seq === windows.length - 1,
        fileName: "w.csv",
        totalBytes: CSV.length,
      },
    });
  }
  assert.equal(result.ok, true, result.error);
  assert.equal(result.counts.create, 2);
  assert.equal(store.size, 2);
  const callsAfterFinish = calls.length;
  // Post-finish calls replay the cached result and never touch the SDK.
  const replay = runMain(context, {
    stream: { seq: 99, text: "more", done: true, fileName: "w.csv", totalBytes: 4 },
  });
  assert.deepEqual(replay, result);
  assert.equal(calls.length, callsAfterFinish);
});

test("chunked re-import and overlapping exports converge: no duplicates", () => {
  const store = makeStore();
  const first = streamRun(harness(store).context, windowsOf(CSV, 50), "a.csv");
  assert.equal(first.ok, true, first.error);
  assert.equal(first.counts.create, 2);
  const idsBefore = [...store.keys()].sort();
  // Same content under a different file name, different windowing, new VM.
  const second = streamRun(harness(store).context, windowsOf(CSV, 17), "b.csv");
  assert.equal(second.ok, true, second.error);
  assert.equal(second.counts.create, 0);
  assert.equal(second.counts.conflict, 0);
  assert.equal(second.counts.failed, 0);
  assert.deepEqual([...store.keys()].sort(), idsBefore);
  assert.equal(store.size, 2);
  // Overlapping export: the shared Push rows plus one new Swim workout.
  const lines = CSV.split("\n");
  const overlap = [
    lines[0],
    lines[1],
    lines[2],
    "Swim,2024-03-17 10:00:00,2024-03-17 10:45:00,Laps,1,0,1",
  ].join("\n");
  const third = streamRun(harness(store).context, windowsOf(overlap, 23), "c.csv");
  assert.equal(third.ok, true, third.error);
  assert.equal(third.counts.create, 1);
  assert.equal(third.counts.conflict, 0);
  assert.equal(store.size, 3);
  for (const id of idsBefore) assert.ok(store.has(id), `shared object ${id} kept`);
});

test("a stream ending inside a quoted cell is refused, nothing is written", () => {
  const { context, store } = harness();
  const result = streamRun(context, windowsOf(CSV + '\n"unclosed', 30));
  assert.equal(result.ok, false);
  assert.match(result.error, /quoted cell/);
  assert.equal(store.size, 0);
});

test("streaming writes enforce manifest permissions exactly like one-shot", () => {
  const { context } = harness(makeStore(), ["objects.list"]);
  const result = streamRun(context, windowsOf(CSV, 60));
  assert.equal(result.ok, true);
  assert.equal(result.counts.failed, 2);
  assert.match(result.items[0].reason, /has not declared permission "objects\.upsert"/);
});

test("a one-shot run on the same VM does not disturb an open stream session", () => {
  const { context, store } = harness();
  const windows = windowsOf(CSV, 50);
  const opened = runMain(context, {
    stream: { seq: 0, text: windows[0], done: false, fileName: "s.csv", totalBytes: CSV.length },
  });
  assert.equal(opened.ok, true);
  // One-shot uses local state: a full independent import on the same VM.
  const solo = oneShot(context, CSV, "solo.csv");
  assert.equal(solo.ok, true, solo.error);
  assert.equal(solo.counts.create, 2);
  // The stream session continues and converges onto the same objects.
  let result;
  for (let seq = 1; seq < windows.length; seq += 1) {
    result = runMain(context, {
      stream: {
        seq,
        text: windows[seq],
        done: seq === windows.length - 1,
        fileName: "s.csv",
        totalBytes: CSV.length,
      },
    });
  }
  assert.equal(result.ok, true, result.error);
  assert.equal(result.counts.create, 0);
  assert.equal(store.size, 2);
});

test("an empty done window flushes a trailing undecided CR", () => {
  const text = CSV.split("\n").join("\r\n");
  const cut = text.indexOf("\r\n") + 1; // window 1 ends exactly at the first \r
  const { context, store } = harness();
  const first = runMain(context, {
    stream: { seq: 0, text: text.slice(0, cut), done: false, fileName: "w.csv" },
  });
  assert.equal(first.ok, true);
  const second = runMain(context, {
    stream: { seq: 1, text: text.slice(cut), done: false, fileName: "w.csv" },
  });
  assert.equal(second.ok, true);
  // The host's finish call may carry no new text: the pending record and the
  // undecided CR must still flush into the same result as one-shot.
  const done = runMain(context, {
    stream: { seq: 2, text: "", done: true, fileName: "w.csv" },
  });
  const baseline = oneShot(harness().context, text);
  assert.deepEqual(done, baseline);
  assert.equal(store.size, 2);
});

test("remote activation on a VM with an open stream still answers ready", () => {
  const { context, calls } = harness();
  const windows = windowsOf(CSV, 50);
  runMain(context, {
    stream: { seq: 0, text: windows[0], done: false, fileName: "s.csv", totalBytes: CSV.length },
  });
  const callsBefore = calls.length;
  assert.deepEqual(runMain(context, undefined), {
    status: "ready",
    connector: "hevy",
    version: manifest.version,
  });
  assert.equal(calls.length, callsBefore, "activation must not call the SDK");
});
