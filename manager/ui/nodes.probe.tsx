import { mount, signal, Text, View } from "nsh";
import { NodesSections } from "./pages/nodes";
import { Page } from "./page";
import { demoState } from "./state";
import type { ManagerState } from "./state";
import { cobaltFoundry } from "./nsh-ui";
import { activeAsk } from "./nodesAsk";

/**
 * A probe for the «Узлы» sections with the bridge simulated by hand: the
 * demo state carries two paired remotes (Мастерская, Pixel 9), the onCommand
 * records what the sections asked, and the probe buttons answer the ask in
 * flight the way the bridge lands it — into `state.nodeStatus` for
 * `node.status`, into `state.nodeOp` for the management commands. No test
 * has the Rust bridge, so this is how an answer reaches the page headless.
 */
const state = signal<ManagerState>({ ...demoState });
const sent = signal("");
const pausedFlag = signal(false);
let requestCounter = 0;

const NAMES: Record<string, string> = { desktop: "Мастерская", phone: "Pixel 9" };
const nameOf = (node: string) => NAMES[node] ?? node;

/** The profile `node.policy.get` answers with (camelCase, active). */
function profileJson(node: string, revision: number) {
  return {
    profileId: "prof-1",
    deviceId: node,
    revision,
    name: "Профиль узла",
    active: true,
    digest: "d".repeat(64),
    rules: [{ resourceKind: "type", resourceId: "core.task", mode: "full", filter: {} }],
  };
}

function answerOk() {
  const ask = activeAsk();
  if (!ask) return;
  requestCounter += 1;
  if (ask.command === "node.status") {
    state.set({
      ...state(),
      nodeStatus: {
        node: ask.node,
        ok: true,
        data: {
          ok: true,
          request_id: `r${requestCounter}`,
          target: ask.node,
          status: {
            device_id: ask.node,
            device_name: nameOf(ask.node),
            running: true,
            paused: pausedFlag(),
            peers: ["some-peer"],
          },
        },
      },
    });
    return;
  }
  let data: unknown;
  switch (ask.command) {
    case "node.peers":
      data = [
        { device_id: "phone", device_name: "Pixel 9", platform: "android", app_version: "0.10.26" },
      ];
      break;
    case "node.sync.pause":
      data = { paused: true };
      break;
    case "node.sync.resume":
      data = { resumed: true };
      break;
    case "node.policy.get":
      data = profileJson(ask.node, 3);
      break;
    case "node.policy.set":
      data = profileJson(ask.node, 4);
      break;
    case "node.revoke":
      data = { declined: true };
      break;
    case "node.device.disable":
      data = { disabled: true };
      break;
    case "node.diag.summary":
      data = { usage_ms: 3_600_000, running_ms: 7_200_000, apps: 4 };
      break;
    default:
      data = { total_bytes: 1_932_735_283, parts: [{ id: "db", bytes: 1_000_000 }] };
  }
  state.set({ ...state(), nodeOp: { command: ask.command, node: ask.node, ok: true, data } });
}

function answerError(message: string) {
  const ask = activeAsk();
  if (!ask) return;
  if (ask.command === "node.status") {
    state.set({ ...state(), nodeStatus: { node: ask.node, ok: false, error: message } });
    return;
  }
  state.set({
    ...state(),
    nodeOp: { command: ask.command, node: ask.node, ok: false, error: message },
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
        <NodesSections
          colors={cobaltFoundry}
          state={() => state()}
          onCommand={(name, args) =>
            sent.set(
              `${name} ${args?.id ?? ""}` +
                (args?.device_id ? ` ${args.device_id}` : "") +
                (args?.policy
                  ? ` rev=${args.policy.expected_revision ?? "-"} rules=${args.policy.rules?.length ?? 0} mode=${args.policy.rules?.[0]?.mode ?? "-"}`
                  : ""),
            )
          }
        />
      </Page>
      <View style={{ padding: 8, gap: 4 }}>
        <Text>{`probe-cmd: ${sent()}`}</Text>
        <ProbeButton label="probe-ok" onPress={answerOk} />
        <ProbeButton label="probe-error" onPress={() => answerError("the node is offline")} />
        <ProbeButton
          label="probe-localdown"
          onPress={() =>
            answerError("the local node is not running (no mundus-server.lock.json found)")
          }
        />
        <ProbeButton
          label={pausedFlag() ? "probe-paused-off" : "probe-paused"}
          onPress={() => pausedFlag.set(!pausedFlag())}
        />
      </View>
    </View>
  );
}

mount(Probe);
