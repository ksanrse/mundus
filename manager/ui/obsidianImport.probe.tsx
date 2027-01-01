import { mount, signal, Text, View } from "nsh";
import type { CommandArgs } from "@/commands";
import { cobaltFoundry } from "@/nsh-ui";
import { emptyObsidianImportState, type ImportReport, type ScanPlan } from "@/obsidianImportTypes";
import { ObsidianImportPage } from "@/pages/obsidianImport";
import { demoState, type ManagerState } from "@/state";

const SAMPLE_SCAN: ScanPlan = {
  vaultPath: "/tmp/DemoVault",
  vaultName: "DemoVault",
  folders: [
    {
      path: "Дневник",
      name: "Дневник",
      fileCount: 2,
      suggestedJournalCount: 1,
      maybeJournal: false,
      reason: "Папка дневника",
    },
    {
      path: "Заметки",
      name: "Заметки",
      fileCount: 2,
      suggestedJournalCount: 0,
      maybeJournal: true,
      reason: null,
    },
  ],
  files: [
    {
      relPath: "Дневник/15.02.2025.md",
      title: "15.02.2025",
      folder: "Дневник",
      suggestedJournal: true,
      maybeJournal: false,
      reason: "Папка дневника",
      period: "daily",
      resolvedDate: "2025-02-15T12:00:00Z",
      dateSource: "filename",
      sizeBytes: 512,
      tagsCount: 1,
      linksCount: 1,
      embedsCount: 1,
    },
    {
      relPath: "Дневник/2025-02.md",
      title: "2025-02",
      folder: "Дневник",
      suggestedJournal: false,
      maybeJournal: true,
      reason: "Месячная заметка",
      period: "monthly",
      resolvedDate: "2025-02-28T12:00:00Z",
      dateSource: "filename",
      sizeBytes: 340,
      tagsCount: 0,
      linksCount: 0,
      embedsCount: 0,
    },
    {
      relPath: "Заметки/Идеи.md",
      title: "Идеи",
      folder: "Заметки",
      suggestedJournal: false,
      maybeJournal: false,
      reason: null,
      period: null,
      resolvedDate: "2025-01-10T12:00:00Z",
      dateSource: "file_created",
      sizeBytes: 420,
      tagsCount: 2,
      linksCount: 1,
      embedsCount: 0,
    },
    {
      relPath: "Заметки/2025-03-01.md",
      title: "2025-03-01",
      folder: "Заметки",
      suggestedJournal: false,
      maybeJournal: true,
      reason: "Дата в названии",
      period: "daily",
      resolvedDate: "2025-03-01T12:00:00Z",
      dateSource: "filename",
      sizeBytes: 280,
      tagsCount: 0,
      linksCount: 0,
      embedsCount: 0,
    },
  ],
  periodicSummary: [
    {
      kind: "monthly",
      count: 1,
      sampleTitle: "2025-02",
      sampleStartDate: "2025-02-01T12:00:00Z",
      sampleEndDate: "2025-02-28T12:00:00Z",
    },
  ],
  images: {
    totalCount: 3,
    totalBytes: 2_400_000,
    overLimitCount: 0,
  },
  skipped: { templates: 1, hidden: 2, scripts: 0, unsupported: [] },
  stats: {
    totalMarkdown: 4,
    suggestedJournalCount: 1,
    maybeJournalCount: 2,
    regularNotesCount: 3,
    totalLinks: 2,
    unresolvedLinks: 1,
    totalTags: 3,
    scanDurationMs: 14,
  },
};

const SAMPLE_REPORT: ImportReport = {
  vaultPath: "/tmp/DemoVault",
  created: 4,
  updated: 0,
  unchanged: 0,
  notesImported: 2,
  journalImported: 2,
  tagsCreated: 3,
  linksCreated: 1,
  imagesStored: 3,
  imagesSkippedOverLimit: 0,
  imagesStoredBytes: 2_400_000,
  skippedTemplates: 1,
  skippedUnsupported: 0,
  unresolvedLinks: ["Заметки/Идеи.md → [[Отсутствующая]]"],
  durationMs: 650,
};

const state = signal<ManagerState>({
  ...demoState,
  obsidianImport: { ...emptyObsidianImportState },
});
const lastRunSummary = signal("");

function handleCommand(name: string, args: CommandArgs = {}) {
  const cur = state().obsidianImport ?? emptyObsidianImportState;
  if (name === "obsidian.vaults") {
    state.set({
      ...state(),
      obsidianImport: {
        ...cur,
        vaultsLoaded: true,
        vaults: [{ path: "/tmp/DemoVault", name: "DemoVault", exists: true }],
      },
    });
  } else if (name === "obsidian.scan") {
    state.set({
      ...state(),
      obsidianImport: {
        ...cur,
        scanState: "ready",
        scan: SAMPLE_SCAN,
      },
    });
  } else if (name === "obsidian.run") {
    const monthly = args.periodic?.monthly;
    lastRunSummary.set(
      `run:journal=${args.journalPaths?.length ?? 0};monthly=${monthly?.asJournal ? monthly.placement : "note"}`,
    );
    state.set({
      ...state(),
      obsidianImport: {
        ...cur,
        job: {
          jobId: "job-1",
          status: "done",
          phase: "done",
          current: 4,
          total: 4,
          currentFile: "",
          report: SAMPLE_REPORT,
          error: null,
        },
      },
    });
  }
}

function Probe() {
  return (
    <View class="h-full w-full flex-col" style={{ backgroundColor: cobaltFoundry.shell }}>
      <View class="min-h-0 flex-1">
        <ObsidianImportPage
          colors={cobaltFoundry}
          state={() => state()}
          onCommand={handleCommand}
        />
      </View>
      <Text style={{ fontSize: 10, color: cobaltFoundry.muted }}>{lastRunSummary()}</Text>
    </View>
  );
}

mount(Probe);
