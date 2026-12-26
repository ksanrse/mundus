/**
 * The run controls of one connector card, split from the section shell to
 * keep every file small: the node pills, the LOCAL import rows (a real
 * picked export file — never a sample), the REMOTE activation rows (id +
 * exact version only — no input, no path, no code crosses to a remote node),
 * and the result row that shows the run's real answer.
 *
 * Honesty labels, per the review:
 * - local vs remote execution is named on every row;
 * - a remote run says the package comes from the target's OWN store and that
 *   file input is not supported on a remote run in this slice (PR #387);
 * - a bad export file is refused here with its own words, before any ask;
 * - Hevy's API-key state is shown as it is — without a key the live check is
 *   impossible, and the CSV import says it does not need one.
 *
 * All reactive reads stand in the returned JSX (nsh bodies run once).
 */
import { signal, View } from "nsh";
import { Input } from "nsh/base";
import { CardRow, PillButton } from "../nsh-ui";
import type { PageProps } from "../commands";
import type { DeviceRow } from "../state";
import { fileInput, isJsonFile, pickConnectorFile } from "../connectorFiles";
import type { PickedInput } from "../connectorFiles";
import { activeConnectorAsk, connectorAnswerFor, runConnector } from "../connectorsAsk";
import { installLine, runLine } from "../connectorsFormat";

/** The node each connector card runs on: `""` is the local node, else a
 * paired remote's device id. */
export const nodePick = signal<Record<string, string>>({});

/** The file picked per connector, and the honest refusal of a bad one. */
const pickedFiles = signal<Record<string, PickedInput>>({});
const pickErrors = signal<Record<string, string>>({});

/** The version draft per connector (a remote activation); absent means the
 * prefill — the version the local list reported. */
const versionDrafts = signal<Record<string, string>>({});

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
 * file; what keeps duplicates out is the connector's own state, not the UI. */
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
  const pick = async () => {
    try {
      const file = await pickConnectorFile(id());
      if (!file) return; // the user cancelled
      // Refuse a bad export file here, with its own words, before it is
      // stored — the import button stays disabled and no ask ever goes out.
      const built = fileInput(id(), file);
      if (!built.ok) {
        pickErrors.set({ ...pickErrors(), [id()]: built.error });
        return;
      }
      pickedFiles.set({ ...pickedFiles(), [id()]: file });
      pickErrors.set({ ...pickErrors(), [id()]: "" });
    } catch (cause) {
      pickErrors.set({
        ...pickErrors(),
        [id()]: cause instanceof Error ? cause.message : String(cause),
      });
    }
  };
  const importFile = () => {
    const file = picked();
    if (!file) return;
    const built = fileInput(id(), file);
    if (!built.ok) {
      pickErrors.set({ ...pickErrors(), [id()]: built.error });
      return;
    }
    runConnector(id(), built.input);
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
            onPress={pick}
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

/** The remote run controls: the exact version the target node must have
 * installed, and «Активировать» — which relays id+version only. */
export function RemoteActivateRows(props: {
  colors: PageProps["colors"];
  id: string;
  name: string;
  node: string;
  nodeName: string;
  installed: string | undefined;
}) {
  const colors = props.colors;
  const id = () => props.id;
  const version = () => versionDrafts()[id()] ?? props.installed ?? "";
  const runAns = () => connectorAnswerFor("connectors.run", id(), props.node);
  const busy = () => activeConnectorAsk() !== null || runAns()?.state === "loading";
  const activate = () => {
    const exact = version().trim();
    if (!exact) return;
    runConnector(id(), undefined, { node: props.node, version: exact });
  };
  return (
    <>
      <CardRow
        colors={colors}
        title={`Запуск на узле «${props.nodeName}»`}
        subtitle="Пакет берётся из собственного хранилища узла, версия должна совпасть точно; код, пути и файлы не передаются. Ввод файла удалённый запуск в этот срез не входит."
        last={false}
      />
      <CardRow
        colors={colors}
        title="Версия пакета"
        subtitle={version().trim() ? undefined : "укажите точную версию, установленную на узле"}
        last={false}
        right={
          <Input
            value={version()}
            onChange={(event: { value?: string } | string) =>
              versionDrafts.set({
                ...versionDrafts(),
                [id()]: typeof event === "string" ? event : (event.value ?? ""),
              })
            }
            placeholder="1.0.0"
            accessibilityLabel={`Версия ${props.name}`}
            class="h-8 rounded-[10px] px-2.5 text-[13px]"
            style={{
              backgroundColor: colors.input ?? colors.raised,
              color: colors.foreground,
              width: 120,
            }}
          />
        }
      />
      <CardRow
        colors={colors}
        title="Активация на узле"
        subtitle="запуск по id и точной версии (relay маршрут PR #387)"
        last={false}
        right={
          <PillButton
            colors={colors}
            tone="accent"
            label="Активировать"
            disabled={busy() || !version().trim()}
            onPress={activate}
          />
        }
      />
    </>
  );
}

/** The result row of one card: the run answer of the selected node, else the
 * install answer, else an honest «nothing yet». */
export function ResultRow(props: {
  colors: PageProps["colors"];
  id: string;
  node: string;
  last: boolean;
}) {
  const runAns = () => connectorAnswerFor("connectors.run", props.id, props.node);
  const installAns = () => connectorAnswerFor("connectors.install", props.id);
  const line = () => {
    const run = runAns();
    if (run) return runLine(run);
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
