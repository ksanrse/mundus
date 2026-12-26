import { mount, signal, Text, View } from "nsh";
import { ConnectorRuntimeSection } from "./pages/connectorRuntime";
import { Page } from "./page";
import { demoState } from "./state";
import type { ManagerState } from "./state";
import { cobaltFoundry } from "./nsh-ui";
import { activeConnectorAsk } from "./connectorsAsk";

/**
 * A probe for the connectors runtime section with the bridge simulated by
 * hand: the onCommand records what the section asked, and the probe buttons
 * answer the ask in flight the way the bridge lands it — into
 * `state.connectorOp` ({command, id?, ok, data|error}, the fixed contract).
 * The bridge commands are the bridge worker's slice; until they land this
 * probe is how an answer reaches the section headless.
 */
const state = signal<ManagerState>({ ...demoState });
const sent = signal("");

const CONNECTORS = [
  { id: "hevy", name: "Hevy" },
  { id: "huawei-health", name: "Huawei Health" },
];

function answerOk() {
  const ask = activeConnectorAsk();
  if (!ask) return;
  if (ask.command === "connectors.list") {
    state.set({
      ...state(),
      connectorOp: {
        command: ask.command,
        ok: true,
        data: { connectors: [{ id: "hevy", version: "1.2.0", name: "Hevy" }] },
      },
    });
    return;
  }
  if (ask.command === "connectors.install") {
    state.set({
      ...state(),
      connectorOp: {
        command: ask.command,
        id: ask.forId,
        ok: true,
        data: { ok: true, id: ask.forId, version: "1.2.0" },
      },
    });
    return;
  }
  state.set({
    ...state(),
    connectorOp: {
      command: ask.command,
      id: ask.id,
      ok: true,
      data: { ok: true, result: { imported: 3 } },
    },
  });
}

function answerListEmpty() {
  state.set({
    ...state(),
    connectorOp: { command: "connectors.list", ok: true, data: { connectors: [] } },
  });
}

function answerError() {
  const ask = activeConnectorAsk();
  if (!ask) return;
  state.set({
    ...state(),
    connectorOp: {
      command: ask.command,
      id: ask.id ?? ask.forId,
      ok: false,
      error: "connector package failed integrity check",
    },
  });
}

function ProbeButton(props: { label: string; onPress: () => void }) {
  return (
    <Text
      role="button"
      accessibilityLabel={props.label}
      onPress={props.onPress}
      style={{ fontSize: 12, color: cobaltFoundry.accent }}
    >
      {props.label}
    </Text>
  );
}

function Probe() {
  return (
    <View class="h-full w-full" style={{ backgroundColor: cobaltFoundry.shell }}>
      <Page colors={cobaltFoundry} title="Probe">
        <ConnectorRuntimeSection
          colors={cobaltFoundry}
          state={() => state()}
          onCommand={(name, args) => {
            const parts = [name];
            if (args?.id) parts.push(String(args.id));
            if (args?.path) parts.push(String(args.path));
            sent.set(parts.join(" "));
          }}
          connectors={CONNECTORS}
        />
      </Page>
      <View style={{ padding: 8, gap: 4 }}>
        <Text>{`probe-cmd: ${sent()}`}</Text>
        <ProbeButton label="probe-ok" onPress={answerOk} />
        <ProbeButton label="probe-list-empty" onPress={answerListEmpty} />
        <ProbeButton label="probe-error" onPress={answerError} />
      </View>
    </View>
  );
}

mount(Probe);
