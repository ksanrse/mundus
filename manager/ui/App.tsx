import { effect, mount, cleanup, signal, Text, View } from "nsh";
import { TitleBar } from "nsh/base";
import { currentWindow, Window as DesktopWindow } from "nsh/desktop";
import { cobaltFoundry, settingsMetrics, type ApplicationTheme, type NavGroup } from "@/nsh-ui";
import { navigation, routeTitle } from "@/navigation";
import { currentRoute as route, back, canBack, canForward, forward, go } from "@/history";
import { TITLEBAR_HEIGHT, drawsCaptionButtons, drawsWindowMenu, sidebarTopInset } from "@/chrome";
import { CaptionButtons } from "@/captionButtons";
import { Sidebar } from "@/sidebar";
import { sidebarWidth, slideSidebar } from "@/sidebarSlide";
import { PageBar, Sheet } from "@/page";
import { dragBinding } from "@/host";
import { bridgeCommand, startBridge } from "@/bridge";
import { installMenu, installWindowLifecycle, windowCommand } from "@/windowMenuBar";
import {
  activityDetail,
  demoState,
  rememberActivity,
  type ActivityDetail,
  type ActivityPeriod,
  type ManagerState,
} from "@/state";
import { rangeFor } from "@/pages/activity";
import type { CommandArgs } from "@/commands";
import { AppDialogs, confirmInstall, confirmStop, connectOpen, restoreId } from "@/dialogs";
import { Cancel, Confirm, Modal, note } from "@/modal";
import {
  lastReportRequestId,
  noteReportRequest,
  openReport,
  ReportDialog,
  reportComposing,
  reportResult,
  type ReportPorts,
} from "@/report";
import { burgerOpen, BurgerButton, WindowMenu } from "@/windowMenu";
import { UpdateNotice } from "@/updateNotice";
import {
  effectiveUpdates,
  handleDevUpdateCommand,
  isDevBuild,
  resetDevUpdateSim,
  updateNoticeVisible,
} from "@/updateModel";
import { handleDevDeviceCommand } from "@/devDevices";
import { ServerPage } from "@/pages/server";
import { PreferencesPage } from "@/pages/system";
import { ActivityPage } from "@/pages/activity";
import { checkAnswer, ConnectorDialog, ConnectorStorePage, connectFor } from "@/pages/connectors";
import { StoragePage } from "@/pages/storage";
import { DevicesPage, SourcesPage } from "@/pages/network";

const state = signal<ManagerState>(globalThis.__MUNDUS_MANAGER_INITIAL__ ?? demoState);
// Kept apart from `state` so sidebar rows do not remount when unrelated state
// (activity, storage, updates) arrives while a pointer press is in flight.
const engineStatus = signal(state().engine.status);
// The history owns the route: the sidebar and the Engine's `navigate` push
// onto it, and the header's anchors walk it (`history.ts`).

/** The palette the pages wear. Mundus keeps one: themes belong to the apps the
 * person runs inside it, not to the Manager's own window. */
const colors = (): ApplicationTheme => cobaltFoundry;

function patch(next: Partial<ManagerState>) {
  state.set({ ...state(), ...next });
}

/** Sends an Engine operation. Without a host the call goes nowhere, and the
 * pages keep their demo values so the interface still reads in `nsh dev`. */
function dispatch(name: string, args: CommandArgs = {}) {
  // Never read `state()` for unrelated commands: mount-time `effect()` calls
  // `dispatch("activity.load", ...)` and reading `state()` there creates an
  // infinite prefetch loop that remounts views mid-click.
  if (
    (name === "connect.code" || name === "device.unlink") &&
    handleDevDeviceCommand(name, args, state())
  ) {
    return;
  }
  bridgeCommand(name, args);
}

/** The stored value of a settings toggle that is not the pressed boolean. */
const settingsToggleValue: Record<string, (pressed: boolean) => boolean | string> = {
  updateChannel: (pressed) => (pressed ? "nightly" : "stable"),
};

function command(name: string, args: CommandArgs = {}) {
  if (
    name.startsWith("settings.") &&
    (typeof args.value === "boolean" || typeof args.value === "string")
  ) {
    const key = name.slice("settings.".length);
    const val =
      typeof args.value === "boolean"
        ? (settingsToggleValue[key]?.(args.value) ?? args.value)
        : args.value;
    patch({ settings: { ...state().settings, [key]: val } as ManagerState["settings"] });
    if (key === "updateChannel") resetDevUpdateSim();
    dispatch(name, args);
    return;
  }
  if (handleDevUpdateCommand(name, state())) return;
  if (windowCommand(name)) return;
  switch (name) {
    case "server.stop":
      confirmStop.set(true);
      return;
    case "updates.install":
      confirmInstall.set(true);
      return;
    case "backups.restore":
      restoreId.set(String(args.id ?? ""));
      return;
    case "connect.open":
      connectOpen.set(true);
      return;
    case "report.open":
      openReport();
      // Прошлый ответ больше не нужен: диалог открывается пустым.
      dispatch("report.dismiss");
      return;
    case "pairing.code":
      if (!state().sync.running && isDevBuild(state())) {
        patch({ sync: { ...state().sync, ownCode: "MUNDUS-DEV-4829-1904" } });
        return;
      }
      dispatch(name, args);
      return;
    case "pairing.hide":
      patch({ sync: { ...state().sync, ownCode: "" } });
      return;
    case "route": {
      const target = String(args.route);
      if (target === "connectors" && openConnectorsWindow()) return;
      go(target);
      return;
    }
    default:
      dispatch(name, args);
  }
}

/**
 * A window with no system bar of its own: the first row of the content is the
 * band the caption buttons sit in, and `titleBar()` reports the caption area so
 * the sidebar can inset below it.
 */
function useHiddenChrome() {
  // NSH 0.5 dropped the module-level `Window` helper: the running window's
  // attributes are set through its `WindowRef`.
  effect(() =>
    currentWindow().set({
      titleBar: {
        style: "hidden",
        height: TITLEBAR_HEIGHT,
        controlsOffset: { x: 20, y: 18 },
        // Windows and Linux get the Manager's own caption buttons; macOS
        // keeps the system's traffic lights.
        controls: drawsCaptionButtons() ? "app" : "system",
      },
    }),
  );
}

/** Opens the Connector Store in its own sidebar-less OS window (matching
 * Atlas's Settings window). Returns false when multi-window is unavailable
 * (such as in headless `nsh test`), so the caller falls back to the route. */
function openConnectorsWindow(): boolean {
  try {
    const win = DesktopWindow.open(
      () => (
        <View class="h-full w-full flex-col" style={{ backgroundColor: colors().shell }}>
          <TitleBar style={{ height: TITLEBAR_HEIGHT, backgroundColor: colors().shell }} />
          <View class="min-h-0 flex-1">
            <ConnectorStorePage colors={colors()} state={() => state()} onCommand={command} />
          </View>
          {drawsCaptionButtons() ? <CaptionButtons colors={colors()} /> : null}
          {connectFor() ? (
            <ConnectorDialog colors={colors()} state={() => state()} onCommand={command} />
          ) : null}
        </View>
      ),
      {
        id: "connectors",
        title: "Магазин коннекторов",
        defaultSize: { width: 760, height: 580 },
        minSize: { width: 560, height: 420 },
        titleBar: {
          style: "hidden",
          height: TITLEBAR_HEIGHT,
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
          controlsOffset: { x: 18, y: 18 },
          controls: drawsCaptionButtons() ? "app" : "system",
        },
      });
    }, 50);
    return true;
  } catch {
    return false;
  }
}

function renderPage(page: string) {
  const props = { colors: colors(), state: () => state(), onCommand: command };
  switch (page) {
    case "sources":
      return <SourcesPage {...props} />;
    case "storage":
      return <StoragePage {...props} />;
    case "connectors":
      return <ConnectorStorePage {...props} />;
    case "activity":
      return <ActivityPage {...props} />;
    case "devices":
      return <DevicesPage {...props} />;
    case "settings":
      return <PreferencesPage {...props} />;
    default:
      return <ServerPage {...props} />;
  }
}

/**
 * The sidebar: the product's own groups, and nothing built from data — every
 * row is a page the Manager was built around.
 */
function sidebarGroups(): NavGroup[] {
  const status = engineStatus();
  const caption =
    status === "running"
      ? "Работает"
      : status === "starting"
        ? "Запускается"
        : status === "stopping"
          ? "Останавливается"
          : "Не отвечает";
  return navigation.map((group) => ({
    ...group,
    // The store has no sidebar row: it is reached from the Sources page.
    entries: group.entries
      .filter((entry) => entry.route !== "connectors")
      .map((entry) => (entry.route === "server" ? { ...entry, caption } : entry)),
  }));
}

/**
 * The pairing request the Engine is holding, if there is one to answer. The
 * Engine is the one that closes the handshake: the modal leaves only once the
 * poller reports the request gone, so a failed call keeps it on screen.
 */
function pendingPairing() {
  return state().sync.incoming[0];
}

function PairingModal(props: { colors: ApplicationTheme }) {
  const request = pendingPairing();
  if (!request) return null;
  const answer = (name: string) => dispatch(name, { id: request.id });
  const who =
    request.platform && request.appVersion
      ? `${request.platform} · ${request.appVersion}`
      : undefined;
  return (
    <Modal
      title="Запрос на подключение"
      colors={props.colors}
      onDismiss={() => answer("sync.decline")}
      footer={
        <>
          <Cancel colors={props.colors} label="Отклонить" onPress={() => answer("sync.decline")} />
          <Confirm colors={props.colors} label="Принять" onPress={() => answer("sync.accept")} />
        </>
      }
    >
      <Text style={{ fontSize: 13, lineHeight: 19, color: props.colors.foreground }}>
        {`«${request.name}» хочет подключиться к этому компьютеру.`}
      </Text>
      {who ? note(props.colors, who) : null}
      {note(
        props.colors,
        "Устройство получит доступ к задачам, заметкам и истории. Подключайте только то, что узнаёте.",
      )}
    </Modal>
  );
}

/** The report dialog's ports, filled from the bridge and the state: the dialog
 * itself is Atlas's, verbatim. */
function reportPortsOf(): ReportPorts {
  return {
    submit: (request) => {
      noteReportRequest(request.requestId);
      command("report.submit", {
        kind: request.kind,
        title: request.title,
        description: request.description,
        window: request.window,
      });
    },
    result: () => {
      const result = reportResult();
      if (!result) return null;
      const requestId = lastReportRequestId();
      if (result.state === "done") {
        return { requestId, ok: true, identifier: result.identifier, url: result.url };
      }
      if (result.state === "failed") {
        return { requestId, ok: false, error: result.error };
      }
      return null;
    },
    open: () => {
      // The ticket's URL is shown in the dialog; the bridge has no external
      // opener, so there is nothing to hand it to.
    },
  };
}

const reportPorts = reportPortsOf();

const bridgeEvents = {
  state: (next: ManagerState) => {
    // A page that read the Engine while it was down holds defaults, not
    // answers — the autostart switch read "off" after a reboot although
    // the Engine had started itself. When it comes up, the page asks
    // again.
    const before = state().engine.status;
    state.set(next);
    if (engineStatus() !== next.engine.status) engineStatus.set(next.engine.status);
    reportResult.set(next.report ?? null);
    checkAnswer.set(next.connectors?.check ?? null);
    rememberActivity(next.activity);
    if (before !== "running" && next.engine.status === "running") {
      dispatch("route.reload");
    }
  },
  navigate: (event: { route: string }) => {
    if (event.route === "connectors" && openConnectorsWindow()) return;
    go(event.route);
  },
  activity: (event: ActivityDetail) => activityDetail.set(event),
};

function App() {
  useHiddenChrome();
  installMenu();
  installWindowLifecycle();
  // Мост поднимается раньше первых команд и живёт вместе с окном.
  cleanup(startBridge(bridgeEvents));
  effect(() => dispatch("route.set", { route: route() }));
  // All four activity periods are read as the window opens, so switching the
  // period later shows its cached answer while a fresh one loads behind it.
  // No signal is read here: the prefetch fires once, at mount.
  effect(() => {
    for (const period of ["week", "month", "year", "all"] as ActivityPeriod[]) {
      dispatch("activity.load", { period, ...rangeFor(period) });
    }
  });
  // The store is the one page without a sidebar: the column slides away as
  // Atlas's sidebar-less layouts do, and back when another page arrives.
  effect(() => {
    slideSidebar(route() === "connectors" ? 0 : settingsMetrics.sidebarWidth);
  });
  return (
    <View class="h-full w-full" style={{ backgroundColor: colors().shell }}>
      <View class="min-h-0 flex-1 flex-row">
        {/* The sidebar is the window's other titlebar: the band above its rows
            drags, and the drag is a background of its own under the rows,
            because a handler on their parent would fire for the rows' presses
            too. */}
        <View
          class="h-full relative overflow-hidden"
          style={{
            // The store takes the sidebar's place, as Atlas's sidebar-less
            // layouts do: the content is clipped, and the column's width walks
            // to zero frame by frame (`sidebarSlide.ts`).
            width: sidebarWidth(),
            backgroundColor: colors().background,
          }}
        >
          <View class="absolute inset-0" {...dragBinding()} />
          <Sidebar
            colors={colors()}
            groups={sidebarGroups()}
            current={route()}
            topInset={sidebarTopInset()}
            onNavigate={(next) => go(next)}
          />
        </View>
        {/* The sheet carries its own titlebar (history pill + active section
            title) above the scrolling page, matching Atlas's Settings layout. */}
        <View class="relative min-h-0 min-w-0 flex-1">
          <Sheet colors={colors()}>
            <PageBar
              colors={colors()}
              title={routeTitle(route())}
              leftInset={route() === "connectors" ? (drawsWindowMenu() ? 36 : 74) : 0}
              canBack={canBack()}
              canForward={canForward()}
              onBack={() => (canBack() ? back() : go("sources"))}
              onForward={forward}
              onCommand={command}
            />
            <View class="min-h-0 flex-1">{renderPage(route())}</View>
          </Sheet>
        </View>
      </View>

      {/* The window's own burger menu on platforms without a system menu bar. */}
      {drawsWindowMenu() ? (
        <View
          class="absolute flex-row items-center"
          style={{
            left: 16,
            top: sidebarTopInset(),
            height: TITLEBAR_HEIGHT,
            gap: 6,
            zIndex: 20,
          }}
        >
          <BurgerButton colors={colors()} />
        </View>
      ) : null}

      <PairingModal colors={colors()} />
      {updateNoticeVisible(effectiveUpdates(state())) ? (
        <UpdateNotice
          colors={colors()}
          updates={() => effectiveUpdates(state())}
          onCommand={command}
        />
      ) : null}

      {reportComposing() ? <ReportDialog colors={colors()} ports={reportPorts} /> : null}
      {connectFor() ? (
        <ConnectorDialog colors={colors()} state={() => state()} onCommand={command} />
      ) : null}
      {drawsWindowMenu() && burgerOpen() ? (
        <WindowMenu colors={colors()} onCommand={command} />
      ) : null}
      <AppDialogs colors={colors()} dev={isDevBuild(state())} onDispatch={dispatch} />
    </View>
  );
}

mount(App);
