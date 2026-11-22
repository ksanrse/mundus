import { View } from "nsh";
import { Card, CardRow, PillButton, SectionLabel, StatusDot, Switch } from "@makekosmos/imago-nsh";
import type { ApplicationTheme } from "@makekosmos/imago-nsh";
import type { Command } from "../commands";
import { note } from "../modal";
import type { HexStatus } from "../state";

export function isDictationPlugin(id: string): boolean {
  return id === "computer.mundus.dictation" || id === "com.kosmos.dictation";
}

export function HexPluginTopCard(props: {
  id: string;
  name: string;
  summary?: string;
  hasRow: boolean;
  installed: boolean;
  running: boolean;
  hex?: HexStatus | null;
  colors: ApplicationTheme;
  onCommand: Command;
}) {
  return (
    <View>
      <SectionLabel colors={props.colors}>Плагин</SectionLabel>
      <Card colors={props.colors}>
        <CardRow
          colors={props.colors}
          icon="plug"
          accent={props.colors.accent}
          accentTo={props.colors.accent}
          title={props.name}
          subtitle={props.summary}
          right={
            <View class="flex-row items-center gap-2">
              {props.running ? <StatusDot colors={props.colors} /> : null}
              <HexPluginActions
                id={props.id}
                hasRow={props.hasRow}
                installed={props.installed}
                running={props.running}
                colors={props.colors}
                onCommand={props.onCommand}
              />
            </View>
          }
        />
        <CardRow
          colors={props.colors}
          title="Запускать при входе"
          subtitle={
            props.running
              ? "Запускать Hex в фоне при входе в систему (без открытия окна)"
              : "Запустите Hex, чтобы управлять запуском при входе"
          }
          right={
            <View style={{ opacity: props.running ? 1 : 0.45 }}>
              <Switch
                colors={props.colors}
                value={props.hex?.launchOnLogin ?? false}
                accessibilityLabel="Запускать при входе"
                onChange={(value) => {
                  if (props.running) props.onCommand("hex.setLaunchOnLogin", { value });
                }}
              />
            </View>
          }
        />
        <CardRow
          colors={props.colors}
          title="Показывать иконку в Dock"
          subtitle="Оставлять иконку приложения диктовки в Dock после закрытия окна"
          last
          right={
            <Switch
              colors={props.colors}
              value={props.hex?.showDockIcon ?? false}
              accessibilityLabel="Показывать иконку в Dock"
              onChange={(value) => props.onCommand("hex.setShowDockIcon", { value })}
            />
          }
        />
      </Card>
    </View>
  );
}

export function HexPluginActions(props: {
  id: string;
  hasRow: boolean;
  installed: boolean;
  running: boolean;
  colors: ApplicationTheme;
  onCommand: Command;
}) {
  return (
    <>
      {!props.installed ? (
        <PillButton
          colors={props.colors}
          tone="accent"
          label="Установить"
          onPress={() => props.onCommand("plugins.install", { id: props.id })}
        />
      ) : (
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
      )}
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
  const hex = () => props.hex;
  const ready = () => hex()?.state === "ready";
  const installed = () => Boolean(hex()?.installed || props.installed);
  const models = () => hex()?.models ?? [];

  const statusSubtitle = () => {
    const current = hex();
    const parts: string[] = [];
    if (!current) {
      parts.push("Проверяем статус Hex");
    } else if (current.error) {
      parts.push(current.error);
    } else if (current.running) {
      parts.push("Запущен");
    } else if (current.installed) {
      parts.push("Установлен, но не запущен");
    } else {
      parts.push("Не установлен");
    }
    if (current?.version) parts.push(`v${current.version}`);
    if (current?.model) parts.push(`модель ${current.model}`);
    return parts.join(" · ");
  };

  return (
    <>
      <View>
        <SectionLabel colors={props.colors}>Hex</SectionLabel>
        <Card colors={props.colors}>
          <CardRow
            colors={props.colors}
            icon="chip"
            iconFill={props.colors.raised}
            accent={ready() ? props.colors.success : props.colors.muted}
            title="Движок распознавания Hex"
            subtitle={statusSubtitle()}
            last
            right={
              <View class="flex-row items-center gap-2">
                <StatusDot colors={props.colors} tone={ready() ? "success" : "muted"} />
                {installed() ? (
                  <PillButton
                    colors={props.colors}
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
        <View class="flex-row items-center justify-between">
          <SectionLabel colors={props.colors}>
            Модели распознавания (общий пул Mundus + Hex)
          </SectionLabel>
          <PillButton
            colors={props.colors}
            label="Все модели"
            onPress={() => props.onCommand("route", { route: "models" })}
          />
        </View>
        <Card colors={props.colors}>
          {!models().length ? (
            <CardRow
              colors={props.colors}
              icon="chip"
              iconFill={props.colors.raised}
              accent={props.colors.muted}
              title={hex()?.running ? "Список моделей недоступен" : "Hex не запущен"}
              subtitle={
                hex()?.installed
                  ? "Запустите Hex, чтобы загрузить и выбрать модель распознавания"
                  : "Установите Hex, чтобы выбирать модели распознавания"
              }
              last
              right={
                hex()?.installed && !hex()?.running ? (
                  <PillButton
                    colors={props.colors}
                    tone="accent"
                    label="Запустить"
                    onPress={() => props.onCommand("plugins.launch", { id: props.id })}
                  />
                ) : null
              }
            />
          ) : (
            models().map((model, index) => {
              const sizeText = formatBytes(model.downloadBytes);
              const subtitle = model.selected
                ? "Активная модель · синхронизирована в пуле Mundus"
                : model.installed
                  ? "Установлена · синхронизирована в пуле Mundus"
                  : sizeText
                    ? `Доступна · ${sizeText}`
                    : "Доступна для загрузки";
              return (
                <CardRow
                  key={model.id}
                  colors={props.colors}
                  icon="chip"
                  iconFill={props.colors.raised}
                  accent={model.selected ? props.colors.success : props.colors.muted}
                  title={model.name || model.id}
                  subtitle={subtitle}
                  last={index === models().length - 1}
                  right={
                    model.selected ? (
                      <PillButton
                        colors={props.colors}
                        tone="accent"
                        label="Выбрана"
                        onPress={() => {}}
                      />
                    ) : model.installed ? (
                      <PillButton
                        colors={props.colors}
                        label="Выбрать"
                        onPress={() => props.onCommand("hex.selectModel", { id: model.id })}
                      />
                    ) : (
                      <PillButton
                        colors={props.colors}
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
        {note(
          props.colors,
          "Установленные модели связываются между Hex и общим каталогом Mundus (models/gguf) без повторного скачивания.",
        )}
      </View>
    </>
  );
}
