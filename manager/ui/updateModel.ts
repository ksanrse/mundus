/**
 * The update screen's shared state and decisions, modeled after Atlas's
 * `update-model.ts` and `update-state.ts`: both the Settings card and the
 * bottom-right corner notice read the same phase and copy so they never
 * disagree.
 */
import { signal } from "nsh";
import type { ManagerState } from "@/state";

export type UpdateChannel = "stable" | "nightly";

export const UPDATE_CHANNEL_OPTIONS: { value: UpdateChannel; label: string }[] = [
  { value: "stable", label: "Stable" },
  { value: "nightly", label: "Nightly" },
];

/** Anything unknown reads as `stable`, so a bad value never opts into nightlies. */
export function channelFromStored(value: string | null | undefined): UpdateChannel {
  return value === "nightly" ? "nightly" : "stable";
}

export type UpdatePhase =
  | { kind: "idle" }
  | { kind: "checking" }
  | { kind: "available"; version: string }
  | { kind: "downloading"; version: string; percent: number }
  | { kind: "ready"; version: string }
  | { kind: "failed" };

/** When the last manual check ran in this session, for the settings card subtitle. */
export const lastCheckedAt = signal<number | null>(null);

/** Which notice key the user dismissed (`available:…`, `downloading:…`, `ready:…`).
 * Keying by phase+version means closing an `available` or `downloading` capsule
 * still lets the `ready` capsule surface once the download finishes. */
export const dismissedUpdateKey = signal<string | null>(null);

export function markUpdateChecked(now: number = Date.now()): void {
  lastCheckedAt.set(now);
}

export function dismissUpdateNotice(key: string): void {
  dismissedUpdateKey.set(key);
}

export function resetUpdateNoticeDismissal(): void {
  dismissedUpdateKey.set(null);
}

/** Whether the bottom-right update capsule should be mounted right now. */
export function updateNoticeVisible(updates: ManagerState["updates"]): boolean {
  const model = noticeModel(updates);
  return model !== null && dismissedUpdateKey() !== model.key;
}

/**
 * Dev-mode update simulator (modeled after Atlas's `devFakePorts` / `99.0.0-dev`):
 * local `0.1.0` / `-dev` builds always offer a synthetic `99.0.0-dev` (or
 * `99.0.0-nightly` on the nightly channel) update so check → download progress →
 * ready → restart can be exercised end-to-end without touching real binaries.
 */
const devSimUpdates = signal<ManagerState["updates"] | null>(null);
let devTimer: ReturnType<typeof setTimeout> | null = null;

function clearDevTimer() {
  if (devTimer !== null) {
    clearTimeout(devTimer);
    devTimer = null;
  }
}

export function isDevBuild(state: ManagerState): boolean {
  const version = state.engine.version || state.updates.currentVersion;
  return version === "0.1.0" || version.includes("-dev");
}

function devTargetVersion(channel: string): string {
  return channel === "nightly" ? "99.0.0-nightly" : "99.0.0-dev";
}

function devIdle(state: ManagerState): ManagerState["updates"] {
  const channel = channelFromStored(state.settings.updateChannel);
  return {
    state: "up_to_date",
    currentVersion: state.engine.version || state.updates.currentVersion || "0.1.0",
    newVersion: "",
    channel,
    canInstall: false,
    installSupported: true,
    percent: 0,
    deferred: false,
  };
}

function devAvailable(state: ManagerState): ManagerState["updates"] {
  const channel = channelFromStored(state.settings.updateChannel);
  return {
    state: "available",
    currentVersion: state.engine.version || state.updates.currentVersion || "0.1.0",
    newVersion: devTargetVersion(channel),
    channel,
    canInstall: false,
    installSupported: true,
    percent: 0,
    deferred: false,
  };
}

/** Returns the synthetic dev update state once checked, or idle until the user
 * clicks "Проверить" on dev builds. */
export function effectiveUpdates(state: ManagerState): ManagerState["updates"] {
  if (!isDevBuild(state)) return state.updates;
  return devSimUpdates() ?? devIdle(state);
}

/** Resets the dev simulation back to idle so the notice stays hidden until checked. */
export function resetDevUpdateSim(): void {
  clearDevTimer();
  devSimUpdates.set(null);
  resetUpdateNoticeDismissal();
}

/** Intercepts update commands on dev builds; returns true when handled locally. */
export function handleDevUpdateCommand(name: string, state: ManagerState): boolean {
  if (!isDevBuild(state)) return false;
  if (name === "updates.check") {
    clearDevTimer();
    const base = devAvailable(state);
    devSimUpdates.set({ ...base, state: "checking", percent: 0 });
    devTimer = setTimeout(() => {
      devTimer = null;
      markUpdateChecked();
      resetUpdateNoticeDismissal();
      devSimUpdates.set(devAvailable(state));
    }, 350);
    return true;
  }
  if (name === "updates.download") {
    clearDevTimer();
    const base = devAvailable(state);
    const steps = [8, 17, 26, 35, 44, 53, 62, 71, 80, 89, 96, 100];
    let index = 0;
    const tick = () => {
      const percent = steps[index];
      index += 1;
      if (percent < 100) {
        devSimUpdates.set({ ...base, state: "downloading", percent });
        devTimer = setTimeout(tick, 140);
      } else {
        devTimer = null;
        devSimUpdates.set({ ...base, state: "downloaded", canInstall: true, percent: 100 });
      }
    };
    devSimUpdates.set({ ...base, state: "downloading", percent: 2 });
    devTimer = setTimeout(tick, 120);
    return true;
  }
  if (name === "updates.install" || name === "updates.installNow") {
    // Nothing installs or restarts in dev mode: reset back to the available
    // 99.0.0 release so the whole flow can be tested again immediately.
    resetDevUpdateSim();
    return true;
  }
  return false;
}

/** Projects the Engine's `updater.status` snapshot into one unambiguous phase. */
export function phaseOf(updates: ManagerState["updates"]): UpdatePhase {
  if (updates.state === "checking") return { kind: "checking" };
  if (updates.state === "downloading" || (updates.percent > 0 && updates.percent < 100)) {
    const percent = Math.max(0, Math.min(100, Math.round(updates.percent)));
    return { kind: "downloading", version: updates.newVersion, percent };
  }
  if (updates.canInstall || updates.state === "downloaded") {
    return { kind: "ready", version: updates.newVersion };
  }
  if (updates.state === "available" && updates.newVersion) {
    return { kind: "available", version: updates.newVersion };
  }
  if (updates.state === "error") return { kind: "failed" };
  return { kind: "idle" };
}

/** "Версия 0.10.26" when known, matching Atlas's `versionLine`. */
export function versionLine(version: string | null | undefined): string {
  if (!version) return "Демо-сборка Mundus";
  return `Версия ${version}`;
}

/** Russian plurals: 1 минуту, 2 минуты, 5 минут; 11 минут, 21 минуту. */
function plural(n: number, forms: [string, string, string]): string {
  const mod10 = n % 10;
  const mod100 = n % 100;
  if (mod10 === 1 && mod100 !== 11) return forms[0];
  if (mod10 >= 2 && mod10 <= 4 && (mod100 < 12 || mod100 > 14)) return forms[1];
  return forms[2];
}

/** "Проверено 5 минут назад.", pure so tests need no clock. */
export function lastCheckedLabel(checkedAt: number | null, now: number = Date.now()): string {
  if (checkedAt === null) return "Проверка ещё не выполнялась.";
  const minutes = Math.max(0, Math.round((now - checkedAt) / 60_000));
  if (minutes < 1) return "Проверено только что.";
  if (minutes < 60) {
    return `Проверено ${minutes} ${plural(minutes, ["минуту", "минуты", "минут"])} назад.`;
  }
  const hours = Math.round(minutes / 60);
  if (hours < 24) {
    return `Проверено ${hours} ${plural(hours, ["час", "часа", "часов"])} назад.`;
  }
  const days = Math.round(hours / 24);
  return `Проверено ${days} ${plural(days, ["день", "дня", "дней"])} назад.`;
}

/** The single action button the Settings update card offers for the current phase. */
export function updateAction(
  updates: ManagerState["updates"],
  hasVersion: boolean,
): {
  label: string;
  disabled: boolean;
  selected: boolean;
  command: string | null;
} {
  const phase = phaseOf(updates);
  switch (phase.kind) {
    case "checking":
      return { label: "Проверяем…", disabled: true, selected: false, command: null };
    case "downloading":
      return { label: "Скачиваем…", disabled: true, selected: false, command: null };
    case "available":
      return { label: "Скачать", disabled: false, selected: true, command: "updates.download" };
    case "ready":
      return {
        label: "Перезапустить",
        disabled: false,
        selected: true,
        command: "updates.install",
      };
    default:
      return {
        label: "Проверить",
        disabled: !updates.installSupported && !hasVersion,
        selected: false,
        command: "updates.check",
      };
  }
}

/** The Settings card's main line, matching Atlas's `UpdatesSection` + `statusText`. */
export function updateHeadline(updates: ManagerState["updates"], version: string): string {
  const phase = phaseOf(updates);
  switch (phase.kind) {
    case "checking":
      return "Ищем обновление…";
    case "available":
      return `Доступна версия ${phase.version}.`;
    case "downloading":
      return phase.percent > 0 ? `Скачано ${phase.percent}%.` : "Скачиваем обновление…";
    case "ready":
      return phase.version
        ? `Версия ${phase.version} скачана и ждёт перезапуска.`
        : "Обновление скачано и ждёт перезапуска.";
    case "failed":
      return "Не удалось проверить обновления.";
    default:
      if (!version) return "Демо-сборка Mundus";
      if (lastCheckedAt() !== null) return "У вас актуальная версия Mundus";
      return versionLine(version);
  }
}

/** The Settings card's muted line below the headline. */
export function updateSubtitle(updates: ManagerState["updates"], version: string): string | null {
  const phase = phaseOf(updates);
  if (phase.kind === "available" || phase.kind === "downloading" || phase.kind === "ready") {
    return version ? `Текущая версия ${version}` : null;
  }
  const checked = lastCheckedAt();
  if (checked !== null) return lastCheckedLabel(checked);
  if (!updates.installSupported && !version) {
    return "Обновления работают только в установленном приложении";
  }
  return null;
}

/** What the corner capsule shows; null while there is nothing to announce. */
export interface UpdateNoticeModel {
  key: string;
  text: string;
  action: string | null;
  command: string | null;
  busy: boolean;
  ready: boolean;
  percent: number | null;
}

export function noticeModel(updates: ManagerState["updates"]): UpdateNoticeModel | null {
  const phase = phaseOf(updates);
  switch (phase.kind) {
    case "downloading":
      return {
        key: `downloading:${phase.version}`,
        text:
          phase.percent > 0 ? `Скачиваем обновление… ${phase.percent}%` : "Скачиваем обновление…",
        action: null,
        command: null,
        busy: true,
        ready: false,
        percent: phase.percent,
      };
    case "ready":
      return {
        key: `ready:${phase.version}`,
        text: phase.version ? `Версия ${phase.version} готова` : "Обновление готово",
        action: "Перезапустить",
        command: "updates.install",
        busy: false,
        ready: true,
        percent: null,
      };
    case "available":
      if (updates.deferred) return null;
      return {
        key: `available:${phase.version}`,
        text: `Доступна версия ${phase.version}`,
        action: "Скачать",
        command: "updates.download",
        busy: false,
        ready: false,
        percent: null,
      };
    default:
      return null;
  }
}
