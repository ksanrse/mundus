/**
 * The Manager's mirror of what the host pushes into the page. The Rust module `manager`
 * fills it from the Engine (`/v1/health`, `/v1/info`, `/v1/rpc`); without the
 * host — `nsh dev`, `nsh test`, a browser — `demoState` keeps every page
 * readable instead of blank.
 */
import { signal } from "nsh";
import { emptyObsidianImportState, type ObsidianImportState } from "@/obsidianImportTypes";

/** What the bridge and the poller report: a stopped Engine simply stops
 * answering, so that is `unreachable`, not a state of its own. */
export type EngineStatus = "running" | "starting" | "stopping" | "stopped" | "unreachable";

export type DeviceRow = {
  id: string;
  name: string;
  status: "online" | "offline";
  platform: string;
  current: boolean;
};

/** The sync modes the kernel's selective-sync profile supports. */
export type SyncMode = "full" | "metadata" | "none";

/** One rule in the device's sync policy: what this device receives for one
 * resource kind (a type or a dataset). The profile is receiver-owned and
 * authoritative — each sender caches it as an AcceptedPeerSyncPolicy and
 * honors it when deciding what to send back. `filter` is the kernel's
 * FilterV1 JSON; an empty object matches everything. */
export type SyncPolicyRule = {
  resourceKind: string;
  resourceId: string;
  mode: SyncMode;
  filter: Record<string, unknown>;
};

/** The local device's receive-side data-selection profile, from
 * `sync.policy.get`. The profile is receiver-owned: this device declares what
 * it accepts, and each peer honors that declaration when sending. Narrowing
 * a mode never deletes local data; widening uses the kernel's existing
 * backfill — both are the Engine's behaviour, not the Manager's.
 *
 * An active profile with zero rules receives NOTHING: the kernel's
 * `SelectiveSyncProfile::rule` defaults a missing rule to `SyncMode::None`.
 * This is stricter than no profile at all, where the policy identity is
 * inactive and legacy sync exchanges everything. */
export type SyncPolicy = {
  profileId: string;
  revision: number;
  name: string;
  active: boolean;
  rules: SyncPolicyRule[];
};

/** One device in the trust registry, from `devices.snapshot`. `enabled` is
 * the trust anchor's status: `false` means the device has been revoked
 * (`devices.disable`), which is separate from `sync.disconnect` dropping a
 * live connection. */
export type RegistryDevice = {
  deviceId: string;
  displayName: string | null;
  enabled: boolean;
};

/** The trust registry, from `devices.snapshot`. */
export type DeviceRegistry = {
  localDeviceId: string;
  devices: RegistryDevice[];
};

/** A device that Hello'd us and waits for «Принять / Отклонить» (KOS-369). */
export type PairingRequest = { id: string; name: string; platform: string; appVersion: string };

/** One piece of the data folder. `detail` is the Engine's own split of it.
 * `cleanable` is the Engine's verdict: only rows it allows may be deleted. */
export type StoragePart = {
  id: string;
  label: string;
  description: string;
  size: string;
  bytes: number;
  cleanable?: boolean;
  detail?: StoragePart[];
};

export type BackupRow = { id: string; size: string; modified: number };

/** The periods the Activity page offers. The page turns one into the local
 * range it asks for: a week is the six local days before today, a year is
 * 365 of them, and «всё время» is the longest range the Manager reads. */
export type ActivityPeriod = "week" | "month" | "year" | "all";

/** One application's time inside the period. Active and idle are kept apart
 * because the Engine's spans mark them apart: idle is the person away with the
 * window still in front, which is not time spent in the app. */
export type ActivityApp = { id: string; name: string; activeMs: number; idleMs: number };

/** One stretch an app was in the foreground, as the drilldown lists it. */
export type ActivityInterval = { startMs: number; endMs: number; idle: boolean };

/** One column of the page's chart: the time one day (or one month, for a long
 * period) holds, starting at that day's or month's first instant. `apps` is the
 * column's breakdown — the hover stacks the column by app. */
export type ActivityBucket = {
  startMs: number;
  activeMs: number;
  idleMs: number;
  apps?: { id: string; activeMs: number }[];
};

export type AppIconVariant = "dynamic" | "light" | "dark" | "color";

/** One app's stretches, sliced from the read the page already made. */
export type ActivityDetail = { id: string; intervals: ActivityInterval[] };

/** The period an answer belongs to, and what it found in it. */
export type ActivityState = {
  period: ActivityPeriod;
  /** The local range the page asked for, in unix milliseconds. */
  fromMs: number;
  toMs: number;
  activeMs: number;
  idleMs: number;
  /** The chart's columns for the period: per day for a week or a month, per
   * month for a year or all time. */
  buckets?: ActivityBucket[];
  apps: ActivityApp[];
  /** A read that partly failed. The totals are missing that piece, and the
   * page says so instead of pretending the period was quiet. */
  warning?: string | null;
  /** The read failed. The page shows the Engine's words, not zeros. */
  error?: string | null;
};

/** The answer to «Сообщить об ошибке» / «Предложить идею». The Engine collects
 * the logs itself, so the dialog shows either the ticket it filed or why it
 * could not. `null` until the user sends something in this session. */
export type ReportResult =
  | { state: "sending" }
  | { state: "done"; identifier: string; url: string }
  | { state: "failed"; error: string };

/** The last answer to a `node.status` ask, as the bridge lands it in the
 * state: the relayed status envelope's `data` on success, or the interpret()
 * message on any failure. One slot, overwritten by every answer — the Nodes
 * sections match answers to their asks by the node id and by what the slot
 * held when the ask went out (`nodesAsk.ts`). */
export type NodeStatusAnswer = {
  node: string;
  ok: boolean;
  data?: unknown;
  error?: string;
};

/** The last answer to a `node.*` management ask (`node.peers`,
 * `node.diag.summary`, `node.diag.storage` — dispatched by the bridge from
 * PR #370 on), same one-slot shape with the command name attached. */
export type NodeOpAnswer = {
  command: string;
  node: string;
  ok: boolean;
  data?: unknown;
  error?: string;
};

/** The last `connectors.*` answer, landed by the bridge in `connectorOp`
 * like `nodeOp` ({command, id?, node?, ok, data|error}) — the fixed contract
 * the connectors runtime section builds against; the bridge worker's slice
 * owns the dispatch. `node` echoes the target of a remote run when the
 * bridge carries it (the conn-bridge2 extension). */
export type ConnectorOpAnswer = {
  command: string;
  id?: string;
  node?: string;
  ok: boolean;
  data?: unknown;
  error?: string;
};

export type ManagerState = {
  /** Which keys the host has been answered for at least once this session: a
   * page draws a skeleton until its own key is here, so a read in flight never
   * reads as «nothing here». Absent without a host (`nsh dev`, the tests read
   * the demo state as already read). */
  read?: Record<string, boolean>;
  /** The last `node.status` answer, landed by the bridge's node client. */
  nodeStatus?: NodeStatusAnswer;
  /** The last `node.*` management answer (PR #370 commands). */
  nodeOp?: NodeOpAnswer;
  /** The last `connectors.*` answer (install / run / list contract). */
  connectorOp?: ConnectorOpAnswer;
  /** The last report this window sent; absent while none is being written. */
  report?: ReportResult | null;
  engine: { status: EngineStatus; version: string; channel: string; port: number };
  client: { name: string };
  product: { bundleId?: string };
  sync: {
    running: boolean;
    /** The pairing code this computer showed, until the user hides it. */
    ownCode?: string;
    incoming: PairingRequest[];
    peers: DeviceRow[];
  };
  /** The local device's data-selection profile, from `sync.policy.get`. */
  syncPolicy: SyncPolicy;
  /** The trust registry, from `devices.snapshot`: which devices are trusted. */
  registry: DeviceRegistry;
  /** What the Activity page last read, for the period it last asked for. */
  activity: ActivityState;
  /** Which connectors hold a local credential (never the credential itself):
   * `{ [id]: { connected: true } }`. */
  connectors?: Record<string, { connected: boolean }> & {
    /** The answer to the last `connectors.auth.check`, with its nonce. */
    check?: { id: string; ok: boolean; nonce: number };
  };
  /** `parts` is the Engine's own list of what the data folder holds. */
  storage: { size: string; parts: StoragePart[] };
  backups: BackupRow[];
  updates: {
    state: string;
    currentVersion: string;
    newVersion: string;
    channel: string;
    /// A package is downloaded and ready to install — not "this platform can
    /// install at all" (that is `installSupported`).
    canInstall: boolean;
    installSupported: boolean;
    percent: number;
    /// «Пропустить» нажат на этой версии: Engine поставит её при выходе, поэтому
    /// диалог запуска про неё больше не спрашивает.
    deferred: boolean;
  };
  settings: {
    autostart: boolean;
    telemetry: boolean;
    autoCrashReport: boolean;
    /// Канал обновлений: `stable` — только стабильные выпуски, `nightly` — ещё
    /// и ночные сборки.
    updateChannel: string;
    /// Сколько снимков базы держит Engine в `backups/` (ротация по количеству).
    backupRetentionCount: number;
    appIcon?: AppIconVariant;
  };
  obsidianImport?: ObsidianImportState;
};

/** Demo columns for the chart, so `nsh dev` has a week, a month and a year to
 * draw: a deterministic wave over the 400 days back from local midnight, one
 * bucket per day the way a short period answers, each split across the demo
 * apps the way the hover stack shows them. */
function demoBuckets(): ActivityBucket[] {
  const dayMs = 86_400_000;
  const now = new Date();
  const today = new Date(now.getFullYear(), now.getMonth(), now.getDate()).getTime();
  // The demo apps and their usual share of a day, with a per-app wave so the
  // stacked hover reads as different apps on different days.
  const shares: [string, number, number][] = [
    ["app-vscode", 0.45, 2.3],
    ["app-browser", 0.25, 5.1],
    ["app-ghostty", 0.15, 1.2],
    ["app-figma", 0.15, 8.4],
  ];
  const buckets: ActivityBucket[] = [];
  for (let back = 399; back >= 0; back -= 1) {
    const weekend = back % 7 === 5 || back % 7 === 6;
    const wave = 0.5 + 0.5 * Math.sin(back / 3.1) * Math.cos(back / 7.7);
    const activeMs = Math.round((2 + 9 * wave) * (weekend ? 0.3 : 1) * 3_600_000);
    const apps = shares.map(([id, share, phase]) => ({
      id,
      activeMs: Math.round(activeMs * share * (0.6 + 0.4 * Math.sin(back / phase + phase))),
    }));
    buckets.push({
      startMs: today - back * dayMs,
      activeMs,
      idleMs: Math.round(activeMs * 0.2),
      apps,
    });
  }
  return buckets;
}

export const demoState: ManagerState = {
  engine: {
    status: "running",
    version: "0.10.26",
    channel: "production",
    // Demo only: the real port comes from `engine.lock.json`.
    port: 47_321,
  },
  client: { name: "Этот компьютер" },
  product: { bundleId: "computer.mundus.app" },
  sync: {
    running: true,
    incoming: [],
    peers: [
      { id: "desktop", name: "Мастерская", status: "online", platform: "windows", current: false },
      { id: "phone", name: "Pixel 9", status: "offline", platform: "android", current: false },
    ],
  },
  syncPolicy: {
    profileId: "demo-profile",
    revision: 1,
    name: "Это устройство",
    active: true,
    rules: [
      {
        resourceKind: "type",
        resourceId: "core.task",
        mode: "full",
        filter: { version: 1, where: { and: [] } },
      },
      {
        resourceKind: "dataset",
        resourceId: "usage",
        mode: "metadata",
        filter: {},
      },
    ],
  },
  registry: {
    localDeviceId: "this-device",
    devices: [
      { deviceId: "this-device", displayName: null, enabled: true },
      { deviceId: "desktop", displayName: "Мастерская", enabled: true },
      { deviceId: "phone", displayName: "Pixel 9", enabled: false },
    ],
  },
  // Demo only, so `nsh dev` has a period to draw: the numbers are milliseconds,
  // the same unit the Engine's spans answer in.
  activity: {
    period: "week",
    fromMs: 0,
    toMs: 0,
    activeMs: 12_690_000,
    idleMs: 2_460_000,
    buckets: demoBuckets(),
    apps: [
      { id: "app-vscode", name: "Visual Studio Code", activeMs: 5_760_000, idleMs: 900_000 },
      { id: "app-figma", name: "Figma", activeMs: 2_460_000, idleMs: 600_000 },
      { id: "app-ghostty", name: "Ghostty", activeMs: 2_280_000, idleMs: 240_000 },
      { id: "app-browser", name: "Браузер", activeMs: 2_190_000, idleMs: 720_000 },
    ],
  },
  storage: {
    size: "1.8 ГБ",
    parts: [],
  },
  connectors: { hevy: { connected: true } },
  // The Engine's database is `ark.db`, so its backups carry that name.
  backups: [
    { id: "ark.db.backup-2026-11-07-201738", size: "3.9 МБ", modified: 1_794_082_659_398 },
    { id: "ark.db.backup-2026-11-04-151322", size: "475 КБ", modified: 1_793_805_202_952 },
  ],
  updates: {
    state: "available",
    currentVersion: "0.10.26",
    newVersion: "0.10.27",
    channel: "production",
    canInstall: false,
    installSupported: true,
    percent: 0,
    deferred: false,
  },
  settings: {
    autostart: true,
    telemetry: false,
    autoCrashReport: true,
    updateChannel: "stable",
    backupRetentionCount: 7,
    appIcon: "dynamic",
  },
  obsidianImport: emptyObsidianImportState,
};

/**
 * Whether the host has answered a page's own key at least once. Without a host
 * (the demo, the tests) there is nothing to wait for, so everything reads as
 * answered; a host always sends `read`, and it starts empty.
 */
export function isRead(state: ManagerState, key: string): boolean {
  if (!state.read) return true;
  return state.read[key] === true;
}

export function statusLabel(status: EngineStatus): string {
  switch (status) {
    case "running":
      return "Работает";
    case "starting":
      return "Запускается";
    case "stopping":
      return "Останавливается";
    case "stopped":
      return "Остановлен";
    default:
      return "Нет связи";
  }
}

/** Milliseconds as a person reads them: hours and minutes, and seconds only
 * when there is nothing bigger to say. */
export function duration(milliseconds: number): string {
  const total = Math.max(0, Math.round(milliseconds / 1000));
  const hours = Math.floor(total / 3600);
  const minutes = Math.floor((total % 3600) / 60);
  if (hours) return minutes ? `${hours} ч ${minutes} мин` : `${hours} ч`;
  if (minutes) return `${minutes} мин`;
  return `${total} с`;
}

/**
 * The product version, as the Engine reports it. The Manager's crate version is
 * its own business and never stands in for it: with the Engine down the pages
 * show no version rather than a wrong one.
 */
export function productVersion(state: ManagerState): string {
  return state.engine.status === "running" ? state.engine.version : "";
}

/** The drilldown the bridge last answered: one app's stretches, or nothing
 * while the page has not asked. */
export const activityDetail = signal<ActivityDetail | null>(null);

/** The last answer per activity period, kept as the window opens reads all
 * four: switching the period shows the cached read at once, while a fresh one
 * loads behind it. */
export const activityByPeriod = signal<Partial<Record<ActivityPeriod, ActivityState>>>({});

/** Caches one activity read only when it actually differs, so unrelated state
 * pushes do not trigger reactive churn on the Activity page. */
export function rememberActivity(next: ActivityState): void {
  const current = activityByPeriod();
  const prev = current[next.period];
  if (
    prev &&
    prev.activeMs === next.activeMs &&
    prev.idleMs === next.idleMs &&
    prev.error === next.error &&
    prev.warning === next.warning &&
    prev.fromMs === next.fromMs &&
    prev.toMs === next.toMs &&
    (prev.buckets?.length ?? 0) === (next.buckets?.length ?? 0) &&
    prev.apps.length === next.apps.length
  ) {
    return;
  }
  activityByPeriod.set({ ...current, [next.period]: next });
}
