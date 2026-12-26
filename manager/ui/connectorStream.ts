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
 * boundaries inside the text are the entry's job.
 *
 * Progress = receivedBytes/totalBytes from the chunk acks. Cancel stops the
 * loop between chunks. After a disconnect the controller asks `import.status`
 * and re-sends from the target's `nextSeq` (idempotent acks make re-sends
 * safe), showing «возобновлено».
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
    end = buf.length;
  }
  return {
    text: new TextDecoder().decode(buf.subarray(0, end)),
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

  while (offset < file.size) {
    if (cancelFlags.get(key)) {
      setState(key, { phase: "cancelled", message: "отменено" });
      return;
    }
    const { text, nextOffset } = await readWindow(file, offset, windowBytes);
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
    if (!ackData) {
      // Disconnect mid-transfer: ask the target where it stopped and resume
      // from its nextSeq — idempotent acks make the re-send safe.
      const status = await askAndWait({
        command: "connectors.import.status",
        node,
        importId,
        forId: id,
      });
      const statusData = answerData(status);
      const nextSeq = typeof statusData?.nextSeq === "number" ? statusData.nextSeq : -1;
      if (nextSeq >= 0 && nextSeq <= seq + 1) {
        seq = nextSeq;
        offset = offsets[seq] ?? offset;
        receivedBytes =
          typeof statusData?.receivedBytes === "number" ? statusData.receivedBytes : receivedBytes;
        setState(key, {
          phase: "sending",
          seq,
          receivedBytes,
          resumed: true,
          message: "возобновлено",
        });
        continue;
      }
      setState(key, { phase: "error", message: answerError(ack) });
      return;
    }
    receivedBytes =
      typeof ackData.receivedBytes === "number" ? ackData.receivedBytes : receivedBytes;
    seq += 1;
    offset = offsets[seq];
    setState(key, { phase: "sending", seq, receivedBytes });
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
