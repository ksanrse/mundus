import { View } from "nsh";
import { Card, CardRow, PillButton, SectionLabel, StatusDot } from "@makekosmos/imago-nsh";
import type { ApplicationTheme } from "@makekosmos/imago-nsh";
import type { Command } from "../commands";
import type { HexStatus } from "../state";

export function isDictationPlugin(id: string): boolean {
  return id === "computer.mundus.dictation" || id === "com.kosmos.dictation";
}

export function HexPluginActions(props: {
  id: string;
  hasRow: boolean;
  installed: boolean;
  running: boolean;
  colors: ApplicationTheme;
  onCommand: Command;
}) {
  if (!props.installed) {
    return (
      <PillButton
        colors={props.colors}
        tone="accent"
        label="Установить"
        onPress={() => props.onCommand("plugins.install", { id: props.id })}
      />
    );
  }
  return (
    <>
      <PillButton
        colors={props.colors}
        tone="accent"
        label={props.running ? "Открыть Hex" : "Запустить"}
        onPress={() =>
          props.running
            ? props.onCommand("hex.openSettings", { pane: "settings" })
            : props.onCommand("plugins.launch", { id: props.id })
        }
      />
      {props.hasRow ? (
        <PillButton
          colors={props.colors}
          tone="danger"
          label="Удалить"
          onPress={() => props.onCommand("plugins.remove", { id: props.id })}
        />
      ) : null}
    </>
  );
}

export function HexSettingsNote(props: {
  installed: boolean;
  hex?: HexStatus | null;
  colors: ApplicationTheme;
  onCommand: Command;
}) {
  return (
    <Card colors={props.colors}>
      <CardRow
        colors={props.colors}
        title="Горячая клавиша и параметры записи настраиваются напрямую в Hex"
        subtitle={props.hex?.hexHotkey ? `Текущий хоткей Hex: ${props.hex.hexHotkey}` : undefined}
        last
        right={
          props.hex?.installed || props.installed ? (
            <PillButton
              colors={props.colors}
              label="Открыть настройки Hex"
              onPress={() => props.onCommand("hex.openSettings", { pane: "settings" })}
            />
          ) : null
        }
      />
    </Card>
  );
}

function formatBytes(bytes?: number | null): string {
  if (!bytes) return "";
  if (bytes >= 1_000_000_000) return `${(bytes / 1_000_000_000).toFixed(1)} ГБ`;
  return `${Math.max(1, Math.round(bytes / 1_000_000))} МБ`;
}

export function HexSections(props: {
  id: string;
  installed: boolean;
  hex?: HexStatus | null;
  colors: ApplicationTheme;
  onCommand: Command;
}) {
  const { hex, colors } = props;
  const ready = hex?.state === "ready";
  const installed = Boolean(hex?.installed || props.installed);
  const models = hex?.models ?? [];

  const statusParts: string[] = [];
  if (!hex) {
    statusParts.push("Проверяем статус Hex");
  } else if (hex.error) {
    statusParts.push(hex.error);
  } else if (hex.running) {
    statusParts.push("Запущен");
  } else if (hex.installed) {
    statusParts.push("Установлен, но не запущен");
  } else {
    statusParts.push("Не установлен");
  }
  if (hex?.version) statusParts.push(`v${hex.version}`);
  if (hex?.model) statusParts.push(`модель ${hex.model}`);

  return (
    <>
      <View>
        <SectionLabel colors={colors}>Hex</SectionLabel>
        <Card colors={colors}>
          <CardRow
            colors={colors}
            icon="chip"
            iconFill={colors.raised}
            accent={ready ? colors.success : colors.muted}
            title="Движок распознавания Hex"
            subtitle={statusParts.join(" · ")}
            last
            right={
              <View class="flex-row items-center gap-2">
                <StatusDot colors={colors} tone={ready ? "success" : "muted"} />
                {installed ? (
                  <PillButton
                    colors={colors}
                    label="Открыть настройки Hex"
                    onPress={() => props.onCommand("hex.openSettings", { pane: "settings" })}
                  />
                ) : null}
              </View>
            }
          />
        </Card>
      </View>

      <View>
        <SectionLabel colors={colors}>Модели распознавания</SectionLabel>
        <Card colors={colors}>
          {!models.length ? (
            <CardRow
              colors={colors}
              icon="chip"
              iconFill={colors.raised}
              accent={colors.muted}
              title={hex?.running ? "Список моделей недоступен" : "Hex не запущен"}
              subtitle={
                hex?.installed
                  ? "Запустите Hex, чтобы загрузить и выбрать модель распознавания"
                  : "Установите Hex, чтобы выбирать модели распознавания"
              }
              last
              right={
                hex?.installed && !hex?.running ? (
                  <PillButton
                    colors={colors}
                    tone="accent"
                    label="Запустить"
                    onPress={() => props.onCommand("plugins.launch", { id: props.id })}
                  />
                ) : null
              }
            />
          ) : (
            models.map((model, index) => {
              const sizeText = formatBytes(model.downloadBytes);
              const subtitle = model.selected
                ? "Активная модель"
                : model.installed
                  ? "Установлена"
                  : sizeText
                    ? `Доступна · ${sizeText}`
                    : "Доступна для загрузки";
              return (
                <CardRow
                  key={model.id}
                  colors={colors}
                  icon="chip"
                  iconFill={colors.raised}
                  accent={model.selected ? colors.success : colors.muted}
                  title={model.name || model.id}
                  subtitle={subtitle}
                  last={index === models.length - 1}
                  right={
                    model.selected ? (
                      <PillButton
                        colors={colors}
                        tone="accent"
                        label="Выбрана"
                        onPress={() => {}}
                      />
                    ) : model.installed ? (
                      <PillButton
                        colors={colors}
                        label="Выбрать"
                        onPress={() => props.onCommand("hex.selectModel", { id: model.id })}
                      />
                    ) : (
                      <PillButton
                        colors={colors}
                        tone="accent"
                        label="Скачать и выбрать"
                        onPress={() => props.onCommand("hex.selectModel", { id: model.id })}
                      />
                    )
                  }
                />
              );
            })
          )}
        </Card>
      </View>
    </>
  );
}
