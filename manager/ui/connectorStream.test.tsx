import { expect, open, test } from "nsh/test";
import type { App } from "nsh/test";

/**
 * The streaming import (contract v3) UI flows headless, against the probe
 * that simulates the bridge: chunk slicing correctness on a two-byte
 * Cyrillic file with an odd window (every window ends mid-character),
 * progress from the acks, cancel stops the transfer, resume continues from
 * the target's nextSeq, an offline status retries within the bounded
 * window, a ~30 s channel recovery stays inside that window (no cancel,
 * import continues), a mid-transfer break retries after recovery and
 * finishes, a persistently failing chunk errors out and cancels after the
 * bound, and the 512 MiB cap refuses before anything sends. The backoff
 * tests run on the probe's manual clock (`open`'s `clock` option) and cross
 * the sleeps with `app.clock.fastForward` - no real waiting. The pure unit
 * tests (window slicing, strict decode, progress math, resume decision)
 * live in `connectorStream.unit.test.tsx`; the split keeps both files under
 * the repo's file-size rule.
 */

/** Waits until some on-screen text contains the fragment (progress
 * subtitles embed the percent inside a longer string). */
const seen = (app: App, fragment: string) =>
  app.waitUntil(() => app.texts().some((t) => t.includes(fragment)));

const COUNTS = "Импортировано: 3 · Обновлено: 1 · Пропущено: 2";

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

/** Opens the probe on a MANUAL clock (`open`'s `clock` option): the resume
 * backoff sleeps run on the app's clock, so tests advance them instantly
 * with `app.clock.fastForward` instead of real waiting. */
async function openRemoteManualClock() {
  const app = await open("./connectorRuntime.probe.tsx", { clock: {} });
  await app.setViewport(1024, 700);
  await app.waitFor("text:probe-cmd: #1 connectors.list");
  await app.press("probe-ok");
  await app.press("Мастерская >> nth=0");
  await app.waitFor("Запуск на узле «Мастерская»");
  return app;
}

/** Steps the manual clock forward (1 s at a time) until the probe shows the
 * given command, crossing whatever backoff sleep is pending - without real
 * waiting. Never call waitFor/seen while a backoff sleep is pending: they
 * move the manual clock themselves, frame by frame. */
async function advanceToCommand(app: App, fragment: string, maxSteps = 130) {
  for (let i = 0; i < maxSteps; i++) {
    if (app.texts().some((t) => t.includes(fragment))) return;
    await app.clock!.fastForward(1000);
  }
  if (app.texts().some((t) => t.includes(fragment))) return;
  throw new Error(`command never appeared: ${fragment}`);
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
  const app = await openRemoteManualClock();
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
  // chunk (an idempotent re-send is safe) and asks status again after the
  // schedule's backoff - crossed here on the manual clock, not in real time.
  await app.waitFor(
    "text:probe-cmd: #6 connectors.import.chunk node=desktop import=imp-1 seq=1 text=262142",
  );
  await app.press("probe-stream-disconnect"); // still down
  await advanceToCommand(app, "#7 connectors.import.status");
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

test("a ~30 s channel recovery stays inside the retry window: no cancel, import continues", async () => {
  // The orchestrator's real experience: after an operator restart the peer
  // answers peer_offline for ~30 s and then recovers. The retry window must
  // still be open when it does - the old 0+1+2+3+4 s burst gave up at ~10 s
  // and cancelled a live session. Here the polls at t=0, 5 and 20 s still
  // see peer_offline; the t=50 s poll (0+5+15+30 s of backoff) catches the
  // recovered channel, well inside the ~110 s window.
  const app = await openRemoteManualClock();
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
  await app.press("probe-stream-disconnect"); // the channel drops
  // Poll 1 (t=0 s): peer_offline.
  await app.waitFor("text:probe-cmd: #5 connectors.import.status node=desktop import=imp-1");
  await app.press("probe-error");
  await app.waitFor(
    "text:probe-cmd: #6 connectors.import.chunk node=desktop import=imp-1 seq=1 text=262142",
  );
  await app.press("probe-stream-disconnect");
  // Poll 2 (t=5 s): still peer_offline.
  await advanceToCommand(app, "#7 connectors.import.status");
  await app.press("probe-error");
  await app.waitFor(
    "text:probe-cmd: #8 connectors.import.chunk node=desktop import=imp-1 seq=1 text=262142",
  );
  await app.press("probe-stream-disconnect");
  // Poll 3 (t=20 s): still peer_offline.
  await advanceToCommand(app, "#9 connectors.import.status");
  await app.press("probe-error");
  await app.waitFor(
    "text:probe-cmd: #10 connectors.import.chunk node=desktop import=imp-1 seq=1 text=262142",
  );
  await app.press("probe-stream-disconnect");
  // Poll 4 (t=50 s): the channel has recovered (~30 s after the drop).
  await advanceToCommand(app, "#11 connectors.import.status");
  await app.press("probe-stream"); // nextSeq 1
  await seen(app, "возобновлено");
  // The session was NOT cancelled: the command numbering runs straight on
  // to the finish (a cancel op would have consumed a number), and the
  // import delivers to the end.
  await app.waitFor(
    "text:probe-cmd: #12 connectors.import.chunk node=desktop import=imp-1 seq=1 text=262142",
  );
  await app.press("probe-stream");
  await app.waitFor(
    "text:probe-cmd: #13 connectors.import.chunk node=desktop import=imp-1 seq=2 text=262142",
  );
  await app.press("probe-stream");
  await app.waitFor(
    "text:probe-cmd: #14 connectors.import.chunk node=desktop import=imp-1 seq=3 text=262142",
  );
  await app.press("probe-stream");
  await app.waitFor(
    "text:probe-cmd: #15 connectors.import.chunk node=desktop import=imp-1 seq=4 text=151432",
  );
  await app.press("probe-stream");
  await app.waitFor("text:probe-cmd: #16 connectors.import.finish node=desktop import=imp-1");
  await app.press("probe-stream");
  await seen(app, COUNTS);
  await seen(app, "завершено");
});

test("a mid-transfer break retries after recovery and delivers the import to finish", async () => {
  const app = await openRemoteManualClock();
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
  await app.press("probe-stream"); // chunk 1 acked
  await app.waitFor(
    "text:probe-cmd: #5 connectors.import.chunk node=desktop import=imp-1 seq=2 text=262142",
  );
  await app.press("probe-stream-disconnect"); // the break hits mid-transfer
  // Poll 1 (t=0 s): peer_offline.
  await app.waitFor("text:probe-cmd: #6 connectors.import.status node=desktop import=imp-1");
  await app.press("probe-error");
  await app.waitFor(
    "text:probe-cmd: #7 connectors.import.chunk node=desktop import=imp-1 seq=2 text=262142",
  );
  await app.press("probe-stream-disconnect");
  // Poll 2 (t=5 s): recovered - status names nextSeq 2 (two windows acked).
  await advanceToCommand(app, "#8 connectors.import.status");
  await app.press("probe-stream");
  await seen(app, "возобновлено");
  // The resume re-sends from the target's nextSeq and finishes the file.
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
  const app = await openRemoteManualClock();
  await app.press("probe-file-stream");
  await app.press("Выбрать CSV");
  await app.press("Импортировать на узел");
  await app.waitFor(
    "text:probe-cmd: #2 connectors.import.begin hevy node=desktop version=1.2.0 total=1200000 file=stream.csv",
  );
  await app.press("probe-stream");
  // Five failed chunks, each followed by a status that names nextSeq 0
  // (nothing was ever acked) — the resume re-sends, but the bound holds.
  // The backoffs (0, 5, 15, 30, 60 s) are crossed on the manual clock.
  for (let attempt = 1; attempt <= 5; attempt++) {
    const chunkCmd = 2 * attempt + 1; // #3, #5, #7, #9, #11
    const statusCmd = chunkCmd + 1; // #4, #6, #8, #10, #12
    await app.waitFor(
      `text:probe-cmd: #${chunkCmd} connectors.import.chunk node=desktop import=imp-1 seq=0 text=262142`,
    );
    await app.press("probe-stream-disconnect");
    await advanceToCommand(app, `#${statusCmd} connectors.import.status`);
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
