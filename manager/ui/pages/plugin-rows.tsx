import { View } from "nsh";
import { CardRow, PillButton } from "../nsh-ui";
import type { ApplicationTheme } from "../nsh-ui";
import type { PluginInstall, PluginRow } from "../state";

function versionLine(plugin: PluginRow): string {
  const parts: string[] = [];
  if (plugin.version) parts.push(`Версия ${plugin.version}`);
  if (plugin.running) parts.push("запущен");
  return parts.join(" · ");
}

/**
 * What the row says under its name: an install in flight, why the last one
 * failed, or the newer release it can take. An Engine's refusal is the one thing
 * the user cannot guess, so it is said here rather than only in the log.
 */
export function statusLine(plugin: PluginRow, latest: string | undefined, install?: PluginInstall) {
  const line = versionLine(plugin);
  if (install?.state === "running") {
    return [line, "обновление…"].filter(Boolean).join(" · ");
  }
  if (install?.state === "failed") {
    return [line, `не удалось обновить: ${install.error}`].filter(Boolean).join(" · ");
  }
  return latest ? `${line} — есть ${latest}` : line || plugin.summary;
}

/** A row of the installed list: change its settings, take an update, remove
 * it. A plugin is a setting of this program, not a program beside it, so
 * nothing here launches one. */
export function InstalledRow(props: {
  plugin: PluginRow;
  colors: ApplicationTheme;
  last: boolean;
  /** The newest release the registry names, when it names one newer than the
   * install — nothing to press otherwise. */
  latest?: string;
  /** The press in flight on this row, or why the last one failed: the button
   * waits while the Engine does, and the row says what went wrong. */
  install?: PluginInstall;
  onLaunch?: () => void;
  onConfigure: () => void;
  onUpdate: () => void;
  onRemove: () => void;
}) {
  const { colors, plugin } = props;
  const busy = props.install?.state === "running";
  return (
    <CardRow
      colors={colors}
      icon="plug"
      accent={colors.accent}
      accentTo={colors.accent}
      title={plugin.name}
      subtitle={statusLine(plugin, props.latest, props.install)}
      last={props.last}
      right={
        <View class="flex-row items-center gap-2">
          {props.latest ? (
            <PillButton
              colors={colors}
              tone="accent"
              label={busy ? "Обновление…" : "Обновить"}
              disabled={busy}
              onPress={props.onUpdate}
            />
          ) : null}
          {props.onLaunch ? (
            <PillButton
              colors={colors}
              label={plugin.running ? "Открыть" : "Запустить"}
              onPress={props.onLaunch}
            />
          ) : null}
          <PillButton colors={colors} label="Настроить" onPress={props.onConfigure} />
          <PillButton colors={colors} tone="danger" label="Удалить" onPress={props.onRemove} />
        </View>
      }
    />
  );
}

/** One catalog entry the Engine has not installed yet. */
export function AvailableRow(props: {
  plugin: PluginRow;
  colors: ApplicationTheme;
  last: boolean;
  onInstall: () => void;
}) {
  const { colors, plugin } = props;
  return (
    <CardRow
      colors={colors}
      icon="apps"
      accent={colors.muted}
      accentTo={colors.muted}
      title={plugin.name}
      subtitle={plugin.summary}
      last={props.last}
      right={
        <PillButton colors={colors} tone="accent" label="Установить" onPress={props.onInstall} />
      }
    />
  );
}
