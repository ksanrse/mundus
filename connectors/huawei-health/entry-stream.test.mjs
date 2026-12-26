// Streaming (contract v3) tests for the in-node huawei-health entry: main
// receives {stream:{seq,text,done,fileName,totalBytes}} once per window on
// ONE persisted VM — the harness reuses the same node:vm context across
// calls, exactly like the host's load_entry once + call_main per window.
// Proves chunked == one-shot at every split position, JSON string-escape and
// nesting splits across windows, seq idempotency, post-done replay, and
// no-duplicate convergence when a chunked import is repeated.

import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import path from "node:path";
import test from "node:test";
import { loadEntry, makeMockMundus, makeStore, runMain } from "../lib/entry-harness.mjs";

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

function harness(store = makeStore(), permissions = manifest.permissions) {
  const calls = [];
  const mock = makeMockMundus({ store, permissions, connectorId: manifest.id, calls });
  const { context } = loadEntry(entryPath, mock.mundus);
  return { store, calls, context };
}

function oneShot(context, text, fileName = "export.json") {
  return runMain(context, { fileName, text });
}

// Feed every window on the SAME context; the last window carries done:true.
function streamRun(context, windows, fileName = "export.json") {
  let result;
  windows.forEach((text, seq) => {
    result = runMain(context, {
      stream: { seq, text, done: seq === windows.length - 1, fileName, totalBytes: text.length },
    });
  });
  return result;
}

// Split at code-point boundaries — the host guarantees UTF-8-safe windows.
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
  const baseline = oneShot(harness().context, EXPORT_TEXT);
  assert.equal(baseline.ok, true, baseline.error);
  assert.equal(baseline.counts.create, 2);
  for (let point = 1; point < EXPORT_TEXT.length; point += 1) {
    const { context, store } = harness();
    const result = streamRun(context, splitAt(EXPORT_TEXT, point));
    assert.deepEqual(result, baseline, `split at ${point}`);
    assert.equal(store.size, 2, `split at ${point}`);
  }
  const single = streamRun(harness().context, [EXPORT_TEXT]);
  assert.deepEqual(single, baseline);
});

test("char-by-char windows parse escapes, nesting and CRLF whitespace identically", () => {
  const baseline = oneShot(harness().context, TRICKY_TEXT);
  assert.equal(baseline.ok, true, baseline.error);
  assert.equal(baseline.counts.create, 2);
  for (const size of [1, 2, 3, 7, 64]) {
    const { context, store } = harness();
    const result = streamRun(context, windowsOf(TRICKY_TEXT, size));
    assert.deepEqual(result, baseline, `window size ${size}`);
    assert.equal(store.size, 2, `window size ${size}`);
  }
});

test("a BOM at the file start is stripped at any window split", () => {
  const text = "\uFEFF" + EXPORT_TEXT;
  const baseline = oneShot(harness().context, text);
  assert.equal(baseline.ok, true, baseline.error);
  for (const point of [1, 2, 5, 40]) {
    const { context } = harness();
    const result = streamRun(context, splitAt(text, point));
    assert.deepEqual(result, baseline, `split at ${point}`);
  }
});

test("an empty export array refuses identically one-shot and chunked", () => {
  const baseline = oneShot(harness().context, "[ ]");
  assert.equal(baseline.ok, false);
  assert.match(baseline.error, /no activity/);
  const chunked = streamRun(harness().context, windowsOf("[ ]", 1));
  assert.deepEqual(chunked, baseline);
});

test("a re-sent seq is a no-op and post-finish calls replay the cached result", () => {
  const { context, calls, store } = harness();
  const windows = windowsOf(EXPORT_TEXT, 60);
  const first = runMain(context, {
    stream: { seq: 0, text: windows[0], done: false, fileName: "e.json", totalBytes: 1 },
  });
  assert.equal(first.ok, true);
  const resent = runMain(context, {
    stream: { seq: 0, text: "garbage", done: false, fileName: "e.json", totalBytes: 7 },
  });
  assert.equal(resent.ok, true);
  let result;
  for (let seq = 1; seq < windows.length; seq += 1) {
    result = runMain(context, {
      stream: {
        seq,
        text: windows[seq],
        done: seq === windows.length - 1,
        fileName: "e.json",
        totalBytes: EXPORT_TEXT.length,
      },
    });
  }
  assert.equal(result.ok, true, result.error);
  assert.equal(result.counts.create, 2);
  assert.equal(store.size, 2);
  const callsAfterFinish = calls.length;
  const replay = runMain(context, {
    stream: { seq: 99, text: "more", done: true, fileName: "e.json", totalBytes: 4 },
  });
  assert.deepEqual(replay, result);
  assert.equal(calls.length, callsAfterFinish);
});

test("chunked re-import and overlapping exports converge: no duplicates", () => {
  const store = makeStore();
  const first = streamRun(harness(store).context, windowsOf(EXPORT_TEXT, 70), "a.json");
  assert.equal(first.ok, true, first.error);
  assert.equal(first.counts.create, 2);
  const idsBefore = [...store.keys()].sort();
  // Same content under a different file name, different windowing, new VM.
  const second = streamRun(harness(store).context, windowsOf(EXPORT_TEXT, 23), "b.json");
  assert.equal(second.ok, true, second.error);
  assert.equal(second.counts.create, 0);
  assert.equal(second.counts.conflict, 0);
  assert.equal(second.counts.failed, 0);
  assert.deepEqual([...store.keys()].sort(), idsBefore);
  assert.equal(store.size, 2);
  // Overlapping export: the shared run plus one new swim workout.
  const swim = JSON.stringify([
    JSON.parse(EXPORT_TEXT)[0],
    { sportType: 102, startTime: 1710633600000, totalTime: 1500000 },
  ]);
  const third = streamRun(harness(store).context, windowsOf(swim, 31), "c.json");
  assert.equal(third.ok, true, third.error);
  assert.equal(third.counts.create, 1);
  assert.equal(third.counts.conflict, 0);
  assert.equal(store.size, 3);
  for (const id of idsBefore) assert.ok(store.has(id), `shared object ${id} kept`);
});

test("malformed exports are refused chunked, nothing is written", () => {
  const cases = [
    ["", /root is not an array|no activity/],
    ["{}", /root is not an array/],
    ["[1,2", /not closed|ends inside/],
    ['[{"sportType":4},]', /malformed separator|not readable JSON/],
    ["[] trailing", /unexpected text/],
    [EXPORT_TEXT.slice(0, -3), /not closed|ends inside/],
  ];
  for (const [text, pattern] of cases) {
    const { context, store } = harness();
    const result = streamRun(context, windowsOf(text, 5));
    assert.equal(result.ok, false, `expected refusal for ${JSON.stringify(text).slice(0, 40)}`);
    assert.match(result.error + " " + (result.problems || []).join(" "), pattern);
    assert.equal(store.size, 0);
  }
});

test("streaming writes enforce manifest permissions exactly like one-shot", () => {
  const { context } = harness(makeStore(), ["objects.list"]);
  const result = streamRun(context, windowsOf(EXPORT_TEXT, 80));
  assert.equal(result.ok, true);
  assert.equal(result.counts.failed, 2);
  assert.match(result.items[0].reason, /has not declared permission "objects\.upsert"/);
});

test("a one-shot run on the same VM does not disturb an open stream session", () => {
  const { context, store } = harness();
  const windows = windowsOf(EXPORT_TEXT, 70);
  const opened = runMain(context, {
    stream: { seq: 0, text: windows[0], done: false, fileName: "s.json", totalBytes: 1 },
  });
  assert.equal(opened.ok, true);
  const solo = oneShot(context, EXPORT_TEXT, "solo.json");
  assert.equal(solo.ok, true, solo.error);
  assert.equal(solo.counts.create, 2);
  let result;
  for (let seq = 1; seq < windows.length; seq += 1) {
    result = runMain(context, {
      stream: {
        seq,
        text: windows[seq],
        done: seq === windows.length - 1,
        fileName: "s.json",
        totalBytes: EXPORT_TEXT.length,
      },
    });
  }
  assert.equal(result.ok, true, result.error);
  assert.equal(result.counts.create, 0);
  assert.equal(store.size, 2);
});

test("remote activation on a VM with an open stream still answers ready", () => {
  const { context, calls } = harness();
  const windows = windowsOf(EXPORT_TEXT, 70);
  runMain(context, {
    stream: { seq: 0, text: windows[0], done: false, fileName: "s.json", totalBytes: 1 },
  });
  const callsBefore = calls.length;
  assert.deepEqual(runMain(context, undefined), {
    status: "ready",
    connector: "huawei-health",
    version: manifest.version,
  });
  assert.equal(calls.length, callsBefore, "activation must not call the SDK");
});
