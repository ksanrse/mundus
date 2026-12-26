/**
 * The streaming-op answers for the connectors runtime probe (contract v3):
 * begin/chunk/finish/cancel/status, answered per the fixed wire shapes into
 * the probe's `state.connectorOp`. Kept apart from the probe component so
 * both files stay small. The begin answer's windowBytes is deliberately ODD
 * (262143) so every window of the two-byte Cyrillic test file ends
 * mid-character — the UI's UTF-8 boundary trim is exercised on every chunk.
 */
import type { ConnectorAsk } from "./connectorsAsk";
import type { ConnectorOpAnswer } from "./state";

const COUNTS = { imported: 3, updated: 1, skipped: 2 };

/** The probe's view of the target during a stream: bytes acked so far and
 * the last acked seq — the status answer derives nextSeq from them. */
export function makeStreamAnswers(publish: (op: ConnectorOpAnswer) => void) {
  let streamReceived = 0;
  let lastAckedSeq = -1;

  const echo = (ask: ConnectorAsk) => ({
    command: ask.command,
    ...(ask.id ? { id: ask.id } : {}),
    ...(ask.node ? { node: ask.node } : {}),
    ...(ask.importId ? { importId: ask.importId } : {}),
    ...(ask.seq !== undefined ? { seq: ask.seq } : {}),
  });

  /** Answers the active import.* ask per its command. */
  function answer(ask: ConnectorAsk | null) {
    if (!ask) return;
    if (ask.command === "connectors.import.begin") {
      streamReceived = 0;
      lastAckedSeq = -1;
      publish({ ...echo(ask), ok: true, data: { importId: "imp-1", windowBytes: 262143 } });
      return;
    }
    if (ask.command === "connectors.import.chunk") {
      streamReceived += new TextEncoder().encode(ask.text ?? "").length;
      lastAckedSeq = ask.seq ?? -1;
      publish({ ...echo(ask), ok: true, data: { ack: ask.seq, receivedBytes: streamReceived } });
      return;
    }
    if (ask.command === "connectors.import.finish") {
      publish({ ...echo(ask), ok: true, data: { ok: true, counts: COUNTS, items: [] } });
      return;
    }
    if (ask.command === "connectors.import.cancel") {
      publish({ ...echo(ask), ok: true, data: { cancelled: true } });
      return;
    }
    if (ask.command === "connectors.import.status") {
      publish({
        ...echo(ask),
        ok: true,
        data: { state: "receiving", receivedBytes: streamReceived, nextSeq: lastAckedSeq + 1 },
      });
    }
  }

  /** A disconnect mid-transfer: the in-flight chunk ask fails, and the
   * controller must fall back to import.status and resume from nextSeq. */
  function disconnect(ask: ConnectorAsk | null) {
    if (!ask || ask.command !== "connectors.import.chunk") return;
    publish({ ...echo(ask), ok: false, error: "relay: connection lost mid-transfer" });
  }

  return { answer, disconnect };
}
