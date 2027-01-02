import { cleanup, mount, signal, Text, View } from "nsh";
import type { CommandArgs } from "@/commands";
import { setConnectorFilePicker } from "@/connectorFiles";
import type { ConnectorsStateMap } from "@/connectorOAuthTypes";
import { cobaltFoundry } from "@/nsh-ui";
import { CONNECTORS } from "@/pages/connectors";
import { ConnectorOAuthPage, resetOAuthSectionState } from "@/pages/connectorOAuth";
import { demoState, type ManagerState } from "@/state";

const huawei = CONNECTORS.find((c) => c.id === "huawei-health")!;
const oauthWay = huawei.connection.find((w) => w.type === "oauth")!;

const initial: ManagerState = {
  ...demoState,
  connectors: {},
};

const state = signal<ManagerState>(initial);
const lastCmd = signal("");

function patchConnectors(patch: Record<string, unknown>) {
  state.set({
    ...state(),
    connectors: {
      ...state().connectors,
      ...patch,
    } as ConnectorsStateMap,
  });
}

function onCommand(name: string, args?: CommandArgs) {
  if (name === "connector.oauth.importFile") {
    lastCmd.set(`${name}:${args?.fileName ?? args?.filePath ?? ""}`);
    return;
  }
  if (name === "connector.oauth.login") {
    lastCmd.set(name);
    patchConnectors({
      "huawei-health": {
        connected: true,
        kind: "huawei_oauth",
        dataOrigin: "sportdata-dre.things.dbankcloud.com",
      },
      oauth: {
        id: "huawei-health",
        status: "done",
        dataOrigin: "sportdata-dre.things.dbankcloud.com",
      },
    });
    return;
  }
  if (name === "connector.oauth.sync") {
    lastCmd.set(name);
    patchConnectors({
      oauthSync: {
        id: "huawei-health",
        status: "running",
        mode: "cloud",
        progress: {
          group: "legacy",
          groupIndex: 1,
          groupTotal: 2,
          stream: "legacy-7",
          streamsDone: 2,
          streamsTotal: 6,
          pagesSynced: 12,
          metricsWritten: 10000,
          objectsWritten: 45,
        },
      },
    });
    return;
  }
  if (name === "connector.oauth.syncReset") {
    lastCmd.set(name);
    patchConnectors({
      oauthSync: { id: "huawei-health", status: "idle" },
    });
    return;
  }
  lastCmd.set(name);
}

mount(() => {
  setConnectorFilePicker(async () => ({
    name: "motion path detail data.json",
    text: "[]",
  }));
  cleanup(() => {
    setConnectorFilePicker(null);
    resetOAuthSectionState();
  });
  return (
    <View class="h-full w-full flex-col" style={{ backgroundColor: cobaltFoundry.shell }}>
      <View class="min-h-0 flex-1 flex-col">
        <ConnectorOAuthPage
          colors={cobaltFoundry}
          state={() => state()}
          onCommand={onCommand}
          connector={huawei}
          oauth={oauthWay}
        />
      </View>
      <View class="flex-row items-center" style={{ gap: 8, padding: 8 }}>
        <Text style={{ fontSize: 11, color: cobaltFoundry.muted }}>{`cmd:${lastCmd()}`}</Text>
        <View
          role="button"
          onPress={() =>
            patchConnectors({
              oauthSync: {
                id: "huawei-health",
                status: "done",
                mode: "cloud",
                durationMs: 392000,
                result: {
                  streamsSynced: 11,
                  pagesSynced: 400,
                  metricsWritten: 2107114,
                  objectsWritten: 2315,
                  recordsCount: 2654964,
                },
              },
            })
          }
        >
          <Text style={{ fontSize: 11, color: cobaltFoundry.accent }}>probe-sync-done</Text>
        </View>
        <View
          role="button"
          onPress={() =>
            patchConnectors({
              oauthSync: {
                id: "huawei-health",
                status: "done",
                mode: "file",
                fileName: "motion path detail data.json",
                durationMs: 1450,
                result: {
                  counts: { create: 12, update: 2, skip: 1, conflict: 0, failed: 0 },
                },
              },
            })
          }
        >
          <Text style={{ fontSize: 11, color: cobaltFoundry.accent }}>probe-file-done</Text>
        </View>
      </View>
    </View>
  );
});
