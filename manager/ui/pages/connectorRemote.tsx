/**
 * The REMOTE run rows of one connector card (contract v2): the exact version
 * the target node must have installed, a no-input AVAILABILITY CHECK, and a
 * real import on the target that carries the picked file's `{fileName, text}`
 * verbatim — data text only, never code or paths, 1 MiB at most.
 *
 * Honesty rules, reviewer-mandated:
 * - the no-input remote run is labeled and rendered as an availability check
 *   («проверка доступности») — NEVER as a completed import; its answer is a
 *   ready/status response and the result row renders it as a status line, not
 *   as import counts;
 * - the with-input remote run is a real import on the target and says so;
 * - a file over the 1 MiB relay limit is refused here with a clear error
 *   before anything is sent.
 *
 * DEPENDENCY, flagged in the PR: the manager/src envelope that relays a
 * remote `input` (conn-bridge2, in parallel) is not on this branch yet — the
 * base bridge refuses remote input client-side. The UI sends the contract
 * shape `{id, node, version, input?}` regardless; until the envelope lands,
 * the remote import button's ask answers with that refusal, honestly.
 *
 * All reactive reads stand in the returned JSX (nsh bodies run once).
 */
import { Input } from "nsh/base";
import { CardRow, PillButton } from "@/nsh-ui";
import type { PageProps } from "@/commands";
import { fileInput, isJsonFile } from "@/connectorFiles";
import { activeConnectorAsk, connectorAnswerFor, runConnector } from "@/connectorsAsk";
import {
  pickErrors,
  pickedFiles,
  pickFileFor,
  remoteTextRefusal,
  versionDrafts,
} from "@/pages/connectorRunState";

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
  const picked = () => pickedFiles()[id()];
  const error = () => pickErrors()[id()] ?? "";
  const json = () => isJsonFile(id());
  const runAns = () => connectorAnswerFor("connectors.run", id(), props.node);
  const busy = () => activeConnectorAsk() !== null || runAns()?.state === "loading";
  const exact = () => version().trim();
  // The no-input run: an availability check on the target, not an import.
  const checkAvailability = () => {
    if (!exact()) return;
    runConnector(id(), undefined, { node: props.node, version: exact() });
  };
  // The with-input run: a real import on the target, the file's raw text
  // relayed verbatim — refused here when over the 1 MiB relay limit.
  const importOnNode = () => {
    const file = picked();
    if (!file || !exact()) return;
    const refusal = remoteTextRefusal(file);
    if (refusal) {
      pickErrors.set({ ...pickErrors(), [id()]: refusal });
      return;
    }
    pickErrors.set({ ...pickErrors(), [id()]: "" });
    runConnector(id(), fileInput(file), { node: props.node, version: exact() });
  };
  return (
    <>
      <CardRow
        colors={colors}
        title={`Запуск на узле «${props.nodeName}»`}
        subtitle="Пакет берётся из собственного хранилища узла, версия должна совпасть точно; по P2P передаётся только текст данных (лимит 1 МБ), никогда код или пути."
        last={false}
      />
      <CardRow
        colors={colors}
        title="Версия пакета"
        subtitle={exact() ? undefined : "укажите точную версию, установленную на узле"}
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
        title="Проверка доступности"
        subtitle="без ввода: проверка доступности и прав на узле — НЕ импорт"
        last={false}
        right={
          <PillButton
            colors={colors}
            tone="neutral"
            label="Проверить доступность"
            disabled={busy() || !exact()}
            onPress={checkAvailability}
          />
        }
      />
      <CardRow
        colors={colors}
        title={json() ? "JSON-экспорт" : "CSV-экспорт"}
        subtitle="файл для импорта на узел — передаётся текстом (лимит 1 МБ)"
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
      <CardRow
        colors={colors}
        title="Импорт на узел"
        subtitle={picked() ? `Файл: ${picked()!.name}` : "сначала выберите файл"}
        last={false}
        right={
          <PillButton
            colors={colors}
            tone="accent"
            label="Импортировать на узел"
            disabled={busy() || !picked() || !exact()}
            onPress={importOnNode}
          />
        }
      />
    </>
  );
}
