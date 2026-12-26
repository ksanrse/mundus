/**
 * CONTRACT v3 — STREAMING IMPORT (owner command), the Manager UI side.
 *
 * A remote import over the one-shot limit (1 MiB) streams through the additive
 * wire ops, one HTTP request per chunk, data text only: begin {node, id,
 * version, fileName, totalBytes} -> {importId, windowBytes}; chunk {node,
 * importId, seq, text} -> {ack, receivedBytes}; finish -> entry result;
 * cancel -> {cancelled}; status -> {state, receivedBytes, nextSeq}.
 *
 * The file is read through `File.slice` windows (`readWindow`) — never
 * `file.text()` whole-file — so memory stays bounded by ONE window (256 KiB
 * plus its decoded string), independent of file size, up to the 512 MiB spool
 * cap. Windows split at UTF-8 character boundaries (`safeWindowEnd`); record
 * boundaries inside the text are the entry's job. Decoding is STRICT
 * (`fatal: true`): a broken byte sequence raises an explicit error that
 * fails the import and cancels the session on the target — never a silent
 * U+FFFD. A BOM is preserved as U+FEFF (`ignoreBOM: true`), matching the
 * manager-run Rust side's strict `from_utf8`.
 *
 * Progress = receivedBytes/totalBytes from the chunk acks. Cancel stops the
 * loop between chunks. After a disconnect the controller asks `import.status`
 * and re-sends from the target's `nextSeq` (idempotent acks make re-sends
 * safe), showing «возобновлено» — with a BOUNDED retry window
 * (`RESUME_DELAYS_MS`, ~110 s of polls that covers a real channel
 * recovery): a transient offline retries with a delay, a dead loop
 * fails with an error and sends `connectors.import.cancel`, and a terminal
 * target state (finished/cancelled) is never resumed.
 *
 * DEPENDENCY, flagged in the PR: the manager/src bridge ops for import.*
 * (conn-bridge2, parallel slice) are not on this branch yet; the controller
 * sends the fixed wire shapes regardless and the rows show the refusal.
 */
import { signal } from "nsh";
import type { PickedFile } from "./connectorFiles";
import { askAndWait } from "./connectorsAsk";
import type { ConnectorAnswer } from "./connectorsAsk";

/** The relay contract's per-message window: 256 KiB. */
export const WINDOW_BYTES = 256 * 1024;
/** The target's disk spool cap per import: 512 MiB. */
export const TOTAL_CAP_BYTES = 512 * 1024 * 1024;
/** The one-shot path keeps serving files up to this size (backward compat). */
export const ONE_SHOT_LIMIT_BYTES = 1024 * 1024;

export type StreamPhase = "beginning" | "sending" | "finishing" | "done" | "cancelled" | "error";

export type StreamState = {
  phase: StreamPhase;
  receivedBytes: number;
  totalBytes: number;
  seq: number;
  importId?: string;
  resumed: boolean;
  message?: string;
};

/** The live stream state per `${connectorId}@${node}`. */
export const streamStates = signal<Record<string, StreamState>>({});

/** Cancel requests per stream key; the controller checks between chunks. */
const cancelFlags = new Map<string, boolean>();

export const streamKey = (id: string, node: string) => `${id}@${node}`;

function setState(key: string, patch: Partial<StreamState>) {
  const current = streamStates()[key] ?? {
    phase: "beginning" as StreamPhase,
    receivedBytes: 0,
    totalBytes: 0,
    seq: 0,
    resumed: false,
  };
  streamStates.set({ ...streamStates(), [key]: { ...current, ...patch } });
}

/** Progress as a whole percent — floored, capped at 100. Pure. */
export function progressPercent(received: number, total: number): number {
  if (total <= 0) return 0;
  return Math.min(100, Math.floor((received / total) * 100));
}

/** Strict UTF-8 decode, matching the manager-run Rust side: invalid bytes
 * throw instead of silently becoming U+FFFD, and a BOM is kept as U+FEFF
 * instead of being stripped. */
const STRICT_UTF8 = new TextDecoder("utf-8", { fatal: true, ignoreBOM: true });

/** The bounded-resume schedule: the delay before each status retry after a
 * failed chunk ask (attempt 1 asks immediately). The window must cover a
 * REAL channel recovery - an operator restart leaves the peer offline for
 * ~30 s - so the polls land at ~0, 5, 20, 50 and 110 s after the first
 * failure (110 s of budget), instead of a 10 s burst that gives up before
 * the channel is back. Exhausting the schedule fails the import and cancels
 * the session on the target. */
const RESUME_DELAYS_MS = [0, 5000, 15000, 30000, 60000];

const sleep = (ms: number) => new Promise<void>((resolve) => setTimeout(resolve, ms));

/** The resume decision after a failed chunk ask. Pure — unit-tested without
 * any file or probe. `statusData` is the status answer's data, or null when
 * the status ask itself failed (offline/timeout). */
export type ResumeDecision =
  | { action: "resume"; nextSeq: number; receivedBytes?: number }
  | { action: "retry" }
  | { action: "stop"; message: string };

export function decideResume(
  statusData: Record<string, unknown> | null,
  seq: number,
): ResumeDecision {
  if (!statusData) {
    // The status ask itself failed: the session may still be alive on the
    // target (TTL 1 h) — retry within the attempt bound.
    return { action: "retry" };
  }
  const state = typeof statusData.state === "string" ? statusData.state : "";
  if (state === "finished" || state === "cancelled") {
    // A terminal target state is never resumed.
    return {
      action: "stop",
      message: state === "finished" ? "сессия на узле уже завершена" : "сессия на узле отменена",
    };
  }
  const nextSeq = typeof statusData.nextSeq === "number" ? statusData.nextSeq : -1;
  if (nextSeq < 0 || nextSeq > seq + 1) {
    // No resumable point named (or the target claims ahead-of-sent progress):
    // retrying the same status cannot help — stop honestly.
    return { action: "stop", message: "узел не назвал точку возобновления" };
  }
  return {
    action: "resume",
    nextSeq,
    ...(typeof statusData.receivedBytes === "number"
      ? { receivedBytes: statusData.receivedBytes }
      : {}),
  };
}

/**
 * The largest prefix of `buf` that ends on a UTF-8 character boundary.
 * A window sliced at an arbitrary byte offset can cut a multi-byte
 * character; the trailing partial sequence is left for the next window (the
 * caller advances by the returned end, so no byte is lost or duplicated).
 * Pure — unit-tested without any file.
 */
export function safeWindowEnd(buf: Uint8Array): number {
  const n = buf.length;
  if (n === 0) return 0;
  const last = buf[n - 1];
  if (last < 0x80) return n; // ASCII: complete
  if ((last & 0xc0) !== 0x80) return n - 1; // a lead byte at the very end
  // Walk back over continuation bytes to the sequence's lead byte.
  let lead = n - 1;
  while (lead > 0 && (buf[lead] & 0xc0) === 0x80) lead--;
  const first = buf[lead];
  if ((first & 0xc0) === 0x80) {
    // The buffer starts mid-character — out of contract for readWindow,
    // whose offsets are always character boundaries; accept the window
    // rather than loop forever.
    return n;
  }
  const need = first < 0xe0 ? 2 : first < 0xf0 ? 3 : 4;
  // The sequence is complete only when it fits entirely inside the buffer.
  return lead + need <= n ? n : lead;
}

/** Read one window of the file as text, split at a UTF-8 character
 * boundary: the window's text and the byte offset the next window starts
 * at. Reads only `[offset, offset+windowBytes)` through `File.slice`. */
export async function readWindow(
  file: PickedFile,
  offset: number,
  windowBytes: number,
): Promise<{ text: string; nextOffset: number }> {
  const buf = await file.readWindow(offset, windowBytes);
  let end = safeWindowEnd(buf);
  if (end === 0 && buf.length > 0) {
    // A window smaller than one UTF-8 character cannot occur with the
    // 256 KiB contract window; keep progress if a caller ever passes one.
    // The strict decoder turns a byte sequence that cannot hold a whole
    // character into a loud error instead of a silent U+FFFD.
    end = buf.length;
  }
  return {
    text: STRICT_UTF8.decode(buf.subarray(0, end)),
    nextOffset: offset + end,
  };
}

function answerData(answer: ConnectorAnswer): Record<string, unknown> | null {
  if (answer.state !== "ok") return null;
  const data = answer.data;
  return data && typeof data === "object" ? (data as Record<string, unknown>) : null;
}

function answerError(answer: ConnectorAnswer): string {
  if (answer.state === "error") return answer.message;
  if (answer.state === "timeout") return "узел не ответил за 20 с";
  if (answer.state === "stale") return answer.message ?? "нет свежего ответа";
  return "передача не удалась";
}

/** Start a streaming import of `file` on the remote `node`: begin, then one
 * chunk ask per window (awaiting each ack), then finish. On a chunk failure
 * the controller asks `import.status` and resumes from the target's
 * `nextSeq`; on cancel it stops between chunks. */
export async function startStreamingImport(opts: {
  node: string;
  id: string;
  version: string;
  file: PickedFile;
}): Promise<void> {
  const { node, id, version, file } = opts;
  const key = streamKey(id, node);
  cancelFlags.set(key, false);
  if (file.size > TOTAL_CAP_BYTES) {
    setState(key, {
      phase: "error",
      totalBytes: file.size,
      message: "Файл слишком большой: лимит 512 МБ",
    });
    return;
  }
  setState(key, {
    phase: "beginning",
    receivedBytes: 0,
    totalBytes: file.size,
    seq: 0,
    resumed: false,
    importId: undefined,
    message: undefined,
  });
  const begin = await askAndWait({
    command: "connectors.import.begin",
    node,
    id,
    version,
    fileName: file.name,
    totalBytes: file.size,
    forId: id,
  });
  const beginData = answerData(begin);
  const importId = typeof beginData?.importId === "string" ? beginData.importId : "";
  if (!importId) {
    setState(key, { phase: "error", message: answerError(begin) });
    return;
  }
  const answeredWindow =
    typeof beginData?.windowBytes === "number" ? beginData.windowBytes : WINDOW_BYTES;
  const windowBytes = Math.max(4, Math.min(answeredWindow, WINDOW_BYTES));
  setState(key, { phase: "sending", importId });
  if (cancelFlags.get(key)) {
    await askAndWait({ command: "connectors.import.cancel", node, importId, forId: id });
    setState(key, { phase: "cancelled", message: "отменено" });
    return;
  }

  // The byte offset each seq starts at. Windows are trimmed at UTF-8
  // boundaries, so offsets are NOT seq*windowBytes — resume needs this map.
  // offsets[seq+1] is recorded BEFORE the chunk ask, so a resume from the
  // target's nextSeq (which may be seq+1 when an ack was lost) has its offset.
  const offsets: number[] = [0];
  let seq = 0;
  let offset = 0;
  let receivedBytes = 0;
  let resumeAttempts = 0;

  while (offset < file.size) {
    if (cancelFlags.get(key)) {
      setState(key, { phase: "cancelled", message: "отменено" });
      return;
    }
    let window: { text: string; nextOffset: number };
    try {
      window = await readWindow(file, offset, windowBytes);
    } catch (error) {
      // Strict UTF-8: a broken byte sequence is an explicit error, never a
      // silent U+FFFD. The session is still live on the target — cancel it.
      const detail = error instanceof Error ? error.message : String(error);
      setState(key, {
        phase: "error",
        message: `файл не является корректным UTF-8: ${detail}`,
      });
      await askAndWait({ command: "connectors.import.cancel", node, importId, forId: id });
      return;
    }
    const { text, nextOffset } = window;
    offsets[seq + 1] = nextOffset;
    const ack = await askAndWait({
      command: "connectors.import.chunk",
      node,
      importId,
      seq,
      text,
      forId: id,
    });
    const ackData = answerData(ack);
    if (ackData) {
      resumeAttempts = 0;
      receivedBytes =
        typeof ackData.receivedBytes === "number" ? ackData.receivedBytes : receivedBytes;
      seq += 1;
      offset = offsets[seq];
      setState(key, { phase: "sending", seq, receivedBytes });
      continue;
    }
    // The chunk ask failed: ask the target where it stopped and resume from
    // its nextSeq — idempotent acks make the re-send safe. Bounded: a
    // transient offline retries with a delay, a dead loop fails honestly.
    resumeAttempts += 1;
    if (resumeAttempts > RESUME_DELAYS_MS.length) {
      setState(key, {
        phase: "error",
        message: "импорт прерван: узел не подтверждает передачу",
      });
      await askAndWait({ command: "connectors.import.cancel", node, importId, forId: id });
      return;
    }
    const delayMs = RESUME_DELAYS_MS[resumeAttempts - 1];
    if (delayMs > 0) {
      await sleep(delayMs);
    }
    const status = await askAndWait({
      command: "connectors.import.status",
      node,
      importId,
      forId: id,
    });
    const decision = decideResume(answerData(status), seq);
    if (decision.action === "stop") {
      setState(key, { phase: "error", message: decision.message });
      return;
    }
    if (decision.action === "retry") {
      // The status ask itself failed (offline): re-send the chunk — an
      // idempotent re-send is safe — and ask status again if it fails too.
      setState(key, { phase: "sending", message: "нет связи, повторяем…" });
      continue;
    }
    seq = decision.nextSeq;
    offset = offsets[seq] ?? offset;
    if (decision.receivedBytes !== undefined) {
      receivedBytes = decision.receivedBytes;
    }
    setState(key, {
      phase: "sending",
      seq,
      receivedBytes,
      resumed: true,
      message: "возобновлено",
    });
  }

  if (cancelFlags.get(key)) {
    setState(key, { phase: "cancelled", message: "отменено" });
    return;
  }
  setState(key, { phase: "finishing" });
  const finish = await askAndWait({
    command: "connectors.import.finish",
    node,
    importId,
    forId: id,
  });
  if (!answerData(finish)) {
    setState(key, { phase: "error", message: answerError(finish) });
    return;
  }
  setState(key, { phase: "done", receivedBytes: file.size, seq, message: "завершено" });
}

/** Cancel the stream for `${id}@${node}`: the controller stops between
 * chunks and the target drops the session (its spool is cleaned). */
export async function cancelStreamingImport(opts: {
  node: string;
  id: string;
  importId?: string;
}): Promise<void> {
  const { node, id, importId } = opts;
  const key = streamKey(id, node);
  cancelFlags.set(key, true);
  if (!importId) {
    setState(key, { phase: "cancelled", message: "отменено" });
    return;
  }
  setState(key, { message: "отменяем…" });
  const answer = await askAndWait({
    command: "connectors.import.cancel",
    node,
    importId,
    forId: id,
  });
  const data = answerData(answer);
  setState(key, {
    phase: data?.cancelled === true ? "cancelled" : "error",
    message: data?.cancelled === true ? "отменено" : answerError(answer),
  });
}
