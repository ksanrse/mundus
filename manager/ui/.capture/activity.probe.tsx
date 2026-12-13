import { mount, View } from "nsh";
import { Window } from "nsh/desktop";
import { cobaltFoundry } from "../nsh-ui";
import { demoState } from "../state";
import { ActivityPage } from "../pages/activity";

const state = { ...demoState };

function Probe() {
  // The capture runs on a real window (`nsh test --target windows`); park it far
  // off-screen at once, the way `storage.probe.tsx` does, so a capture run never
  // covers the desktop. Screenshots still read the window's content.
  Window.setFrame({ origin: { x: -20000, y: -20000 } });
  return (
    <View class="w-full h-full" style={{ backgroundColor: cobaltFoundry.background }}>
      <ActivityPage colors={cobaltFoundry} state={() => state} onCommand={() => {}} />
    </View>
  );
}

mount(Probe);
