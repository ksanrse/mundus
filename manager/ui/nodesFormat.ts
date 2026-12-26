/**
 * The Nodes sections' pure helpers: state readers that need no machinery
 * signals, and every answer turned into the line (or rows) the page shows.
 * Kept beside the asking machinery (`nodesAsk.ts`) and the views so no file
 * grows past the size the repo aims for.
 *
 * The failure lines quote the interpret() messages verbatim: they are the
 * contract's own words for offline / unauthorized / capability_missing /
 * stranger-refused, and the brief asks for exactly those, never a stack.
 */
import type { ManagerState } from "./state";
import type { NodeAnswer } from "./nodesAsk";

/** The paired remotes the local node knows, from the Engine's sync snapshot —
 * the only in-scope source that enumerates them (see the module doc of
 * `pages/nodes.tsx` for why `node.peers` cannot). */
export function remotesOf(state: ManagerState) {
  const local = state.registry?.localDeviceId ?? "";
  return (state.sync?.peers ?? []).filter((peer) => peer.id && peer.id !== local);
}

/** The node the target sections read: the picked one, else the first paired
 * remote. Pure — the caller passes what the user picked. */
export function effectiveTarget(state: ManagerState, picked: string): string {
  const remotes = remotesOf(state);
  if (picked && remotes.some((peer) => peer.id === picked)) return picked;
  return remotes[0]?.id ?? "";
}

/**
 * The local node's control-API reachability, read off the `node.status`
 * answers for the paired remotes: the interpret() messages name the local
 * node when discovery or the loopback call failed, and name the peer when
 * the relay itself failed — so the answers double as the local probe.
 * `unknown` when there is nothing to probe with. The lookup is passed in so
 * this module stays free of machinery imports.
 */
export function localNodeReachability(
  state: ManagerState,
  lookup: (command: string, node: string) => NodeAnswer | undefined,
): "up" | "down" | "checking" | "unknown" {
  const remotes = remotesOf(state);
  if (!remotes.length) return "unknown";
  let sawAnswer = false;
  let sawLoading = false;
  for (const peer of remotes) {
    const answer = lookup("node.status", peer.id);
    if (!answer) continue;
    if (answer.state === "loading") {
      sawLoading = true;
      continue;
    }
    if (answer.state === "timeout") continue;
    sawAnswer = true;
    const message = answer.state === "ok" ? "" : (answer.message ?? "");
    if (
      message.includes("the local node is not running") ||
      message.includes("no reply from the local node")
    ) {
      return "down";
    }
  }
  if (sawAnswer) return "up";
  return sawLoading ? "checking" : "unknown";
}

/** A boolean flag of the relayed status payload (`paused`, `running`), or
 * null when no status answer has filed one yet. */
export function statusFlag(
  answer: NodeAnswer | undefined,
  flag: "paused" | "running",
): boolean | null {
  if (answer?.state !== "ok" && answer?.state !== "stale") return null;
  const status = (answer.data as { status?: Record<string, unknown> } | null)?.status;
  const value = status?.[flag];
  return typeof value === "boolean" ? value : null;
}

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
    paused?: boolean;
    peers?: unknown[];
  } | null;
  if (!status || typeof status !== "object") return "Ответ получен";
  const name = status.device_name ?? fallbackName;
  const running = status.running ? "работает" : "остановлен";
  const paused = status.paused === true ? " · на паузе" : "";
  const peers = Array.isArray(status.peers) ? ` · видит узлов: ${status.peers.length}` : "";
  return `${name} · ${running}${paused}${peers}`;
}

/** The remote's own peer list (`node.peers`), as names. */
export function peersLine(answer: NodeAnswer | undefined): string {
  const entries = peerEntries(answer);
  if (entries === null) return peersStateLine(answer);
  if (!entries.length) return "Список пуст";
  return `Видит: ${entries.map((entry) => entry.deviceName || entry.deviceId).join(", ")}`;
}

function peersStateLine(answer: NodeAnswer | undefined): string {
  if (!answer || answer.state === "loading") return "Опрашиваем его список узлов…";
  if (answer.state === "error") return answer.message;
  if (answer.state === "timeout") return "Не ответил за 20 с";
  if (answer.state === "stale") {
    return answer.message
      ? `Нет свежего ответа · прошлый опрос: ${answer.message}`
      : "Нет свежего ответа · показаны данные прошлого опроса";
  }
  return "Ответ получен";
}

/** One entry of a remote's own peer list (`node.peers` answer). */
export type RemotePeerEntry = {
  deviceId: string;
  deviceName: string;
  platform: string;
  appVersion: string;
};

/** The `node.peers` answer as entries, or null while it is not readable
 * (loading / error / timeout / unrecognized shape). */
export function peerEntries(answer: NodeAnswer | undefined): RemotePeerEntry[] | null {
  if (!answer) return null;
  if (answer.state === "loading" || answer.state === "error" || answer.state === "timeout") {
    return null;
  }
  const data = answer.data;
  const list = Array.isArray(data) ? data : ((data as { peers?: unknown[] } | null)?.peers ?? null);
  if (!Array.isArray(list)) return null;
  return list.map((entry) => {
    const peer = entry as Record<string, unknown> | null;
    return {
      deviceId: String(peer?.device_id ?? ""),
      deviceName: String(peer?.device_name ?? ""),
      platform: String(peer?.platform ?? ""),
      appVersion: String(peer?.app_version ?? ""),
    };
  });
}

/** The one-line state of a read that is not an ok answer. */
export function diagStateLine(answer: NodeAnswer | undefined): string {
  if (!answer || answer.state === "loading") return "Опрашиваем…";
  if (answer.state === "ok") return "Ответ получен";
  if (answer.state === "error") return answer.message;
  if (answer.state === "timeout") return "Узел не ответил за 20 с";
  return "Нет свежего ответа · показаны данные прошлого опроса";
}

/** The ok wordings of the control commands, shown when their answer lands. */
export const CONTROL_OK: Record<string, string> = {
  "node.sync.pause": "Пауза включена · канал управления остаётся живым",
  "node.sync.resume": "Синхронизация продолжена",
  "node.policy.set": "Политика сохранена",
  "node.revoke": "Ожидающее подключение отклонено",
  "node.device.disable": "Устройство отключено · доступ потерян при переподключении",
};

/** A control answer as the feedback line under its button: the interpret()
 * message on failure, the command's ok wording on success. */
export function controlLine(latest: { command: string; answer: NodeAnswer } | undefined): string {
  if (!latest) return "";
  const { command, answer } = latest;
  const okLabel = CONTROL_OK[command] ?? "Принято";
  if (answer.state === "loading") return "Выполняем…";
  if (answer.state === "ok") return okLabel;
  if (answer.state === "error") return answer.message;
  if (answer.state === "timeout") return "Узел не ответил за 20 с";
  return `Нет свежего ответа · ${answer.message ?? okLabel}`;
}

/** Any JSON answer as label/value rows, defensively: the diag payload shapes
 * are the ops contract's, so nothing here may throw on an unexpected shape. */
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
