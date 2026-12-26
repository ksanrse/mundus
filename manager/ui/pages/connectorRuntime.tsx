import { cleanup, effect, signal, Text, View, untracked } from "nsh";
import { Input } from "nsh/base";
import { CardRow, PillButton } from "../nsh-ui";
import { Card, SectionLabel } from "../page";
import type { PageProps } from "../commands";
import type { DeviceRow } from "../state";
import { remotesOf } from "../nodesFormat";
import {
  activeConnectorAsk,
  askConnectorList,
  connectorAnswerFor,
  disposeConnectors,
  initConnectors,
  installConnector,
  syncConnectors,
} from "../connectorsAsk";
import type { ConnectorAnswer } from "../connectorsAsk";
import {
  LocalImportRows,
  NodePills,
  RemoteActivateRows,
  ResultRow,
  nodePick,
} from "./connectorRun";
import registry from "../../../connectors/registry.json";

/** Which registry connectors carry an API-key connection — the flag the rows
 * label honestly (a live check needs the key; a file import does not). A
 * connector without one is export-only. */
const HAS_API_KEY = new Set(
  (registry.connectors as { id: string; connection?: { type?: string }[] }[])
    .filter((entry) => (entry.connection ?? []).some((way) => way.type === "api"))
    .map((entry) => entry.id),
);

/**
 * The connectors runtime section: per connector of the registry, pick the
 * NODE the run happens on — this computer, or a paired remote — and activate.
 *
 * - LOCAL: the run carries a REAL picked export file (Hevy CSV, Huawei Health
 *   JSON) as the input object; the result row shows the answer's real counts.
 *   No sample input exists anywhere in this section. A connector not yet
 *   installed locally installs from a server-local dist path (the repo-local
 *   `connectors/dist/<id>` built by scripts/build-connectors.mjs, or a
 *   clearly labeled dev path).
 * - REMOTE: «Активировать» relays id + exact version only — the target runs
 *   the package from its OWN store (PR #387 relay route); no input, no path,
 *   no code crosses to a remote node, and the rows say so.
 *
 * The bridge commands (connectors.list / install / run, the run extended with
 * {node, version} by conn-bridge2) and the /v1/connectors + /v1/node routes
 * are the bridge and routes workers' slices; until they land the asks time
 * out and the rows say so. Answers are read from `state.connectorOp` like
 * nodeOp ({command, id?, node?, ok, data|error}); the envelope assumption is
 * isolated in `connectorsAsk.ts`.
 */

/** The user-edited dist path per connector; absent means the repo-local
 * default `connectors/dist/<id>`. */
const pathDrafts = signal<Record<string, string>>({});

export function ConnectorRuntimeSection(
  props: PageProps & { connectors: { id: string; name: string }[] },
) {
  const state = () => props.state();
  initConnectors((ask) =>
    props.onCommand(ask.command, {
      ...(ask.id ? { id: ask.id } : {}),
      ...(ask.path ? { path: ask.path } : {}),
      ...(ask.input ? { input: ask.input } : {}),
      ...(ask.node ? { node: ask.node } : {}),
      ...(ask.version ? { version: ask.version } : {}),
    }),
  );
  cleanup(() => disposeConnectors());
  effect(() => {
    const next = state();
    untracked(() => {
      syncConnectors(next);
      // Ask the installed list once per mount while nothing has asked yet.
      if (!connectorAnswerFor("connectors.list") && !activeConnectorAsk()) {
        askConnectorList();
      }
    });
  });

  const installed = () => installedFrom(connectorAnswerFor("connectors.list"));
  const listAnswer = () => connectorAnswerFor("connectors.list");
  const remotes = () => remotesOf(state());

  return (
    <View>
      <SectionLabel colors={props.colors}>Рантайм коннекторов</SectionLabel>
      <Text
        style={{
          fontSize: 12,
          lineHeight: 17,
          color: props.colors.muted,
          marginBottom: 8,
        }}
      >
        Запуск выполняется на выбранном узле: на ЭТОМ компьютере — с реальным файлом экспорта, на
        сопряжённом узле — по id и точной версии из его собственного хранилища; код, пути и файлы на
        удалённый узел не передаются.
      </Text>
      <Card colors={props.colors}>
        {listAnswer()?.state === "error" ? (
          <CardRow
            colors={props.colors}
            title="Список установленных"
            subtitle={(listAnswer() as { message: string }).message}
            last={props.connectors.length === 0}
          />
        ) : null}
        {props.connectors.map((connector, index, all) => (
          <ConnectorCard
            key={connector.id}
            colors={props.colors}
            id={connector.id}
            name={connector.name}
            hasApiKey={HAS_API_KEY.has(connector.id)}
            installed={installed()[connector.id]}
            remotes={remotes()}
            keyConnected={state().connectors?.[connector.id]?.connected === true}
            last={index === all.length - 1}
          />
        ))}
      </Card>
    </View>
  );
}

/** The installed map (id → version) from the `connectors.list` answer,
 * defensively: `{connectors: […]}` or a bare array. */
function installedFrom(answer: ConnectorAnswer | undefined): Record<string, string> {
  if (!answer || (answer.state !== "ok" && answer.state !== "stale")) return {};
  const data = answer.data as { connectors?: unknown[] } | unknown[] | null;
  const list = Array.isArray(data) ? data : (data as { connectors?: unknown[] } | null)?.connectors;
  if (!Array.isArray(list)) return {};
  const out: Record<string, string> = {};
  for (const entry of list) {
    const item = entry as Record<string, unknown> | null;
    if (item && typeof item.id === "string") out[item.id] = String(item.version ?? "");
  }
  return out;
}

function ConnectorCard(props: {
  colors: PageProps["colors"];
  id: string;
  name: string;
  hasApiKey: boolean;
  installed: string | undefined;
  remotes: DeviceRow[];
  keyConnected: boolean;
  last: boolean;
}) {
  const colors = props.colors;
  const node = () => nodePick()[props.id] ?? "";
  const remote = () => props.remotes.find((entry) => entry.id === node());
  const subtitle = () => {
    const parts: string[] = [];
    if (props.installed) parts.push(`Установлен · v${props.installed}`);
    else parts.push("Не установлен");
    if (!props.hasApiKey) parts.push("только экспорт — живого API нет");
    return parts.join(" · ");
  };
  return (
    <>
      <CardRow colors={colors} title={props.name} subtitle={subtitle()} last={false} />
      <CardRow
        colors={colors}
        title="Узел запуска"
        subtitle={
          props.remotes.length
            ? undefined
            : "нет сопряжённых узлов — доступен только локальный запуск"
        }
        last={false}
        right={<NodePills colors={colors} id={props.id} remotes={props.remotes} />}
      />
      {node() === "" ? (
        props.installed ? (
          <LocalImportRows
            colors={colors}
            id={props.id}
            name={props.name}
            hasApiKey={props.hasApiKey}
            keyConnected={props.keyConnected}
          />
        ) : (
          <InstallRows colors={colors} id={props.id} name={props.name} />
        )
      ) : (
        <RemoteActivateRows
          colors={colors}
          id={props.id}
          name={props.name}
          node={node()}
          nodeName={remote()?.name ?? node()}
          installed={props.installed}
        />
      )}
      <ResultRow colors={colors} id={props.id} node={node()} last={props.last} />
    </>
  );
}

/** The local install controls of a connector the node does not have yet: a
 * server-local dist path, clearly labeled as this machine's own. */
function InstallRows(props: { colors: PageProps["colors"]; id: string; name: string }) {
  const colors = props.colors;
  const id = () => props.id;
  const path = () => pathDrafts()[id()] ?? `connectors/dist/${id()}`;
  const installAns = () => connectorAnswerFor("connectors.install", id());
  const busy = () => activeConnectorAsk() !== null || installAns()?.state === "loading";
  const install = () => installConnector(id(), path().trim());
  return (
    <>
      <CardRow
        colors={colors}
        title="Путь dist"
        subtitle="на ЭТОЙ машине: официальную сборку делает scripts/build-connectors.mjs в connectors/dist/<id>; путь правится для локального dev-пакета"
        last={false}
        right={
          <Input
            value={path()}
            onChange={(event: { value?: string } | string) =>
              pathDrafts.set({
                ...pathDrafts(),
                [id()]: typeof event === "string" ? event : (event.value ?? ""),
              })
            }
            placeholder={`connectors/dist/${id()}`}
            accessibilityLabel={`Путь dist ${props.name}`}
            class="h-8 rounded-[10px] px-2.5 text-[13px]"
            style={{
              backgroundColor: colors.input ?? colors.raised,
              color: colors.foreground,
              width: 220,
            }}
          />
        }
      />
      <CardRow
        colors={colors}
        title="Установка на этот компьютер"
        subtitle="на удалённый узел установка в этот срез не входит"
        last={false}
        right={
          <PillButton
            colors={colors}
            tone="accent"
            label="Установить"
            disabled={busy() || !path().trim()}
            onPress={install}
          />
        }
      />
    </>
  );
}
