import { expect, test } from "nsh/test";
import { decideResume, progressPercent, readWindow, safeWindowEnd } from "./connectorStream";
import type { PickedFile } from "./connectorFiles";

/**
 * The streaming import (contract v3) pure unit tests, headless and probe-
 * free: the UTF-8 window slicing, the strict decode (invalid bytes throw,
 * a BOM is kept as U+FEFF), the progress math and the resume decision.
 * The UI flows against the probe live in `connectorStream.test.tsx`; the
 * split keeps both files under the repo's file-size rule.
 */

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
