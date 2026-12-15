import { effect, mount, Text, View } from "nsh";
import { Window } from "nsh/desktop";
import { cobaltFoundry, settingsMetrics } from "../nsh-ui";
import { demoState } from "../state";
import { SourcesPage } from "../pages/network";
import { ConnectorDialog, ConnectorStorePage, connectFor } from "../pages/connectors";
import { BackButton, BurgerButton } from "../windowMenu";
import { TITLEBAR_HEIGHT, sidebarTopInset } from "../chrome";
import { back, currentRoute as route, go } from "../history";
import { sidebarWidth, slideSidebar } from "../sidebarSlide";

// The history's own route, so the frame change is the one the App arms its
// layout animation for.
go("sources");

const state = { ...demoState, connectors: { hevy: { connected: true } } };

function Probe() {
  Window.setFrame({ origin: { x: -20000, y: -20000 } });
  effect(() => {
    slideSidebar(route() === "connectors" ? 0 : settingsMetrics.sidebarWidth);
  });
  return (
    <View class="w-full h-full flex-row" style={{ backgroundColor: cobaltFoundry.shell }}>
      <View
        testID="sidebar-column"
        class="h-full shrink-0 overflow-hidden"
        style={{ width: sidebarWidth(), backgroundColor: cobaltFoundry.shell }}
      >
        <Text>Сайдбар</Text>
      </View>
      <View class="min-w-0 flex-1" style={{ backgroundColor: cobaltFoundry.background }}>
        {route() === "connectors" ? (
          <ConnectorStorePage colors={cobaltFoundry} state={() => state} onCommand={() => {}} />
        ) : (
          <SourcesPage
            colors={cobaltFoundry}
            state={() => state}
            onCommand={(name, args) => {
              if (name === "route") go(String(args?.route ?? "sources"));
            }}
          />
        )}
      </View>
      <View
        class="absolute flex-row items-center"
        style={{ left: 16, top: sidebarTopInset(), height: TITLEBAR_HEIGHT, gap: 6, zIndex: 20 }}
      >
        <BurgerButton colors={cobaltFoundry} />
        {route() === "connectors" ? (
          <BackButton colors={cobaltFoundry} onPress={() => back()} />
        ) : null}
      </View>
      {/* The App draws the connect dialog at its own root; so does the probe. */}
      {connectFor()
        ? ConnectorDialog({
            colors: cobaltFoundry,
            state: () => state,
            onCommand: () => {},
          })
        : null}
    </View>
  );
}

mount(Probe);
