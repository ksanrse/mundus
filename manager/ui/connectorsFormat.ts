/**
 * The answer lines the connectors runtime section draws, pure functions of
 * the filed `ConnectorAnswer` — kept apart from the components so the count
 * extraction is testable and the rows stay small.
 *
 * Honesty rules: a loading ask says so, a timeout says the node did not
 * answer in 20 s, an error carries the node's own words, and a success shows
 * the run's REAL result — the imported/updated/skipped counts when the
 * connector's answer carries them, an entry-level refusal in the entry's own
 * words, a remote activation's ready/status response as a status line, and
 * the raw JSON when none of those apply. Nothing is ever presented as an
 * import that did not happen.
 */
import type { ConnectorAnswer } from "./connectorsAsk";

/** The import counts a connector's result may carry, at the top level or one
 * level nested (`summary`, `counts`, `stats`, `payload`, `result`). */
const COUNT_KEYS = ["imported", "updated", "skipped"] as const;
const NEST_KEYS = ["summary", "counts", "stats", "payload", "result"];

type Counts = Partial<Record<(typeof COUNT_KEYS)[number], number>>;

/** The counts inside a run answer's data, when it carries any. */
export function countsOf(data: unknown): Counts | null {
  const found: Counts = {};
  let any = false;
  const read = (value: unknown) => {
    if (!value || typeof value !== "object") return;
    const object = value as Record<string, unknown>;
    for (const key of COUNT_KEYS) {
      const number = object[key];
      if (typeof number === "number" && found[key] === undefined) {
        found[key] = number;
        any = true;
      }
    }
    for (const nest of NEST_KEYS) read(object[nest]);
  };
  read(data);
  return any ? found : null;
}

/** The result line of a run answer: the counts when present, else the raw
 * result JSON, shortened. */
export function runLine(answer: ConnectorAnswer): string {
  if (answer.state === "loading") return "Запускаем…";
  if (answer.state === "error") return answer.message;
  if (answer.state === "timeout") return "Узел не ответил за 20 с";
  if (answer.state === "stale") return `Нет свежего ответа · ${answer.message ?? "запуск"}`;
  const data = answer.data as Record<string, unknown> | null;
  if (data && typeof data === "object" && data.ok === false) {
    return String(data.error ?? "запуск отклонён");
  }
  const result = data && typeof data === "object" ? data.result : undefined;
  if (result && typeof result === "object") {
    const entry = result as Record<string, unknown>;
    // An entry-level refusal inside the result (the entry parsed the raw
    // input and declined), in the entry's own words.
    if (entry.ok === false) return String(entry.error ?? "запуск отклонён");
    // A remote activation's ready/status response (no input crosses P2P —
    // the activation is a health/permission check, not an import).
    if (typeof entry.status === "string") {
      const who = [entry.connector, entry.version]
        .filter((value) => typeof value === "string")
        .join(" v");
      return `Статус: ${entry.status}${who ? ` · ${who}` : ""}`;
    }
  }
  const counts = countsOf(data);
  if (counts) {
    const parts: string[] = [];
    if (counts.imported !== undefined) parts.push(`Импортировано: ${counts.imported}`);
    if (counts.updated !== undefined) parts.push(`Обновлено: ${counts.updated}`);
    if (counts.skipped !== undefined) parts.push(`Пропущено: ${counts.skipped}`);
    if (parts.length) return parts.join(" · ");
  }
  if (data && typeof data === "object" && data.result !== undefined) {
    return `Результат: ${shortJson(data.result)}`;
  }
  return `Результат: ${shortJson(answer.data)}`;
}

/** The line of an install answer. */
export function installLine(answer: ConnectorAnswer): string {
  if (answer.state === "loading") return "Устанавливаем…";
  if (answer.state === "error") return answer.message;
  if (answer.state === "timeout") return "Узел не ответил за 20 с";
  if (answer.state === "stale") return `Нет свежего ответа · ${answer.message ?? "установка"}`;
  const data = answer.data as Record<string, unknown> | null;
  if (data && typeof data === "object") {
    if (data.ok === false) return String(data.error ?? "установка отклонена");
    if (typeof data.version === "string") return `Установлен · v${data.version}`;
  }
  return "Установлен";
}

export function shortJson(value: unknown): string {
  try {
    const text = JSON.stringify(value) ?? String(value);
    return text.length > 120 ? `${text.slice(0, 117)}…` : text;
  } catch {
    return String(value);
  }
}
