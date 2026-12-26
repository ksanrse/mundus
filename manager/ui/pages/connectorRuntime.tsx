import { cleanup, effect, signal, Text, View, untracked } from "nsh";
import { Input } from "nsh/base";
import { CardRow, PillButton } from "../nsh-ui";
import { Card, SectionLabel } from "../page";
import type { PageProps } from "../commands";
import {
  activeConnectorAsk,
  askConnectorList,
  connectorAnswerFor,
  disposeConnectors,
  initConnectors,
  installAndRun,
  runConnector,
  syncConnectors,
} from "../connectorsAsk";
import type { ConnectorAnswer } from "../connectorsAsk";

/**
 * The connectors runtime section: per connector of the registry, «Установить
 * и запустить» — install from the server-local dist path (repo-local
 * `connectors/dist/<id>`, built by scripts/build-connectors.mjs, or a
 * user-picked path) and run it with a sample input, showing the result.
 *
 * Honesty labels, per the review and the fixed contract:
 * - execution happens on the LOCAL node in this slice — remote execution
 *   over the P2P mgmt channel is out of it, and no node picker pretends
 *   otherwise;
 * - Huawei Health is export-only (no public API) — labeled on its row;
 * - Hevy's live check needs an API key — the connect dialog says so, and
 *   this row notes that the run uses a sample input, not the live API.
 *
 * The bridge commands (connectors.list / install / run) and the /v1/connectors
 * routes are the bridge worker's slice; until they land the asks time out
 * and the rows say so. Answers are read from `state.connectorOp` like
 * nodeOp ({command, id?, ok, data|error}); the envelope assumption is
 * isolated in `connectorsAsk.ts`.
 */

/** The sample input a run press executes with, per connector. The routes
 * worker defines how input reaches the entry's `main()`; the shape here is
 * illustrative and labeled as a sample in the UI. */
const SAMPLE_INPUT: Record<string, Record<string, unknown>> = {
  hevy: { sample: true, workouts: [] },
  "huawei-health": { sample: true, export: [] },
};

/** Connectors with no live API — export-only, labeled as such. */
const EXPORT_ONLY = new Set(["huawei-health"]);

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

  return (
    <View>
      <SectionLabel colors={props.colors}>Локальный рантайм коннекторов</SectionLabel>
      <Text style={{ fontSize: 12, lineHeight: 17, color: props.colors.muted, marginBottom: 8 }}>
        Установка и запуск выполняются на ЛОКАЛЬНОМ узле этой машины — удалённый запуск по P2P в
        этот срез не входит. Dist собирается командой scripts/build-connectors.mjs.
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
          <ConnectorRuntimeRow
            key={connector.id}
            colors={props.colors}
            id={connector.id}
            name={connector.name}
            installed={installed()[connector.id]}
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

function ConnectorRuntimeRow(props: {
  colors: PageProps["colors"];
  id: string;
  name: string;
  installed: string | undefined;
  last: boolean;
}) {
  const colors = props.colors;
  const id = () => props.id;
  const path = () => pathDrafts()[id()] ?? `connectors/dist/${id()}`;
  const installAns = () => connectorAnswerFor("connectors.install", id());
  const runAns = () => connectorAnswerFor("connectors.run", id());
  const busy = () =>
    activeConnectorAsk() !== null ||
    installAns()?.state === "loading" ||
    runAns()?.state === "loading";
  const press = () => {
    const input = SAMPLE_INPUT[id()] ?? { sample: true };
    if (props.installed) runConnector(id(), input);
    else installAndRun(id(), path(), input);
  };
  const subtitle = () => {
    const parts: string[] = [];
    if (props.installed) parts.push(`Установлен · v${props.installed}`);
    else parts.push("Не установлен");
    if (EXPORT_ONLY.has(id())) parts.push("только экспорт — живого API нет");
    else if (!props.installed) parts.push("живая проверка требует API-ключ");
    return parts.join(" · ");
  };
  return (
    <>
      <CardRow
        colors={colors}
        title={props.name}
        subtitle={subtitle()}
        last={false}
        right={
          <PillButton
            colors={colors}
            tone="accent"
            label={props.installed ? "Запустить" : "Установить и запустить"}
            disabled={busy()}
            onPress={press}
          />
        }
      />
      {props.installed ? null : (
        <CardRow
          colors={colors}
          title="Путь dist"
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
      )}
      <CardRow
        colors={colors}
        title="Результат"
        subtitle={resultLine(installAns(), runAns()) || "Запуск с примером ввода"}
        last={props.last}
      />
    </>
  );
}

function resultLine(
  installAns: ConnectorAnswer | undefined,
  runAns: ConnectorAnswer | undefined,
): string {
  if (runAns) return runLine(runAns);
  if (installAns) return installLine(installAns);
  return "";
}

function installLine(answer: ConnectorAnswer): string {
  if (answer.state === "loading") return "Устанавливаем…";
  if (answer.state === "error") return answer.message;
  if (answer.state === "timeout") return "Узел не ответил за 20 с";
  if (answer.state === "stale") return `Нет свежего ответа · ${answer.message ?? "установка"}`;
  const data = answer.data as Record<string, unknown> | null;
  if (data && typeof data === "object") {
    if (data.ok === false) return String(data.error ?? "установка отклонена");
    if (typeof data.version === "string") return `Установлен · v${data.version}`;
  }
  return "Установлен";
}

function runLine(answer: ConnectorAnswer): string {
  if (answer.state === "loading") return "Запускаем…";
  if (answer.state === "error") return answer.message;
  if (answer.state === "timeout") return "Узел не ответил за 20 с";
  if (answer.state === "stale") return `Нет свежего ответа · ${answer.message ?? "запуск"}`;
  const data = answer.data as Record<string, unknown> | null;
  if (data && typeof data === "object") {
    if (data.ok === false) return String(data.error ?? "запуск отклонён");
    if (data.result !== undefined) return `Результат: ${shortJson(data.result)}`;
  }
  return `Результат: ${shortJson(answer.data)}`;
}

function shortJson(value: unknown): string {
  try {
    const text = JSON.stringify(value) ?? String(value);
    return text.length > 120 ? `${text.slice(0, 117)}…` : text;
  } catch {
    return String(value);
  }
}
