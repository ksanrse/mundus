/**
 * The REMOTE run rows of one connector card. Contract v2 runs unchanged;
 * contract v3 adds the streaming import for files over the one-shot limit.
 *
 * Size routing (owner command, contract v3):
 * - up to 1 MiB: the existing one-shot run — `{id, node, version, input}`
 *   with the file's `{fileName, text}` (backward compat, unchanged);
 * - over 1 MiB up to 512 MiB: a STREAMING import — begin/chunk/finish through
 *   `connectorStream.ts`, the file read in `File.slice` windows, progress
 *   from the chunk acks, cancel, and resume after a disconnect;
 * - over 512 MiB (the target's spool cap): refused here with a clear error.
 *
 * Honesty rules, reviewer-mandated:
 * - the no-input remote run is labeled and rendered as an availability check
 *   («проверка доступности») — NEVER as a completed import; its answer is a
 *   ready/status response and the result row renders it as a status line, not
 *   as import counts;
 * - the with-input one-shot run and the streaming import are real imports on
 *   the target and say so; the streaming progress row shows received/total
 *   bytes from the acks, a cancel button, and «возобновлено» after a resume.
 *
 * DEPENDENCY, flagged in the PR: the manager/src bridge ops relaying a
 * remote `input` and the import.* streaming ops (conn-bridge2, parallel
 * slices) are not on this branch yet — the UI sends the fixed contract
 * shapes regardless and the rows show the bridge's refusal honestly.
 *
 * All reactive reads stand in the returned JSX (nsh bodies run once).
 */
import { Text, View } from "nsh";
import { Input } from "nsh/base";
import { CardRow, PillButton } from "../nsh-ui";
import type { PageProps } from "../commands";
import { fileInput, formatBytes, isJsonFile } from "../connectorFiles";
import { activeConnectorAsk, connectorAnswerFor, runConnector } from "../connectorsAsk";
import {
  ONE_SHOT_LIMIT_BYTES,
  TOTAL_CAP_BYTES,
  cancelStreamingImport,
  progressPercent,
  startStreamingImport,
  streamKey,
  streamStates,
} from "../connectorStream";
import { pickErrors, pickedFiles, pickFileFor, versionDrafts } from "./connectorRunState";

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
  // The with-input run: one-shot up to 1 MiB (backward compat), streaming
  // over it, refused over the 512 MiB spool cap — all before anything sends.
  const importOnNode = async () => {
    const file = picked();
    if (!file || !exact()) return;
    if (file.size > TOTAL_CAP_BYTES) {
      pickErrors.set({ ...pickErrors(), [id()]: "Файл слишком большой: лимит 512 МБ" });
      return;
    }
    pickErrors.set({ ...pickErrors(), [id()]: "" });
    if (file.size > ONE_SHOT_LIMIT_BYTES) {
      await startStreamingImport({ node: props.node, id: id(), version: exact(), file });
      return;
    }
    const text = await file.readAll();
    runConnector(id(), fileInput(file.name, text), { node: props.node, version: exact() });
  };
  return (
    <>
      <CardRow
        colors={colors}
        title={`Запуск на узле «${props.nodeName}»`}
        subtitle="Пакет берётся из собственного хранилища узла, версия должна совпасть точно; по P2P передаётся только текст данных, никогда код или пути."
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
        subtitle="файл для импорта на узел; большие файлы передаются потоково (окно 256 КБ)"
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
        subtitle={
          picked()
            ? `Файл: ${picked()!.name} · ${formatBytes(picked()!.size)}`
            : "сначала выберите файл"
        }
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
      <StreamProgressRow colors={colors} id={props.id} node={props.node} />
    </>
  );
}

/** The streaming progress row of one card: a bar fed by the chunk acks'
 * receivedBytes/totalBytes, the percent and byte counts, «возобновлено»
 * after a resume, and a cancel button while the transfer is live. Rendered
 * only while a stream state exists for this card and node. */
function StreamProgressRow(props: { colors: PageProps["colors"]; id: string; node: string }) {
  const colors = props.colors;
  const state = () => streamStates()[streamKey(props.id, props.node)];
  const percent = () => progressPercent(state()?.receivedBytes ?? 0, state()?.totalBytes ?? 0);
  const active = () => {
    const phase = state()?.phase;
    return phase === "beginning" || phase === "sending" || phase === "finishing";
  };
  const subtitle = () => {
    const s = state();
    if (!s) return "";
    if (s.phase === "error") return s.message ?? "ошибка передачи";
    if (s.phase === "cancelled") return s.message ?? "отменено";
    if (s.phase === "done") return `завершено · ${formatBytes(s.totalBytes)}`;
    if (s.phase === "beginning") return "начинаем передачу…";
    if (s.phase === "finishing") return "завершаем…";
    const base = `${percent()}% · ${formatBytes(s.receivedBytes)} из ${formatBytes(s.totalBytes)}`;
    return s.resumed ? `${base} · возобновлено` : base;
  };
  const cancel = () => {
    const s = state();
    void cancelStreamingImport({ node: props.node, id: props.id, importId: s?.importId });
  };
  return (
    <>
      {state() ? (
        <View
          style={{
            paddingLeft: 16,
            paddingRight: 16,
            paddingTop: 8,
            paddingBottom: 8,
            borderBottomWidth: 1,
            borderColor: colors.border,
          }}
        >
          <View
            style={{
              height: 6,
              borderRadius: 3,
              backgroundColor: colors.raised,
              overflow: "hidden",
            }}
          >
            <View
              style={{
                width: `${percent()}%`,
                height: 6,
                borderRadius: 3,
                backgroundColor: colors.accent,
              }}
            />
          </View>
          <View class="flex-row items-center" style={{ marginTop: 6, gap: 8 }}>
            <Text style={{ fontSize: 12, lineHeight: 16, color: colors.muted, flex: 1 }}>
              {subtitle()}
            </Text>
            {active() ? (
              <PillButton colors={colors} tone="danger" label="Отменить" onPress={cancel} />
            ) : null}
          </View>
        </View>
      ) : null}
    </>
  );
}
