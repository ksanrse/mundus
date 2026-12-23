import { effect, mount, nativeComponent, signal, Text, View } from "nsh";
import { currentWindow } from "nsh/desktop";
import { Window as DesktopWindow } from "nsh/desktop";
import { TextInput, cobaltFoundry, settingsMetrics } from "./nsh-ui";
import type { ApplicationTheme, NavGroup } from "./nsh-ui";
import { navigation } from "./navigation";
import { currentRoute as route, back, canBack, go } from "./history";
import { TITLEBAR_HEIGHT, drawsWindowMenu, sidebarTopInset } from "./chrome";
import { Sidebar } from "./sidebar";
import { sidebarWidth, slideSidebar } from "./sidebarSlide";
import { PageBar, Sheet } from "./page";
import { connectHost, dragBinding } from "./host";
import { activityByPeriod, activityDetail, demoState } from "./state";
import type { ActivityDetail, ActivityPeriod, ManagerState } from "./state";
import { rangeFor } from "./pages/activity";
import type { CommandArgs } from "./commands";
import { Cancel, Confirm, Modal, note } from "./modal";
import {
  lastReportRequestId,
  noteReportRequest,
  openReport,
  ReportDialog,
  reportComposing,
  reportResult,
} from "./report";
import type { ReportPorts } from "./report";
import { BackButton, burgerOpen, BurgerButton, WindowMenu } from "./windowMenu";
import { ServerPage } from "./pages/server";
import { PreferencesPage } from "./pages/system";
import { ActivityPage } from "./pages/activity";
import { checkAnswer, ConnectorDialog, ConnectorStorePage, connectFor } from "./pages/connectors";
import { StoragePage } from "./pages/storage";
import { DevicesPage, SourcesPage } from "./pages/network";

const state = signal<ManagerState>(globalThis.__MUNDUS_MANAGER_INITIAL__ ?? demoState);
// The history owns the route: the sidebar and the Engine's `navigate` push
// onto it, and the header's anchors walk it (`history.ts`).

/// The two questions the Manager asks before doing something irreversible:
/// stopping the Engine, and restoring a backup over the live database.
const confirmStop = signal(false);
const confirmInstall = signal(false);
const restoreId = signal("");
/// The pairing code the user types to reach another device.
const connectOpen = signal(false);
const connectCode = signal("");

const Bridge = nativeComponent<
  { route: string },
  {
    state: ManagerState;
    navigate: { route: string };
    activity: ActivityDetail;
  }
>("manager.bridge", {
  props: ["route"],
  events: ["state", "navigate", "activity"],
});

let session: { command: (name: string, args?: CommandArgs) => void } | undefined;

/** The palette the pages wear. Mundus keeps one: themes belong to the apps the
 * person runs inside it, not to the Manager's own window. */
const colors = (): ApplicationTheme => cobaltFoundry;

function patch(next: Partial<ManagerState>) {
  state.set({ ...state(), ...next });
}

/** Sends an Engine operation. Without a host the call goes nowhere, and the
 * pages keep their demo values so the interface still reads in `nsh dev`. */
function dispatch(name: string, args: CommandArgs = {}) {
  try {
    session?.command(name, args);
  } catch {
    /* `nsh dev` and the screenshot tests have no manager.bridge. */
  }
}

/** The stored value of a settings toggle that is not the pressed boolean. */
const settingsToggleValue: Record<string, (pressed: boolean) => boolean | string> = {
  updateChannel: (pressed) => (pressed ? "nightly" : "stable"),
};

/**
 * What a press means. Irreversible Engine operations ask first, and everything
 * else is a plain call.
 */
function command(name: string, args: CommandArgs = {}) {
  // A settings press that carries a boolean is a toggle: patch the key its
  // name carries, then forward the call. A toggle whose stored value is not
  // the pressed boolean declares its mapping in `settingsToggleValue`; any
  // other toggle needs no case below. A press that carries something else —
  // the backup-retention stepper sends a count — is not a toggle: it takes
  // the plain dispatch path and the Engine's answer patches the state.
  if (name.startsWith("settings.") && typeof args.value === "boolean") {
    const key = name.slice("settings.".length);
    const map = settingsToggleValue[key] ?? ((pressed: boolean) => pressed);
    patch({
      settings: { ...state().settings, [key]: map(args.value) } as ManagerState["settings"],
    });
    dispatch(name, args);
    return;
  }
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
    case "pairing.hide":
      patch({ sync: { ...state().sync, ownCode: "" } });
      return;
    case "route":
      go(String(args.route));
      return;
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
  effect(() => currentWindow().set({ titleBar: { style: "hidden", height: TITLEBAR_HEIGHT } }));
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
  const status = state().engine.status;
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

function App() {
  useHiddenChrome();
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
      <Bridge
        ref={(node) => {
          session = { command: (name, args) => node.command(name, args) };
          connectHost((name) => node.command(name, {}));
        }}
        route={route()}
        onState={(next: ManagerState) => {
          // A page that read the Engine while it was down holds defaults, not
          // answers — the autostart switch read "off" after a reboot although
          // the Engine had started itself. When it comes up, the page asks
          // again.
          const before = state().engine.status;
          state.set(next);
          reportResult.set(next.report ?? null);
          checkAnswer.set(next.connectors?.check ?? null);
          activityByPeriod.set({ ...activityByPeriod(), [next.activity.period]: next.activity });
          if (before !== "running" && next.engine.status === "running") {
            dispatch("route.reload");
          }
        }}
        onNavigate={(event: { route: string }) => go(event.route)}
        onActivity={(event: ActivityDetail) => activityDetail.set(event)}
      />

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
            backgroundColor: colors().shell,
          }}
          {...dragBinding()}
        >
          <View class="absolute inset-0" {...dragBinding()} />
          <Sidebar
            colors={colors()}
            groups={sidebarGroups()}
            current={route()}
            updates={state().updates}
            topInset={sidebarTopInset()}
            onNavigate={(next) => go(next)}
            onCommand={command}
          />
        </View>
        {/* The band the window's title row lives in, then the sheet: Atlas rounds
            its page off from the shell the same way, and Mundus keeps the bar
            always open instead of hiding it behind a burger. */}
        <View class="relative min-h-0 min-w-0 flex-1">
          <Sheet colors={colors()}>{renderPage(route())}</Sheet>
          <PageBar />
        </View>
      </View>

      {/* The window's own chrome, drawn over the shell, so it stays put when the
          sidebar goes: the burger where the platform gives the window no menu
          bar of its own, and on the store the way back. */}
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
        {drawsWindowMenu() ? <BurgerButton colors={colors()} /> : null}
        {route() === "connectors" ? (
          <BackButton colors={colors()} onPress={() => (canBack() ? back() : go("sources"))} />
        ) : null}
      </View>

      <PairingModal colors={colors()} />

      {reportComposing() ? <ReportDialog colors={colors()} ports={reportPorts} /> : null}
      {/* The connect dialog lives here, not on its page: a modal drawn inside
          the sheet is centered on the sheet and dims only it. A component,
          not a call: its body reads the key and check signals, and a plain call
          would freeze them at the App's last render. */}
      {connectFor() ? (
        <ConnectorDialog colors={colors()} state={() => state()} onCommand={command} />
      ) : null}
      {drawsWindowMenu() && burgerOpen() ? (
        <WindowMenu colors={colors()} onCommand={command} />
      ) : null}

      {confirmStop() ? (
        <Modal
          title="Остановить Mundus?"
          colors={colors()}
          onDismiss={() => confirmStop.set(false)}
          footer={
            <>
              <Cancel colors={colors()} onPress={() => confirmStop.set(false)} />
              <Confirm
                colors={colors()}
                tone="danger"
                label="Остановить"
                onPress={() => {
                  confirmStop.set(false);
                  dispatch("server.stop");
                }}
              />
            </>
          }
        >
          {note(
            colors(),
            "Atlas потеряет связь с этим компьютером до следующего запуска. Данные останутся на месте.",
          )}
        </Modal>
      ) : null}

      {confirmInstall() ? (
        <Modal
          title="Установить обновление?"
          colors={colors()}
          onDismiss={() => confirmInstall.set(false)}
          footer={
            <>
              <Cancel colors={colors()} onPress={() => confirmInstall.set(false)} />
              <Confirm
                colors={colors()}
                label="Установить"
                onPress={() => {
                  confirmInstall.set(false);
                  dispatch("updates.install");
                }}
              />
            </>
          }
        >
          {note(
            colors(),
            "Mundus закроется, поставит новую версию и запустится снова. Это займёт около минуты.",
          )}
        </Modal>
      ) : null}

      {restoreId() ? (
        <Modal
          title="Восстановить копию?"
          colors={colors()}
          onDismiss={() => restoreId.set("")}
          footer={
            <>
              <Cancel colors={colors()} onPress={() => restoreId.set("")} />
              <Confirm
                colors={colors()}
                tone="danger"
                label="Восстановить"
                onPress={() => {
                  const id = restoreId();
                  restoreId.set("");
                  dispatch("backups.restore", { id });
                }}
              />
            </>
          }
        >
          {note(
            colors(),
            `База заменится копией ${restoreId()}. Всё, что записано после неё, пропадёт.`,
          )}
        </Modal>
      ) : null}

      {connectOpen() ? (
        <Modal
          title="Подключить устройство"
          colors={colors()}
          onDismiss={() => connectOpen.set(false)}
          footer={
            <>
              <Cancel colors={colors()} onPress={() => connectOpen.set(false)} />
              <Confirm
                colors={colors()}
                label="Подключить"
                onPress={() => {
                  const code = connectCode();
                  connectOpen.set(false);
                  connectCode.set("");
                  dispatch("connect.code", { value: code });
                }}
              />
            </>
          }
        >
          {note(
            colors(),
            "Откройте Mundus на другом устройстве, покажите там код и введите его здесь.",
          )}
          <TextInput
            colors={colors()}
            value={connectCode()}
            placeholder="Код подключения"
            accessibilityLabel="Код подключения"
            onChange={(value) => connectCode.set(value)}
          />
        </Modal>
      ) : null}
    </View>
  );
}

mount(App);
