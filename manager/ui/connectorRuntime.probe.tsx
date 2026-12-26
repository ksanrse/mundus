import { mount, signal, Text, View } from "nsh";
import { ConnectorRuntimeSection } from "./pages/connectorRuntime";
import { Page } from "./page";
import { demoState } from "./state";
import type { ManagerState } from "./state";
import { cobaltFoundry } from "./nsh-ui";
import { activeConnectorAsk } from "./connectorsAsk";
import { setConnectorFilePicker } from "./connectorFiles";
import type { PickedInput } from "./connectorFiles";

/**
 * A probe for the connectors runtime section with the bridge simulated by
 * hand: the onCommand records what the section asked (with a sequence number,
 * so a repeat press is distinguishable), and the probe buttons answer the ask
 * in flight the way the bridge lands it — into `state.connectorOp`
 * ({command, id?, node?, ok, data|error}, the fixed contract). The system's
 * file picker is replaced by a fake (setConnectorFilePicker), so no native
 * dialog is ever opened headless. The bridge commands are the bridge worker's
 * slice; until they land this probe is how an answer reaches the section.
 */
const state = signal<ManagerState>({ ...demoState });
const sent = signal("");
const pickContent = signal<PickedInput | null>(null);
let seq = 0;

// The headless stand-in for the system picker: returns what the probe buttons
// staged, never opens a dialog.
setConnectorFilePicker(async () => pickContent());

const CONNECTORS = [
  { id: "hevy", name: "Hevy" },
  { id: "huawei-health", name: "Huawei Health" },
];

const COUNTS = { imported: 3, updated: 1, skipped: 2 };
const COUNTS_2 = { imported: 5, updated: 0, skipped: 1 };

function answerOk() {
  const ask = activeConnectorAsk();
  if (!ask) return;
  if (ask.command === "connectors.list") {
    state.set({
      ...state(),
      connectorOp: {
        command: ask.command,
        ok: true,
        data: {
          connectors: [
            { id: "hevy", version: "1.2.0", name: "Hevy" },
            { id: "huawei-health", version: "0.4.0", name: "Huawei Health" },
          ],
        },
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
        data: { id: ask.forId, version: "1.2.0" },
      },
    });
    return;
  }
  // A run, local or remote: the envelope echoes the node when the ask named
  // one (the conn-bridge2 extension), the data carries the real result.
  state.set({
    ...state(),
    connectorOp: {
      command: ask.command,
      id: ask.id,
      ...(ask.node ? { node: ask.node } : {}),
      ok: true,
      data: { result: COUNTS },
    },
  });
}

function answerOk2() {
  const ask = activeConnectorAsk();
  if (!ask || ask.command !== "connectors.run") return;
  state.set({
    ...state(),
    connectorOp: {
      command: ask.command,
      id: ask.id,
      ...(ask.node ? { node: ask.node } : {}),
      ok: true,
      data: { result: COUNTS_2 },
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
      ...(ask.node ? { node: ask.node } : {}),
      ok: false,
      error: "stranger: node refused the operation",
    },
  });
}

/** An entry-level parse failure of the raw input text, surfaced the way the
 * run route surfaces a thrown entry (HTTP 500 with the VM's words). */
function answerEntryError() {
  const ask = activeConnectorAsk();
  if (!ask || ask.command !== "connectors.run") return;
  state.set({
    ...state(),
    connectorOp: {
      command: ask.command,
      id: ask.id,
      ...(ask.node ? { node: ask.node } : {}),
      ok: false,
      error: "the local node answered HTTP 500: entry: input.text is not valid JSON",
    },
  });
}

/** A remote activation's ready/status response — no input crosses P2P, the
 * entry answers a health/permission check, not an import. */
function answerReady() {
  const ask = activeConnectorAsk();
  if (!ask || ask.command !== "connectors.run") return;
  state.set({
    ...state(),
    connectorOp: {
      command: ask.command,
      id: ask.id,
      ...(ask.node ? { node: ask.node } : {}),
      ok: true,
      data: { result: { status: "ready", connector: ask.id, version: ask.version ?? "1.2.0" } },
    },
  });
}

function keyState(connected: boolean) {
  state.set({
    ...state(),
    connectors: connected ? { hevy: { connected: true } } : {},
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
            seq += 1;
            const parts = [`#${seq}`, name];
            if (args?.id) parts.push(String(args.id));
            if (args?.node) parts.push(`node=${args.node}`);
            if (args?.version) parts.push(`version=${args.version}`);
            if (args?.path) parts.push(String(args.path));
            if (args?.input) {
              parts.push(`input:${Object.keys(args.input).sort().join("+")}`);
            }
            sent.set(parts.join(" "));
          }}
          connectors={CONNECTORS}
        />
      </Page>
      <View style={{ padding: 8, gap: 4 }}>
        <Text>{`probe-cmd: ${sent()}`}</Text>
        <ProbeButton label="probe-ok" onPress={answerOk} />
        <ProbeButton label="probe-ok-2" onPress={answerOk2} />
        <ProbeButton label="probe-list-empty" onPress={answerListEmpty} />
        <ProbeButton label="probe-error" onPress={answerError} />
        <ProbeButton label="probe-entry-error" onPress={answerEntryError} />
        <ProbeButton label="probe-ready" onPress={answerReady} />
        <ProbeButton label="probe-key-on" onPress={() => keyState(true)} />
        <ProbeButton label="probe-key-off" onPress={() => keyState(false)} />
        <ProbeButton
          label="probe-file-csv"
          onPress={() =>
            pickContent.set({
              name: "workouts.csv",
              text: "title,date\nMorning Run,2026-12-01\nEvening Lift,2026-12-02",
            })
          }
        />
        <ProbeButton
          label="probe-file-json"
          onPress={() =>
            pickContent.set({
              name: "motion path detail data.json",
              text: '{"records":[{"sport":"run","duration":1200}]}',
            })
          }
        />
        <ProbeButton
          label="probe-file-bad-json"
          onPress={() => pickContent.set({ name: "broken.json", text: "not json {" })}
        />
        <ProbeButton
          label="probe-file-large"
          onPress={() => pickContent.set({ name: "huge.csv", text: "x".repeat(1024 * 1024 + 1) })}
        />
      </View>
    </View>
  );
}

mount(Probe);
