/**
 * The Manager's mirror of what the host pushes into the page. `manager.bridge`
 * fills it from the Engine (`/v1/health`, `/v1/info`, `/v1/rpc`); without the
 * host — `nsh dev`, `nsh test`, a browser — `demoState` keeps every page
 * readable instead of blank.
 */
import { signal } from "nsh";

/** The combination the Manager's event tap read, handed to the page that asked
 * for it: the widget shows nothing of its own while the keys are held, and the
 * page stores the result as a setting. */
export const hotkeyCaptured = signal("");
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

/** A device that Hello'd us and waits for «Принять / Отклонить» (KOS-369). */
export type PairingRequest = { id: string; name: string; platform: string; appVersion: string };

export type HexModelEntry = {
  id: string;
  name: string;
  installed: boolean;
  verified: boolean;
  selected: boolean;
  downloadBytes?: number | null;
};

export type HexStatus = {
  state: string;
  installed: boolean;
  running: boolean;
  compatible: boolean;
  version?: string | null;
  apiVersion?: string | null;
  model?: string | null;
  models?: HexModelEntry[];
  hotkeyConflict: boolean;
  hexHotkey?: string | null;
  launchOnLogin?: boolean;
  showDockIcon?: boolean;
  showMenuBarIcon?: boolean;
  error?: string | null;
};

export type LocalModelRow = {
  id: string;
  name: string;
  fileName: string;
  format: string;
  path: string;
  sizeBytes: number;
  size: string;
  active: boolean;
  system: boolean;
  deletable: boolean;
  isDir: boolean;
};

export type ModelsState = {
  root: string;
  totalBytes: number;
  totalSize: string;
  formats: string[];
  models: LocalModelRow[];
};

/** One piece of the data folder. `detail` is the Engine's own split of it. */
export type StoragePart = {
  id: string;
  label: string;
  description: string;
  size: string;
  bytes: number;
  detail?: StoragePart[];
};

export type BackupRow = { id: string; size: string; modified: number };

/** One plugin, from the catalog or from the installed list: the page compares
 * the two by `id`, so both sides carry the same fields. */
export type PluginRow = {
  id: string;
  name: string;
  summary: string;
  /** The installed version; empty for a catalog entry, which has none yet. */
  version: string;
  running: boolean;
  /** Whether the plugin brought a program of its own (a builtin has none). */
  executable: boolean;
};

/** What a plugin setting holds: a key, a switch, a number, a choice — or
 * nothing yet. One owner claims it (`PluginSetting`), so the pages never pass
 * around "some JSON". */
export type SettingValue = string | number | boolean | null;

/** A setting as the plugin's manifest declares it. The Engine validates
 * against these, so a page can render any plugin without knowing it. */
export type PluginSetting =
  | { key: string; label: string; hint?: string; kind: { type: "text" }; value: SettingValue }
  | { key: string; label: string; hint?: string; kind: { type: "toggle" }; value: SettingValue }
  | {
      key: string;
      label: string;
      hint?: string;
      kind: { type: "number"; min: number; max: number };
      value: SettingValue;
    }
  | {
      key: string;
      label: string;
      hint?: string;
      kind: { type: "choice"; options: { value: SettingValue; label: string }[] };
      value: SettingValue;
    }
  | {
      key: string;
      label: string;
      hint?: string;
      kind: { type: "switch"; on: SettingValue; off: SettingValue };
      value: SettingValue;
    };

export type PluginManifest = {
  id: string;
  name: string;
  summary?: string;
  settings: PluginSetting[];
  /** Where the numbers on the page come from: the Engine reads this block,
   * calls the operation and hands back ready values. */
  stats?: { op: string; title?: string } | null;
};

/** One number on a plugin's page, already resolved by the Engine. */
export type PluginStat = {
  key: string;
  label: string;
  /** How to print it: a count, a count of words, or seconds as time. */
  format: string;
  value: number | string | null;
};

/** The numbers a plugin's page shows: a heading and its rows. */
export type PluginStats = { title: string; fields: PluginStat[] };

/** One press of «Обновить»: the Engine is still working on it, or it said why
 * it could not. An install downloads for minutes, so the row draws this instead
 * of looking like nothing happened. */
export type PluginInstall = { state: "running" } | { state: "failed"; error: string };

export type PluginsState = {
  /** What can be installed. `stale` says the Engine kept yesterday's copy. */
  catalog: { available: PluginRow[]; stale: boolean; url: string };
  installed: PluginRow[];
  /** The newest release the registry names, per plugin id: what an installed
   * plugin is compared with to name an update. Absent for a builtin, and empty
   * while the Engine has not asked the registry. */
  releases: Record<string, { version: string; tag: string }>;
  /** The plugin an install is running for, per plugin id, and the last one that
   * failed. Absent until a press, and cleared when an install succeeds. */
  installs?: Record<string, PluginInstall>;
  /** The plugin whose page is open: its manifest and stored settings. */
  current: {
    id: string;
    manifest: PluginManifest | null;
    values: Record<string, SettingValue>;
    /** Statistics the Engine resolved for this page; absent when the plugin
     * declares none. */
    stats?: PluginStats | null;
    /** True until the Engine answers for this page. */
    loading: boolean;
  } | null;
};

export type ConnectorRow = {
  id: string;
  name: string;
  connected: boolean;
  kind: string;
  detail: string;
};

/** The answer to «Сообщить об ошибке» / «Предложить идею». The Engine collects
 * the logs itself, so the dialog shows either the ticket it filed or why it
 * could not. `null` until the user sends something in this session. */
export type ReportResult =
  | { state: "sending" }
  | { state: "done"; identifier: string; url: string }
  | { state: "failed"; error: string };

export type ManagerState = {
  /** Which keys the host has been answered for at least once this session: a
   * page draws a skeleton until its own key is here, so a read in flight never
   * reads as «nothing here». Absent without a host (`nsh dev`, the tests read
   * the demo state as already read). */
  read?: Record<string, boolean>;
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
  hex?: HexStatus | null;
  models: ModelsState;
  usage: { todayMinutes: number; weekMinutes: number; top: { name: string; minutes: number }[] };
  /** `parts` is the Engine's own list of what the data folder holds. */
  storage: { dataDir: string; size: string; parts: StoragePart[] };
  backups: BackupRow[];
  connectors: ConnectorRow[];
  plugins: PluginsState;
  /** The global hotkey: the Manager's own event tap, and whether macOS lets it
   * watch the keyboard. The Engine cannot answer this — the grant belongs to
   * the program the person toggled in System Settings. */
  hotkey: { running: boolean; listenAccess: boolean; capturing: boolean; held: string[] };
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
  };
};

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
  hex: {
    state: "ready",
    installed: true,
    running: true,
    compatible: true,
    version: "0.9.5",
    apiVersion: "2",
    model: "parakeet_ultra",
    models: [
      {
        id: "parakeet_ultra",
        name: "Parakeet Ultra",
        installed: true,
        verified: true,
        selected: true,
        downloadBytes: 420_000_000,
      },
      {
        id: "parakeet-v3",
        name: "Parakeet v3",
        installed: false,
        verified: false,
        selected: false,
        downloadBytes: 640_000_000,
      },
    ],
    hotkeyConflict: false,
    hexHotkey: "Ctrl+Space",
    launchOnLogin: false,
    showDockIcon: false,
    showMenuBarIcon: false,
    error: null,
  },
  models: {
    root: "C:\\Users\\you\\AppData\\Local\\Mundus\\models",
    totalBytes: 420_050_000,
    totalSize: "420 МБ",
    formats: ["gguf"],
    models: [
      {
        id: "gguf/parakeet-ultra-Q8_0.gguf",
        name: "Parakeet Ultra",
        fileName: "parakeet-ultra-Q8_0.gguf",
        format: "gguf",
        path: "C:\\Users\\you\\AppData\\Local\\Mundus\\models\\gguf\\parakeet-ultra-Q8_0.gguf",
        sizeBytes: 420_000_000,
        size: "420 МБ",
        active: true,
        system: false,
        deletable: true,
        isDir: false,
      },
      {
        id: "gguf/silero-vad-v6.2-F32.gguf",
        name: "Silero VAD (системная)",
        fileName: "silero-vad-v6.2-F32.gguf",
        format: "gguf",
        path: "C:\\Users\\you\\AppData\\Local\\Mundus\\models\\gguf\\silero-vad-v6.2-F32.gguf",
        sizeBytes: 50_000,
        size: "50 КБ",
        active: false,
        system: true,
        deletable: false,
        isDir: false,
      },
    ],
  },
  usage: {
    todayMinutes: 214,
    weekMinutes: 1_486,
    top: [
      { name: "Visual Studio Code", minutes: 96 },
      { name: "Figma", minutes: 41 },
      { name: "Ghostty", minutes: 38 },
    ],
  },
  storage: {
    dataDir: "C:\\Users\\you\\AppData\\Roaming\\Mundus",
    size: "1.8 ГБ",
    parts: [],
  },
  // The Engine's database is `ark.db`, so its backups carry that name.
  backups: [
    { id: "ark.db.backup-2026-11-07-201738", size: "3.9 МБ", modified: 1_794_082_659_398 },
    { id: "ark.db.backup-2026-11-04-151322", size: "475 КБ", modified: 1_793_805_202_952 },
  ],
  connectors: [
    {
      id: "greatfrontend",
      name: "GreatFrontend",
      connected: true,
      kind: "learning",
      detail: "63 задачи",
    },
    {
      id: "leetcode",
      name: "LeetCode",
      connected: false,
      kind: "learning",
      detail: "Не подключено",
    },
  ],
  hotkey: { running: true, listenAccess: true, capturing: false, held: [] },
  plugins: {
    catalog: {
      available: [
        {
          id: "com.kosmos.dictation",
          name: "Диктовка",
          summary: "Речь в текст по горячей клавише",
          version: "",
          running: false,
          executable: false,
        },
      ],
      stale: false,
      url: "https://raw.githubusercontent.com/makekosmos/cortex/main/plugins/catalog.json",
    },
    installed: [
      {
        id: "com.kosmos.dictation",
        name: "Диктовка",
        summary: "Речь в текст по горячей клавише",
        version: "0.5.2",
        running: false,
        executable: true,
      },
    ],
    // Demo only: an older install than the registry's newest, so the pages in
    // `nsh dev` have an update to draw.
    releases: { "com.kosmos.dictation": { version: "0.5.3", tag: "dictation-v0.5.3" } },
    current: null,
  },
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
  },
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

export function minutes(value: number): string {
  const hours = Math.floor(value / 60);
  const rest = value % 60;
  if (!hours) return `${rest} мин`;
  return rest ? `${hours} ч ${rest} мин` : `${hours} ч`;
}

/**
 * The product version, as the Engine reports it. The Manager's crate version is
 * its own business and never stands in for it: with the Engine down the pages
 * show no version rather than a wrong one.
 */
export function productVersion(state: ManagerState): string {
  return state.engine.status === "running" ? state.engine.version : "";
}
