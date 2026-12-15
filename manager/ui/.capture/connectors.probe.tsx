import { mount, signal, View } from "nsh";
import { Window } from "nsh/desktop";
import { cobaltFoundry } from "../nsh-ui";
import { demoState } from "../state";
import { SourcesPage } from "../pages/network";
import { ConnectorStorePage } from "../pages/connectors";

const route = signal("sources");
const state = { ...demoState, connectors: { hevy: { connected: true } } };

function Probe() {
  Window.setFrame({ origin: { x: -20000, y: -20000 } });
  return (
    <View class="w-full h-full" style={{ backgroundColor: cobaltFoundry.background }}>
      {route() === "sources" ? (
        <SourcesPage
          colors={cobaltFoundry}
          state={() => state}
          onCommand={(name, args) => {
            if (name === "route") route.set(String(args?.route ?? "sources"));
          }}
        />
      ) : (
        <ConnectorStorePage colors={cobaltFoundry} state={() => state} onCommand={() => {}} />
      )}
    </View>
  );
}

mount(Probe);
