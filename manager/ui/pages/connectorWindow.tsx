import { signal, View } from "nsh";
import { Window as DesktopWindow } from "nsh/desktop";
import type { ApplicationTheme } from "@/nsh-ui";
import { drawsCaptionButtons, STORE_GUTTER, TITLEBAR_HEIGHT } from "@/chrome";
import type { Command, PageProps } from "@/commands";
import { PageBar } from "@/page";
import type { ManagerState } from "@/state";
import { ConnectorDetailPage, resetConnectorDetailState } from "@/pages/connectorDetail";
import { CONNECTORS, ConnectorStoreGrid } from "@/pages/connectors";
import { ObsidianImportPage } from "@/pages/obsidianImport";

/**
 * Navigation history inside the Connector Store window:
 * `"home"` is the tiles grid; `"obsidian"` is the Obsidian vault importer;
 * any other value is a connector id from `CONNECTORS`.
 */
const storeStack = signal<string[]>(["home"]);
const storeCursor = signal(0);

export function storeRoute(): string {
  return storeStack()[storeCursor()] ?? "home";
}

export function storeCanBack(): boolean {
  return storeCursor() > 0;
}

export function storeCanForward(): boolean {
  return storeCursor() < storeStack().length - 1;
}

export function storeGo(next: string) {
  if (next === storeRoute()) return;
  resetConnectorDetailState();
  const trimmed = storeStack().slice(0, storeCursor() + 1);
  trimmed.push(next);
  storeStack.set(trimmed);
  storeCursor.set(trimmed.length - 1);
}

export function storeBack() {
  if (!storeCanBack()) return;
  resetConnectorDetailState();
  storeCursor.set(storeCursor() - 1);
}

export function storeForward() {
  if (!storeCanForward()) return;
  resetConnectorDetailState();
  storeCursor.set(storeCursor() + 1);
}

/** Sets the store's initial route when opened from the main Manager window. */
export function setStoreInitialRoute(target?: string) {
  resetConnectorDetailState();
  if (!target || target === "home") {
    storeStack.set(["home"]);
    storeCursor.set(0);
    return;
  }
  storeStack.set(["home", target]);
  storeCursor.set(1);
}

export function storeTitle(route: string): string {
  if (route === "home") return "Магазин коннекторов";
  if (route === "obsidian") return "Obsidian";
  return CONNECTORS.find((c) => c.id === route)?.name ?? "Магазин коннекторов";
}

/** Content of the Connector Store (used both inside its own OS window and as
 * the single-window fallback in headless tests). */
export function ConnectorStoreShell(props: PageProps & { showBar?: boolean }) {
  const route = () => storeRoute();
  const renderBody = () => {
    const current = route();
    if (current === "obsidian") {
      return <ObsidianImportPage {...props} />;
    }
    const connector = CONNECTORS.find((c) => c.id === current);
    if (connector) {
      return <ConnectorDetailPage {...props} connector={connector} />;
    }
    return <ConnectorStoreGrid {...props} onSelect={storeGo} />;
  };

  return (
    <View class="h-full w-full flex-col" style={{ backgroundColor: props.colors.shell }}>
      {props.showBar !== false ? (
        <PageBar
          colors={props.colors}
          title={storeTitle(route())}
          leftInset={drawsCaptionButtons() ? 0 : 74}
          canBack={storeCanBack()}
          canForward={storeCanForward()}
          onBack={storeBack}
          onForward={storeForward}
          onCommand={props.onCommand}
        />
      ) : null}
      <View class="min-h-0 flex-1 flex-col" style={{ overflow: "hidden" }}>
        {renderBody()}
      </View>
    </View>
  );
}

type StoreGlobal = typeof globalThis & {
  __MUNDUS_STORE_STATE_PUSH__?: ((next: ManagerState) => void) | null;
};

/** Forwards live state from the current App module to an already-open Store window across HMR. */
export function syncStoreWindowState(next: ManagerState) {
  (globalThis as StoreGlobal).__MUNDUS_STORE_STATE_PUSH__?.(next);
}

/**
 * Opens the unified Connector Store OS window (home grid, Hevy, Huawei Health,
 * and Obsidian all navigate inside this single window via its PageBar).
 * Returns false when multi-window is unavailable (headless `nsh test`).
 */
export function openConnectorsWindow(
  colors: () => ApplicationTheme,
  state: () => ManagerState,
  onCommand: Command,
  initialRoute?: string,
): boolean {
  setStoreInitialRoute(initialRoute);
  const liveState = signal<ManagerState>(state());
  (globalThis as StoreGlobal).__MUNDUS_STORE_STATE_PUSH__ = (next) => liveState.set(next);
  try {
    const win = DesktopWindow.open(
      () => (
        <ConnectorStoreShell colors={colors()} state={() => liveState()} onCommand={onCommand} />
      ),
      {
        id: "connectors",
        title: "Магазин коннекторов",
        defaultSize: { width: 820, height: 660 },
        minSize: { width: 620, height: 480 },
        titleBar: {
          style: "hidden",
          height: TITLEBAR_HEIGHT,
          controlsOffset: { x: STORE_GUTTER, y: 18 },
          controls: drawsCaptionButtons() ? "app" : "system",
        },
        closeOnEscape: true,
        restoreBounds: true,
      },
    );
    setTimeout(() => {
      win.set({
        titleBar: {
          style: "hidden",
          height: TITLEBAR_HEIGHT,
          controlsOffset: { x: STORE_GUTTER, y: 18 },
          controls: drawsCaptionButtons() ? "app" : "system",
        },
      });
    }, 50);
    return true;
  } catch {
    return false;
  }
}
