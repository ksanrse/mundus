import { mount, signal, Text, View } from "nsh";
import { Window } from "nsh/desktop";
import { cobaltFoundry, PillButton } from "../nsh-ui";
import { openReport, ReportDialog, reportOpen, reportResult } from "../report";

// The App re-renders on every state event; this stands in for that.
const tick = signal(0);

function Probe() {
  Window.setFrame({ origin: { x: -20000, y: -20000 } });
  return (
    <View class="w-full h-full" style={{ backgroundColor: cobaltFoundry.background }}>
      <Text style={{ color: cobaltFoundry.foreground }}>tick: {tick()}</Text>
      <PillButton
        colors={cobaltFoundry}
        tone="accent"
        label="Сообщить об ошибке или предложить идею"
        onPress={() => openReport("bug")}
      />
      {reportOpen() ? (
        <ReportDialog
          colors={cobaltFoundry}
          onCommand={(name) => {
            if (name === "report.submit") {
              reportResult.set({ state: "done", identifier: "MND-1", url: "https://example.test/MND-1" });
              tick.set(tick() + 1);
            }
          }}
        />
      ) : null}
    </View>
  );
}

mount(Probe);
