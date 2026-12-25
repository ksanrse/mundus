import { mount, signal, View } from "nsh";
import { DevicesPage } from "./pages/network";
import { demoState } from "./state";
import type { ManagerState } from "./state";
import { cobaltFoundry } from "./nsh-ui";

/**
 * A probe for the Devices page with an active sync profile that has zero
 * rules. This is the surprising case: `SelectiveSyncProfile::rule` defaults a
 * missing rule to `SyncMode::None`, so an active profile with no rules
 * receives NOTHING — unlike no profile at all, where the identity is inactive
 * and legacy sync exchanges everything. The App tests cover the with-rules
 * case against the demo state; this probe covers the zero-rules case the demo
 * state does not reach, because the app reads its initial state once at module
 * load and a test cannot reseed it.
 */
const state = signal<ManagerState>({
  ...demoState,
  syncPolicy: {
    profileId: "local-profile",
    revision: 1,
    name: "Это устройство",
    active: true,
    rules: [],
  },
});

function Probe() {
  return (
    <View class="h-full w-full" style={{ backgroundColor: cobaltFoundry.shell }}>
      <DevicesPage colors={cobaltFoundry} state={() => state()} onCommand={() => {}} />
    </View>
  );
}

mount(Probe);
