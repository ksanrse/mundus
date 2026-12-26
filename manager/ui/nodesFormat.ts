/**
 * The «Узлы» sections' answer formatting: every relayed answer turned into
 * the one line (or the label/value rows) the page shows. Pure functions, no
 * signals — kept beside the asking machinery (`nodesAsk.ts`) and the view
 * (`pages/nodes.tsx`) so neither grows past the size the repo aims for.
 *
 * The failure lines quote the interpret() messages verbatim: they are the
 * contract's own words for offline / unauthorized / capability_missing, and
 * the brief asks for exactly those, never a raw stack.
 */
import type { NodeAnswer } from "./nodesAsk";

export function reachLine(reach: "up" | "down" | "checking" | "unknown"): string {
  switch (reach) {
    case "up":
      return "Отвечает на команды управления";
    case "down":
      return "Локальный узел не запущен";
    case "checking":
      return "Проверяем…";
    default:
      return "Нет связанных узлов для проверки";
  }
}

export function dotTone(answer: NodeAnswer | undefined): "success" | "danger" | "muted" {
  if (answer?.state === "ok") return "success";
  if (answer?.state === "error" || answer?.state === "timeout") return "danger";
  return "muted";
}

/** The relayed `node.status` answer as one line: the peer's own words for a
 * failure (the interpret() messages), its status payload for a success. */
export function statusLine(answer: NodeAnswer | undefined, fallbackName: string): string {
  if (!answer || answer.state === "loading") return "Опрашиваем узел…";
  if (answer.state === "ok") return okStatusLine(answer.data, fallbackName);
  if (answer.state === "error") return answer.message;
  if (answer.state === "timeout") return "Узел не ответил за 20 с";
  const past =
    answer.message ??
    (answer.data !== undefined ? okStatusLine(answer.data, fallbackName) : "нет данных");
  return `Нет свежего ответа · прошлый опрос: ${past}`;
}

function okStatusLine(data: unknown, fallbackName: string): string {
  const status = (data as { status?: unknown } | null)?.status as {
    device_name?: string;
    running?: boolean;
    peers?: unknown[];
  } | null;
  if (!status || typeof status !== "object") return "Ответ получен";
  const name = status.device_name ?? fallbackName;
  const running = status.running ? "работает" : "остановлен";
  const peers = Array.isArray(status.peers) ? ` · видит узлов: ${status.peers.length}` : "";
  return `${name} · ${running}${peers}`;
}

/** The remote's own peer list (`node.peers`), as names. */
export function peersLine(answer: NodeAnswer | undefined): string {
  if (!answer || answer.state === "loading") return "Опрашиваем его список узлов…";
  if (answer.state === "error") return answer.message;
  if (answer.state === "timeout") return "Не ответил за 20 с";
  if (answer.state === "stale") {
    return answer.message
      ? `Нет свежего ответа · прошлый опрос: ${answer.message}`
      : "Нет свежего ответа · показаны данные прошлого опроса";
  }
  const list = Array.isArray(answer.data)
    ? answer.data
    : ((answer.data as { peers?: unknown[] } | null)?.peers ?? null);
  if (!Array.isArray(list)) return "Ответ получен";
  if (!list.length) return "Список пуст";
  const names = list.map((entry) => {
    const peer = entry as { device_name?: string; device_id?: string } | null;
    return peer?.device_name ?? peer?.device_id ?? "?";
  });
  return `Видит: ${names.join(", ")}`;
}

export function diagStateLine(answer: NodeAnswer | undefined): string {
  if (!answer || answer.state === "loading") return "Опрашиваем…";
  if (answer.state === "ok") return "Ответ получен";
  if (answer.state === "error") return answer.message;
  if (answer.state === "timeout") return "Узел не ответил за 20 с";
  return "Нет свежего ответа · показаны данные прошлого опроса";
}

/** Any JSON answer as label/value rows, defensively: the diag payload shapes
 * are the in-flight contract's, so nothing here may throw on an unexpected
 * shape. */
export function dataRows(data: unknown): { label: string; value: string }[] {
  try {
    if (data === null || data === undefined) return [];
    if (Array.isArray(data)) {
      return [
        { label: "Элементов", value: String(data.length) },
        ...data.slice(0, 5).map((item, index) => ({
          label: `#${index + 1}`,
          value: scalar(item),
        })),
      ];
    }
    if (typeof data === "object") {
      return Object.entries(data as Record<string, unknown>).map(([label, value]) => ({
        label,
        value: scalar(value),
      }));
    }
    return [{ label: "Значение", value: String(data) }];
  } catch {
    return [{ label: "Ответ", value: "неизвестный формат" }];
  }
}

function scalar(value: unknown): string {
  if (value === null || value === undefined) return "—";
  if (Array.isArray(value)) return `${value.length} эл.`;
  if (typeof value === "object") return "объект";
  return String(value);
}
