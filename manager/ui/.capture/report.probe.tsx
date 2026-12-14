import { mount, signal, Text, View } from "nsh";
import { Window } from "nsh/desktop";
import { cobaltFoundry, PillButton } from "../nsh-ui";
import {
  lastReportRequestId,
  noteReportRequest,
  openReport,
  ReportDialog,
  reportComposing,
  reportResult,
} from "../report";
import type { ReportPorts } from "../report";

// The App re-renders on every state event; this stands in for that.
const tick = signal(0);

function ports(): ReportPorts {
  return {
    submit: (request) => {
      noteReportRequest(request.requestId);
      reportResult.set({ state: "done", identifier: "MND-1", url: "https://example.test/MND-1" });
      tick.set(tick() + 1);
    },
    result: () => {
      const result = reportResult();
      if (!result) return null;
      const requestId = lastReportRequestId();
      if (result.state === "done") return { requestId, ok: true, identifier: result.identifier, url: result.url };
      if (result.state === "failed") return { requestId, ok: false, error: result.error };
      return null;
    },
    open: () => {},
  };
}

function Probe() {
  Window.setFrame({ origin: { x: -20000, y: -20000 } });
  return (
    <View class="w-full h-full" style={{ backgroundColor: cobaltFoundry.background }}>
      <Text style={{ color: cobaltFoundry.foreground }}>tick: {tick()}</Text>
      <PillButton
        colors={cobaltFoundry}
        tone="accent"
        label="Сообщить об ошибке"
        onPress={() => openReport()}
      />
      {reportComposing() ? <ReportDialog colors={cobaltFoundry} ports={ports()} /> : null}
    </View>
  );
}

mount(Probe);
