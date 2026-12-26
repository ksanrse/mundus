import { expect, open, test } from "nsh/test";
import type { App } from "nsh/test";
import { progressPercent, readWindow, safeWindowEnd } from "./connectorStream";
import type { PickedFile } from "./connectorFiles";

/**
 * The streaming import (contract v3) headless: pure unit tests for the UTF-8
 * window slicing and the progress math, then the UI flows against the probe
 * that simulates the bridge — chunk slicing correctness on a two-byte
 * Cyrillic file with an odd window (every window ends mid-character),
 * progress from the acks, cancel stops the transfer, resume continues from
 * the target's nextSeq, and the 512 MiB cap refuses before anything sends.
 */

/** Waits until some on-screen text contains the fragment (progress
 * subtitles embed the percent inside a longer string). */
const seen = (app: App, fragment: string) =>
  app.waitUntil(() => app.texts().some((t) => t.includes(fragment)));

const COUNTS = "Импортировано: 3 · Обновлено: 1 · Пропущено: 2";

test("safeWindowEnd never cuts a UTF-8 character and loses no bytes", () => {
  const text = "АБВГДЕЁЖЗИЙКЛМНОПРСТУФХЦЧШЩЪЫЬЭЮЯ abcdef 🚀🎉 завершающая строка";
  const bytes = new TextEncoder().encode(text);
  for (const window of [4, 5, 7, 8, 13]) {
    let offset = 0;
    let assembled = "";
    while (offset < bytes.length) {
      const buf = bytes.slice(offset, offset + window);
      const end = safeWindowEnd(buf);
      expect(end).toBeGreaterThan(0);
      assembled += new TextDecoder().decode(buf.subarray(0, end));
      offset += end;
    }
    expect(assembled).toBe(text);
  }
});

test("safeWindowEnd trims exactly the trailing partial sequence", () => {
  const enc = new TextEncoder();
  expect(safeWindowEnd(enc.encode("abc"))).toBe(3); // ASCII: complete
  expect(safeWindowEnd(enc.encode("я"))).toBe(2); // complete 2-byte char
  expect(safeWindowEnd(enc.encode("я").slice(0, 1))).toBe(0); // lone lead byte
  expect(safeWindowEnd(enc.encode("🚀"))).toBe(4); // complete 4-byte emoji
  expect(safeWindowEnd(enc.encode("🚀").slice(0, 3))).toBe(0); // partial emoji
  expect(safeWindowEnd(enc.encode("a🚀").slice(0, 4))).toBe(1); // "a" + partial emoji
  expect(safeWindowEnd(new Uint8Array(0))).toBe(0);
});

test("progressPercent floors, caps and guards a zero total", () => {
  expect(progressPercent(0, 100)).toBe(0);
  expect(progressPercent(50, 100)).toBe(50);
  expect(progressPercent(1, 3)).toBe(33);
  expect(progressPercent(100, 100)).toBe(100);
  expect(progressPercent(150, 100)).toBe(100);
  expect(progressPercent(10, 0)).toBe(0);
});

test("readWindow splits at character boundaries and loses no bytes", async () => {
  const text = "я".repeat(10); // 20 bytes, two per character
  const bytes = new TextEncoder().encode(text);
  const file: PickedFile = {
    name: "t.csv",
    size: bytes.length,
    readWindow: async (offset, length) => bytes.slice(offset, offset + length),
    readAll: async () => text,
  };
  const first = await readWindow(file, 0, 7);
  expect(first.nextOffset).toBe(6); // the 7th byte is a lead byte: trimmed
  expect(first.text).toBe("я".repeat(3));
  let offset = 0;
  let assembled = "";
  while (offset < bytes.length) {
    const window = await readWindow(file, offset, 7);
    assembled += window.text;
    offset = window.nextOffset;
  }
  expect(assembled).toBe(text);
});

/** Opens the probe, answers the list with both connectors installed and
 * selects the Мастерская remote on the Hevy card. */
async function openRemote() {
  const app = await open("./connectorRuntime.probe.tsx");
  await app.setViewport(1024, 700);
  await app.waitFor("text:probe-cmd: #1 connectors.list");
  await app.press("probe-ok");
  await app.press("Мастерская >> nth=0");
  await app.waitFor("Запуск на узле «Мастерская»");
  return app;
}

test("a file over 1 MiB streams: begin, one chunk ask per UTF-8-safe window, finish with counts", async () => {
  const app = await openRemote();
  await app.press("probe-file-stream"); // stream.csv: 1 200 000 bytes of "я"
  await app.press("Выбрать CSV");
  await seen(app, "Файл: stream.csv");
  await app.press("Импортировать на узел");
  // begin carries node, id, version, fileName and totalBytes.
  await app.waitFor(
    "text:probe-cmd: #2 connectors.import.begin hevy node=desktop version=1.2.0 total=1200000 file=stream.csv",
  );
  await app.press("probe-stream"); // {importId: imp-1, windowBytes: 262143 (odd!)}
  // Every window ends mid-character (odd window, two-byte chars): each is
  // trimmed to 262142 bytes, the last one carries the 151432-byte remainder.
  await app.waitFor(
    "text:probe-cmd: #3 connectors.import.chunk node=desktop import=imp-1 seq=0 text=262142",
  );
  await app.press("probe-stream");
  await seen(app, "21%");
  await app.waitFor(
    "text:probe-cmd: #4 connectors.import.chunk node=desktop import=imp-1 seq=1 text=262142",
  );
  await app.press("probe-stream");
  await seen(app, "43%");
  await app.waitFor(
    "text:probe-cmd: #5 connectors.import.chunk node=desktop import=imp-1 seq=2 text=262142",
  );
  await app.press("probe-stream");
  await seen(app, "65%");
  await app.waitFor(
    "text:probe-cmd: #6 connectors.import.chunk node=desktop import=imp-1 seq=3 text=262142",
  );
  await app.press("probe-stream");
  await seen(app, "87%");
  await app.waitFor(
    "text:probe-cmd: #7 connectors.import.chunk node=desktop import=imp-1 seq=4 text=151432",
  );
  await app.press("probe-stream");
  await app.waitFor("text:probe-cmd: #8 connectors.import.finish node=desktop import=imp-1");
  await app.press("probe-stream");
  await seen(app, COUNTS);
  await seen(app, "завершено");
});

test("cancel stops the transfer: the cancel op is sent and no finish follows", async () => {
  const app = await openRemote();
  await app.press("probe-file-stream");
  await app.press("Выбрать CSV");
  await app.press("Импортировать на узел");
  await app.waitFor(
    "text:probe-cmd: #2 connectors.import.begin hevy node=desktop version=1.2.0 total=1200000 file=stream.csv",
  );
  await app.press("probe-stream");
  await app.waitFor(
    "text:probe-cmd: #3 connectors.import.chunk node=desktop import=imp-1 seq=0 text=262142",
  );
  await app.press("probe-stream"); // chunk 0 acked; chunk 1 goes out
  await app.waitFor(
    "text:probe-cmd: #4 connectors.import.chunk node=desktop import=imp-1 seq=1 text=262142",
  );
  await app.press("Отменить"); // flag set; the cancel ask queues behind chunk 1
  await app.press("probe-stream"); // chunk 1 answered; the loop stops, cancel sends
  await app.waitFor("text:probe-cmd: #5 connectors.import.cancel node=desktop import=imp-1");
  await app.press("probe-stream"); // {cancelled: true}
  await seen(app, "отменено");
  // No finish ever went out: the cancel line is still the last command.
  await app.waitFor("text:probe-cmd: #5 connectors.import.cancel node=desktop import=imp-1");
});

test("a disconnect resumes from the target's nextSeq and shows «возобновлено»", async () => {
  const app = await openRemote();
  await app.press("probe-file-stream");
  await app.press("Выбрать CSV");
  await app.press("Импортировать на узел");
  await app.waitFor(
    "text:probe-cmd: #2 connectors.import.begin hevy node=desktop version=1.2.0 total=1200000 file=stream.csv",
  );
  await app.press("probe-stream");
  await app.waitFor(
    "text:probe-cmd: #3 connectors.import.chunk node=desktop import=imp-1 seq=0 text=262142",
  );
  await app.press("probe-stream"); // chunk 0 acked (receivedBytes 262142)
  await app.waitFor(
    "text:probe-cmd: #4 connectors.import.chunk node=desktop import=imp-1 seq=1 text=262142",
  );
  await app.press("probe-stream-disconnect"); // chunk 1 fails: connection lost
  // The controller asks the target where it stopped…
  await app.waitFor("text:probe-cmd: #5 connectors.import.status node=desktop import=imp-1");
  await app.press("probe-stream"); // {receivedBytes: 262142, nextSeq: 1}
  // …and re-sends from nextSeq, showing the resumed state.
  await app.waitFor(
    "text:probe-cmd: #6 connectors.import.chunk node=desktop import=imp-1 seq=1 text=262142",
  );
  await seen(app, "возобновлено");
  await app.press("probe-stream"); // chunk 1 acked after the resume
  await app.waitFor(
    "text:probe-cmd: #7 connectors.import.chunk node=desktop import=imp-1 seq=2 text=262142",
  );
  await app.press("probe-stream");
  await app.waitFor(
    "text:probe-cmd: #8 connectors.import.chunk node=desktop import=imp-1 seq=3 text=262142",
  );
  await app.press("probe-stream");
  await app.waitFor(
    "text:probe-cmd: #9 connectors.import.chunk node=desktop import=imp-1 seq=4 text=151432",
  );
  await app.press("probe-stream");
  await app.waitFor("text:probe-cmd: #10 connectors.import.finish node=desktop import=imp-1");
  await app.press("probe-stream");
  await seen(app, COUNTS);
  await seen(app, "завершено");
});

test("a file over the 512 MiB spool cap is refused with a clear error and nothing is sent", async () => {
  const app = await openRemote();
  await app.press("probe-file-huge"); // huge.csv: pretends to be 600 MiB
  await app.press("Выбрать CSV");
  await seen(app, "Файл: huge.csv");
  await app.press("Импортировать на узел");
  await app.waitFor("Файл слишком большой: лимит 512 МБ");
  await app.waitFor("text:probe-cmd: #1 connectors.list");
});

test("a file up to 1 MiB keeps the one-shot path unchanged", async () => {
  const app = await openRemote();
  await app.press("probe-file-csv"); // workouts.csv: 57 bytes
  await app.press("Выбрать CSV");
  await app.press("Импортировать на узел");
  await app.waitFor(
    "text:probe-cmd: #2 connectors.run hevy node=desktop version=1.2.0 input:fileName+text",
  );
});
