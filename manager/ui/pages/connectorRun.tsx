/**
 * The LOCAL run controls of one connector card, plus the node pills and the
 * result row shared by both targets. The remote rows live in
 * connectorRemote.tsx; the shared picked-file/version state lives in
 * connectorRunState.ts.
 *
 * Honesty labels, per the review:
 * - local vs remote execution is named on every row;
 * - the run input is the contract-v2 `{fileName, text}` raw contract — the
 *   `id` field is removed everywhere; the UI sends the file's raw text and
 *   never pre-parses, so a bad export file's parse failure comes back in the
 *   run answer and the result row shows it in the entry's own words;
 * - Hevy's API-key state is shown as it is — without a key the live check is
 *   impossible, and the CSV import says it does not need one.
 *
 * All reactive reads stand in the returned JSX (nsh bodies run once).
 */
import { View } from "nsh";
import { CardRow, PillButton } from "../nsh-ui";
import type { PageProps } from "../commands";
import type { DeviceRow } from "../state";
import { fileInput, isJsonFile } from "../connectorFiles";
import {
  activeConnectorAsk,
  answerRecency,
  connectorAnswerFor,
  runConnector,
} from "../connectorsAsk";
import { installLine, runLine } from "../connectorsFormat";
import { nodePick, pickErrors, pickedFiles, pickFileFor } from "./connectorRunState";

/** The node pills of one card: the local node and every paired remote. */
export function NodePills(props: {
  colors: PageProps["colors"];
  id: string;
  remotes: DeviceRow[];
}) {
  const picked = () => nodePick()[props.id] ?? "";
  const pick = (node: string) => nodePick.set({ ...nodePick(), [props.id]: node });
  return (
    <View class="flex-row" style={{ gap: 6 }}>
      <PillButton
        colors={props.colors}
        tone={picked() === "" ? "accent" : "neutral"}
        label="Этот ПК"
        onPress={() => pick("")}
      />
      {props.remotes.map((remote) => (
        <PillButton
          key={remote.id}
          colors={props.colors}
          tone={picked() === remote.id ? "accent" : "neutral"}
          label={remote.name}
          onPress={() => pick(remote.id)}
        />
      ))}
    </View>
  );
}

/** The local run controls of an installed connector: pick the real export
 * file, import it, see the real result. Repeat import works — the button
 * stays live after an answer and re-runs with the same or a newly picked
 * file; what keeps duplicates out is the entry's identity-digest object ids,
 * not the UI. */
export function LocalImportRows(props: {
  colors: PageProps["colors"];
  id: string;
  name: string;
  hasApiKey: boolean;
  keyConnected: boolean;
}) {
  const colors = props.colors;
  const id = () => props.id;
  const picked = () => pickedFiles()[id()];
  const error = () => pickErrors()[id()] ?? "";
  const runAns = () => connectorAnswerFor("connectors.run", id(), "");
  const busy = () => activeConnectorAsk() !== null || runAns()?.state === "loading";
  const json = () => isJsonFile(id());
  const importFile = async () => {
    const file = picked();
    if (!file) return;
    // One-shot path (small files): a single slice read, never file.text().
    const text = await file.readAll();
    runConnector(id(), fileInput(file.name, text));
  };
  return (
    <>
      <CardRow
        colors={colors}
        title={json() ? "JSON-экспорт" : "CSV-экспорт"}
        subtitle={
          json()
            ? "файл экспорта Huawei Health (из ZIP выгрузки данных)"
            : "файл CSV-экспорта из Hevy"
        }
        last={false}
        right={
          <PillButton
            colors={colors}
            tone="neutral"
            label={json() ? "Выбрать JSON" : "Выбрать CSV"}
            disabled={busy()}
            onPress={() => pickFileFor(id())}
          />
        }
      />
      {error() ? (
        <CardRow colors={colors} title="Файл не принят" subtitle={error()} last={false} />
      ) : null}
      {props.hasApiKey ? (
        <CardRow
          colors={colors}
          title="API-ключ"
          subtitle={
            props.keyConnected
              ? "сохранён — живая проверка доступна в диалоге подключения"
              : "не задан — живая проверка невозможна; импорт файла ключа не требует"
          }
          last={false}
        />
      ) : null}
      <CardRow
        colors={colors}
        title="Импорт на этот компьютер"
        subtitle={picked() ? `Файл: ${picked()!.name}` : "сначала выберите файл"}
        last={false}
        right={
          <PillButton
            colors={colors}
            tone="accent"
            label="Импортировать"
            disabled={busy() || !picked()}
            onPress={importFile}
          />
        }
      />
    </>
  );
}

/** The result row of one card: the newest of the one-shot run answer and the
 * streaming finish answer for the selected node (filing recency decides),
 * else the install answer, else an honest «nothing yet». A ready/status
 * answer (a remote availability check) renders as a status line — never as
 * import counts. */
export function ResultRow(props: {
  colors: PageProps["colors"];
  id: string;
  node: string;
  last: boolean;
}) {
  const runAns = () => connectorAnswerFor("connectors.run", props.id, props.node);
  const finishAns = () => connectorAnswerFor("connectors.import.finish", props.id, props.node);
  const installAns = () => connectorAnswerFor("connectors.install", props.id);
  const line = () => {
    const runNewer =
      answerRecency("connectors.run", props.id, props.node) >=
      answerRecency("connectors.import.finish", props.id, props.node);
    const preferred = runNewer ? runAns() : finishAns();
    const fallback = runNewer ? finishAns() : runAns();
    const chosen = preferred ?? fallback;
    if (chosen) return runLine(chosen);
    const install = installAns();
    if (install) return installLine(install);
    return "";
  };
  return (
    <CardRow
      colors={props.colors}
      title="Результат"
      subtitle={line() || "ещё не запускали"}
      last={props.last}
    />
  );
}
