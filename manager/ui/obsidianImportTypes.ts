/** Типы состояния и ответов Engine (`import.obsidian.*`) для мастера импорта Obsidian. */

export type PeriodKind = "daily" | "weekly" | "monthly" | "quarterly" | "yearly";
export type PeriodPlacement = "start" | "end";

export type PeriodicRule = {
  asJournal: boolean;
  placement: PeriodPlacement;
};

export type PeriodicSelection = {
  weekly: PeriodicRule;
  monthly: PeriodicRule;
  quarterly: PeriodicRule;
  yearly: PeriodicRule;
};

export type DiscoveredVault = {
  path: string;
  name: string;
  exists: boolean;
};

export type FolderCandidate = {
  path: string;
  name: string;
  fileCount: number;
  suggestedJournalCount: number;
  maybeJournal: boolean;
  reason?: string | null;
};

export type FileCandidate = {
  relPath: string;
  title: string;
  folder: string;
  suggestedJournal: boolean;
  maybeJournal: boolean;
  reason?: string | null;
  period?: PeriodKind | null;
  resolvedDate: string;
  dateSource: string;
  sizeBytes: number;
  tagsCount: number;
  linksCount: number;
  embedsCount: number;
};

export type PeriodicBucketSummary = {
  kind: PeriodKind;
  count: number;
  sampleTitle: string;
  sampleStartDate: string;
  sampleEndDate: string;
};

export type ImageInventory = {
  totalCount: number;
  totalBytes: number;
  overLimitCount: number;
};

export type ScanPlan = {
  vaultPath: string;
  vaultName: string;
  folders: FolderCandidate[];
  files: FileCandidate[];
  periodicSummary: PeriodicBucketSummary[];
  images: ImageInventory;
  skipped: {
    templates: number;
    hidden: number;
    scripts: number;
    unsupported: { relPath: string; reason: string }[];
  };
  stats: {
    totalMarkdown: number;
    suggestedJournalCount: number;
    maybeJournalCount: number;
    regularNotesCount: number;
    totalLinks: number;
    unresolvedLinks: number;
    totalTags: number;
    scanDurationMs: number;
  };
};

export type ImportReport = {
  vaultPath: string;
  created: number;
  updated: number;
  unchanged: number;
  notesImported: number;
  journalImported: number;
  tagsCreated: number;
  linksCreated: number;
  imagesStored: number;
  imagesSkippedOverLimit: number;
  imagesStoredBytes: number;
  skippedTemplates: number;
  skippedUnsupported: number;
  unresolvedLinks: string[];
  durationMs: number;
};

export type ImportJobStatus = {
  jobId: string;
  status: "idle" | "running" | "done" | "error" | "cancelled";
  phase: string;
  current: number;
  total: number;
  currentFile: string;
  report?: ImportReport | null;
  error?: string | null;
};

export type ObsidianImportState = {
  vaults: DiscoveredVault[];
  vaultsLoaded: boolean;
  picking: boolean;
  pickedPath: string;
  scanState: "idle" | "loading" | "ready" | "error";
  scanError?: string | null;
  scan?: ScanPlan | null;
  job: ImportJobStatus;
};

export const emptyObsidianImportState: ObsidianImportState = {
  vaults: [],
  vaultsLoaded: false,
  picking: false,
  pickedPath: "",
  scanState: "idle",
  scanError: null,
  scan: null,
  job: {
    jobId: "",
    status: "idle",
    phase: "",
    current: 0,
    total: 0,
    currentFile: "",
    report: null,
    error: null,
  },
};

export const defaultPeriodicSelection = (): PeriodicSelection => ({
  weekly: { asJournal: false, placement: "end" },
  monthly: { asJournal: false, placement: "end" },
  quarterly: { asJournal: false, placement: "end" },
  yearly: { asJournal: false, placement: "end" },
});

export function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} Б`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} КБ`;
  if (bytes < 1024 * 1024 * 1024) return `${(bytes / (1024 * 1024)).toFixed(2)} МБ`;
  return `${(bytes / (1024 * 1024 * 1024)).toFixed(2)} ГБ`;
}

export function formatShortDate(iso: string): string {
  if (!iso) return "";
  if (/^\d{4}-\d{2}-\d{2}$/.test(iso)) return iso;
  const date = new Date(iso);
  if (Number.isNaN(date.getTime())) return iso.slice(0, 10);
  const year = date.getFullYear();
  const month = String(date.getMonth() + 1).padStart(2, "0");
  const day = String(date.getDate()).padStart(2, "0");
  return `${year}-${month}-${day}`;
}

export function periodLabel(kind: PeriodKind): string {
  switch (kind) {
    case "weekly":
      return "Недельные заметки";
    case "monthly":
      return "Месячные заметки";
    case "quarterly":
      return "Квартальные заметки";
    case "yearly":
      return "Годовые заметки";
    default:
      return "Ежедневные";
  }
}

export function periodPlacementLabel(
  kind: Exclude<PeriodKind, "daily">,
  placement: PeriodPlacement,
): string {
  const edge = placement === "start" ? "В начало" : "В конец";
  switch (kind) {
    case "weekly":
      return `${edge} недели`;
    case "monthly":
      return `${edge} месяца`;
    case "quarterly":
      return `${edge} квартала`;
    case "yearly":
      return `${edge} года`;
  }
}
