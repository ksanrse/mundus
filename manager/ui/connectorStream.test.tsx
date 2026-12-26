import { expect, open, test } from "nsh/test";
import type { App } from "nsh/test";
import { decideResume, progressPercent, readWindow, safeWindowEnd } from "./connectorStream";
import type { PickedFile } from "./connectorFiles";

/**
 * The streaming import (contract v3) headless: pure unit tests for the UTF-8
 * window slicing, the strict decode (invalid bytes throw, a BOM is kept as
 * U+FEFF), the progress math and the resume decision, then the UI flows
 * against the probe that simulates the bridge — chunk slicing correctness on
 * a two-byte Cyrillic file with an odd window (every window ends
 * mid-character), progress from the acks, cancel stops the transfer, resume
 * continues from the target's nextSeq, an offline status retries within the
 * bounded attempts, a persistently failing chunk errors out and cancels after
 * the bound, and the 512 MiB cap refuses before anything sends.
 */

/** Waits until some on-screen text contains the fragment (progress
 * subtitles embed the percent inside a longer string). */
const seen = (app: App, fragment: string) =>
  app.waitUntil(() => app.texts().some((t) => t.includes(fragment)));

const COUNTS = "Импортировано: 3 · Обновлено: 1 · Пропущено: 2";

/** A PickedFile over a fixed byte buffer — the same fake the probe stages. */
function byteFile(name: string, bytes: Uint8Array): PickedFile {
  return {
    name,
    size: bytes.length,
    readWindow: async (offset, length) => bytes.slice(offset, offset + length),
    readAll: async () => "",
  };
}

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

test("readWindow rejects invalid UTF-8 explicitly, never a silent U+FFFD", async () => {
  // A broken byte sequence inside an otherwise fine window.
  const broken = byteFile("bad.csv", new Uint8Array([0x61, 0xff, 0x62]));
  let threw = false;
  try {
    await readWindow(broken, 0, 3);
  } catch {
    threw = true;
  }
  expect(threw).toBe(true);
  // A window of ONE bad byte: safeWindowEnd trims to 0, the progress
  // fallback hands the byte to the strict decoder — it must throw, not
  // decode to a replacement character.
  const lone = byteFile("lone.csv", new Uint8Array([0xff]));
  let loneThrew = false;
  try {
    await readWindow(lone, 0, 1);
  } catch {
    loneThrew = true;
  }
  expect(loneThrew).toBe(true);
});

test("readWindow preserves a BOM as U+FEFF, matching the manager-run Rust side", async () => {
  // EF BB BF + "ab": the strict decoder keeps the BOM (ignoreBOM) instead
  // of stripping it, exactly like the Rust side's strict from_utf8.
  const withBom = byteFile("bom.csv", new Uint8Array([0xef, 0xbb, 0xbf, 0x61, 0x62]));
  const window = await readWindow(withBom, 0, 5);
  expect(window.text).toBe("\uFEFFab");
  expect(window.nextOffset).toBe(5);
});

test("decideResume stops on terminal states and resumes only from a valid nextSeq", () => {
  // The status ask itself failed (offline): retry within the bound.
  expect(decideResume(null, 2).action).toBe("retry");
  // Terminal target states are never resumed.
  const finished = decideResume({ state: "finished", nextSeq: 3 }, 2);
  expect(finished.action).toBe("stop");
  const cancelled = decideResume({ state: "cancelled", nextSeq: 3 }, 2);
  expect(cancelled.action).toBe("stop");
  if (cancelled.action === "stop") {
    expect(cancelled.message).toBe("сессия на узле отменена");
  }
  // No resumable point named, or the target claims ahead-of-sent progress.
  expect(decideResume({ state: "receiving" }, 2).action).toBe("stop");
  expect(decideResume({ state: "receiving", nextSeq: 99 }, 2).action).toBe("stop");
  // A valid receiving status resumes from its nextSeq with its byte count.
  const resume = decideResume({ state: "receiving", receivedBytes: 100, nextSeq: 2 }, 2);
  expect(resume.action).toBe("resume");
  if (resume.action === "resume") {
    expect(resume.nextSeq).toBe(2);
    expect(resume.receivedBytes).toBe(100);
  }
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

test("an offline status retries within the bound and the resume continues", async () => {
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
  await app.press("probe-stream"); // chunk 0 acked
  await app.waitFor(
    "text:probe-cmd: #4 connectors.import.chunk node=desktop import=imp-1 seq=1 text=262142",
  );
  await app.press("probe-stream-disconnect"); // chunk 1 fails: connection lost
  await app.waitFor("text:probe-cmd: #5 connectors.import.status node=desktop import=imp-1");
  await app.press("probe-error"); // the status ask itself fails: offline
  // One failed status must NOT kill the import: the controller re-sends the
  // chunk (an idempotent re-send is safe) and asks status again.
  await app.waitFor(
    "text:probe-cmd: #6 connectors.import.chunk node=desktop import=imp-1 seq=1 text=262142",
  );
  await app.press("probe-stream-disconnect"); // still down
  await app.waitFor("text:probe-cmd: #7 connectors.import.status node=desktop import=imp-1", {
    timeout: 15000,
  });
  await app.press("probe-stream"); // status answers: nextSeq 1, link is back
  await seen(app, "возобновлено");
  await app.waitFor(
    "text:probe-cmd: #8 connectors.import.chunk node=desktop import=imp-1 seq=1 text=262142",
  );
  await app.press("probe-stream"); // chunk 1 acked after the resume
  await app.waitFor(
    "text:probe-cmd: #9 connectors.import.chunk node=desktop import=imp-1 seq=2 text=262142",
  );
  await app.press("probe-stream");
  await app.waitFor(
    "text:probe-cmd: #10 connectors.import.chunk node=desktop import=imp-1 seq=3 text=262142",
  );
  await app.press("probe-stream");
  await app.waitFor(
    "text:probe-cmd: #11 connectors.import.chunk node=desktop import=imp-1 seq=4 text=151432",
  );
  await app.press("probe-stream");
  await app.waitFor("text:probe-cmd: #12 connectors.import.finish node=desktop import=imp-1");
  await app.press("probe-stream");
  await seen(app, COUNTS);
  await seen(app, "завершено");
});

test("a persistently failing chunk burns the bounded attempts, then errors and cancels", async () => {
  const app = await openRemote();
  await app.press("probe-file-stream");
  await app.press("Выбрать CSV");
  await app.press("Импортировать на узел");
  await app.waitFor(
    "text:probe-cmd: #2 connectors.import.begin hevy node=desktop version=1.2.0 total=1200000 file=stream.csv",
  );
  await app.press("probe-stream");
  // Five failed chunks, each followed by a status that names nextSeq 0
  // (nothing was ever acked) — the resume re-sends, but the bound holds.
  for (let attempt = 1; attempt <= 5; attempt++) {
    const chunkCmd = 2 * attempt + 1; // #3, #5, #7, #9, #11
    const statusCmd = chunkCmd + 1; // #4, #6, #8, #10, #12
    await app.waitFor(
      `text:probe-cmd: #${chunkCmd} connectors.import.chunk node=desktop import=imp-1 seq=0 text=262142`,
    );
    await app.press("probe-stream-disconnect");
    await app.waitFor(
      `text:probe-cmd: #${statusCmd} connectors.import.status node=desktop import=imp-1`,
      // The controller waits out its real backoff (up to 4 s here) first.
      { timeout: 15000 },
    );
    await app.press("probe-stream"); // nextSeq 0 → resume, re-send
  }
  // The sixth failure exceeds the bound: an honest error and a cancel op —
  // no infinite continue loop.
  await app.waitFor(
    "text:probe-cmd: #13 connectors.import.chunk node=desktop import=imp-1 seq=0 text=262142",
  );
  await app.press("probe-stream-disconnect");
  await seen(app, "импорт прерван");
  await app.waitFor("text:probe-cmd: #14 connectors.import.cancel node=desktop import=imp-1");
  await app.press("probe-stream"); // {cancelled: true}
  // No further chunk ever goes out: the cancel line is still the last command.
  await app.waitFor("text:probe-cmd: #14 connectors.import.cancel node=desktop import=imp-1");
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
