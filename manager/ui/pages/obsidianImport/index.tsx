import { View, effect, signal } from "nsh";
import type { PageProps } from "@/commands";
import { STORE_GUTTER } from "@/chrome";
import { appIconFromStored } from "@/appIconPicker";
import { Button } from "@/kit";
import {
  defaultPeriodicSelection,
  emptyObsidianImportState,
  type PeriodKind,
  type PeriodPlacement,
  type PeriodicSelection,
  type ScanPlan,
} from "@/obsidianImportTypes";
import { StepJournal } from "@/pages/obsidianImport/stepJournal";
import { StepRun } from "@/pages/obsidianImport/stepRun";
import { StepVault } from "@/pages/obsidianImport/stepVault";

/**
 * 3-step wizard for importing an Obsidian vault into Mundus Core:
 * 0 — Vault selection, 1 — Journal & periodic notes, 2 — Import progress & report.
 * Lives inside the Connector Store window so its `PageBar` owns the title and
 * back/forward navigation without duplicating a second header.
 */
export function ObsidianImportPage(props: PageProps) {
  const step = signal<0 | 1 | 2>(0);
  const selectedPath = signal("");
  const journalPaths = signal<Set<string>>(new Set());
  const periodic = signal<PeriodicSelection>(defaultPeriodicSelection());
  const initializedScanPath = signal("");
  const lastPickedPath = signal("");
  // Held in its own signal so background Engine poller ticks never remount
  // StepJournal or reset its Scroll offset.
  const activeScan = signal<ScanPlan | null>(null);
  const jobFinished = signal(false);

  const imp = () => props.state().obsidianImport ?? emptyObsidianImportState;

  effect(() => {
    if (!imp().vaultsLoaded) {
      props.onCommand("obsidian.vaults");
    }
  });

  effect(() => {
    const picked = imp().pickedPath;
    if (picked && picked !== lastPickedPath()) {
      lastPickedPath.set(picked);
      selectedPath.set(picked);
      initializedScanPath.set("");
      activeScan.set(null);
      props.onCommand("obsidian.scan", { vaultPath: picked });
    }
  });

  effect(() => {
    const scan = imp().scan;
    if (!scan) {
      if (initializedScanPath()) {
        initializedScanPath.set("");
        activeScan.set(null);
      }
      return;
    }
    if (scan.vaultPath !== initializedScanPath()) {
      initializedScanPath.set(scan.vaultPath);
      activeScan.set(scan);
      const next = new Set<string>();
      for (const file of scan.files) {
        if (file.suggestedJournal) next.add(file.relPath);
      }
      journalPaths.set(next);
      periodic.set(defaultPeriodicSelection());
    }
  });

  effect(() => {
    const s = imp().job.status;
    const done = s === "done" || s === "error" || s === "cancelled";
    if (jobFinished() !== done) jobFinished.set(done);
  });

  const handleSelectVault = (path: string) => {
    selectedPath.set(path);
    initializedScanPath.set("");
    activeScan.set(null);
    props.onCommand("obsidian.scan", { vaultPath: path });
  };

  const toggleFile = (relPath: string, checked: boolean) => {
    const next = new Set(journalPaths());
    if (checked) next.add(relPath);
    else next.delete(relPath);
    journalPaths.set(next);
  };

  const toggleFolder = (folder: string, checked: boolean) => {
    const scan = activeScan();
    if (!scan) return;
    const next = new Set(journalPaths());
    for (const f of scan.files) {
      if (f.folder === folder) {
        if (checked) next.add(f.relPath);
        else next.delete(f.relPath);
      }
    }
    journalPaths.set(next);
  };

  const updatePeriodic = (
    kind: Exclude<PeriodKind, "daily">,
    asJournal: boolean,
    placement: PeriodPlacement,
  ) => {
    const cur = periodic();
    periodic.set({ ...cur, [kind]: { asJournal, placement } });
  };

  const startImport = () => {
    const scan = activeScan();
    if (!scan) return;
    step.set(2);
    props.onCommand("obsidian.run", {
      vaultPath: scan.vaultPath,
      journalPaths: Array.from(journalPaths()),
      periodic: periodic(),
    });
  };

  const resetWizard = () => {
    selectedPath.set("");
    initializedScanPath.set("");
    activeScan.set(null);
    jobFinished.set(false);
    journalPaths.set(new Set());
    periodic.set(defaultPeriodicSelection());
    step.set(0);
    props.onCommand("obsidian.reset");
  };

  const scanReady = () => {
    const scan = activeScan();
    return Boolean(scan && selectedPath() && scan.vaultPath === selectedPath());
  };

  const hasFooter = () => step() < 2 || jobFinished();

  return (
    <View testID="obsidian-import-window" class="min-h-0 flex-1 flex-col">
      <View class="min-h-0 flex-1 flex-col" style={{ overflow: "hidden" }}>
        {step() === 0 ? (
          <StepVault
            colors={props.colors}
            imp={imp}
            selectedPath={selectedPath}
            onSelectVault={handleSelectVault}
            onCommand={props.onCommand}
          />
        ) : step() === 1 ? (
          <StepJournal
            colors={props.colors}
            scan={activeScan}
            journalPaths={journalPaths}
            onToggleFile={toggleFile}
            onToggleFolder={toggleFolder}
            periodic={periodic}
            onUpdatePeriodic={updatePeriodic}
          />
        ) : (
          <StepRun
            colors={props.colors}
            appIcon={() => appIconFromStored(props.state().settings.appIcon)}
            job={() => imp().job}
            onCancel={() => props.onCommand("obsidian.cancel")}
          />
        )}
      </View>

      {hasFooter() ? (
        <View
          class="flex-row items-center justify-between"
          style={{
            flexShrink: 0,
            paddingTop: 12,
            paddingBottom: 16,
            paddingLeft: STORE_GUTTER,
            paddingRight: STORE_GUTTER,
          }}
        >
          <View class="flex-row items-center" style={{ gap: 8 }}>
            {step() === 1 ? (
              <Button compact colors={props.colors} label="Назад" onPress={() => step.set(0)} />
            ) : null}
            {step() === 2 && jobFinished() ? (
              <Button
                compact
                colors={props.colors}
                label="Импортировать ещё"
                onPress={resetWizard}
              />
            ) : null}
          </View>

          <View class="flex-row items-center" style={{ gap: 8, minHeight: 28 }}>
            {step() === 0 && Boolean(selectedPath()) ? (
              <Button
                compact
                selected
                colors={props.colors}
                label="Продолжить"
                disabled={!scanReady()}
                onPress={() => step.set(1)}
              />
            ) : null}
            {step() === 1 ? (
              <Button
                compact
                selected
                colors={props.colors}
                label="Импортировать"
                onPress={startImport}
              />
            ) : null}
          </View>
        </View>
      ) : null}
    </View>
  );
}
