import { mount, View } from "nsh";
import { Window } from "nsh/desktop";
import { cobaltFoundry } from "../nsh-ui";
import { demoState } from "../state";
import { SourcesPage } from "../pages/network";

const state = { ...demoState, connectors: {} };

function Probe() {
  Window.setFrame({ origin: { x: -20000, y: -20000 } });
  return (
    <View class="w-full h-full" style={{ backgroundColor: cobaltFoundry.background }}>
      <SourcesPage colors={cobaltFoundry} state={() => state} onCommand={() => {}} />
    </View>
  );
}

mount(Probe);
