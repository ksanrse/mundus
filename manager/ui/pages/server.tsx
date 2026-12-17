import { Text } from "nsh";
import type { PageProps } from "../commands";
import { Page } from "../page";
import { Button, SettingsRow, SettingsSection, Toggle } from "../kit";
import { Icon } from "../nsh-ui";
import type { IconName } from "../nsh-ui";
import { productVersion, statusLabel } from "../state";

// Ink for the filled stop button: a light pink that stays readable on every
// palette's danger fill, which all sit in the mid-dark red range. A theme token
// would need a full reformat of types.ts, so it lives here until one is wanted.
const STOP_LABEL_INK = "#f9e4e1";

/** The page of the reference: what the Engine is doing right now. */
export function ServerPage(props: PageProps) {
  const state = () => props.state();
  const code = state().sync.ownCode;
  const engineRunning = () => state().engine.status === "running";
  const engineBusy = () =>
    state().engine.status === "starting" || state().engine.status === "stopping";
  const lead = (name: IconName) => <Icon name={name} size={16} color={props.colors.muted} />;
  return (
    <Page colors={props.colors} title="Сервер" hint="Движок Mundus и подключение к нему">
      <SettingsSection colors={props.colors}>
        <SettingsRow
          colors={props.colors}
          first
          title={productVersion(state()) ? `Mundus ${productVersion(state())}` : "Mundus"}
          description={
            productVersion(state())
              ? `${statusLabel(state().engine.status)} · канал ${state().engine.channel}`
              : statusLabel(state().engine.status)
          }
        >
          <Button
            colors={props.colors}
            primary
            selected={!engineRunning()}
            label={engineRunning() ? "Остановить" : "Запустить"}
            onPress={() => props.onCommand(engineRunning() ? "server.stop" : "server.start")}
            textColor={engineRunning() ? STOP_LABEL_INK : undefined}
            style={
              engineRunning()
                ? { backgroundColor: props.colors.danger, borderColor: props.colors.danger }
                : undefined
            }
          />
        </SettingsRow>
        <SettingsRow colors={props.colors} title="Запуск при входе">
          <Toggle
            colors={props.colors}
            label="Запуск при входе"
            on={state().settings.autostart}
            onPress={() =>
              props.onCommand("settings.autostart", { value: !state().settings.autostart })
            }
          />
        </SettingsRow>
      </SettingsSection>

      <SettingsSection colors={props.colors} title="Коннектор">
        <SettingsRow
          colors={props.colors}
          first
          leading={lead("globe")}
          title="Подключить другие устройства"
          description={state().sync.running ? "Синхронизация включена" : "Синхронизация выключена"}
        >
          <Button
            colors={props.colors}
            primary
            selected
            label="Подключить"
            onPress={() => props.onCommand("connect.open")}
          />
        </SettingsRow>
        <SettingsRow
          colors={props.colors}
          leading={lead("key")}
          title="Код этого компьютера"
          description={
            code ? "Введите его на другом устройстве" : "Покажите код тому, кого подключаете"
          }
        >
          <Button
            colors={props.colors}
            label={code ? "Скрыть" : "Показать"}
            onPress={() => props.onCommand(code ? "pairing.hide" : "pairing.code")}
          />
        </SettingsRow>
        {code ? (
          <SettingsRow colors={props.colors} flush title="Код">
            <Text style={{ fontSize: 12, color: props.colors.muted }}>{code}</Text>
          </SettingsRow>
        ) : null}
        <SettingsRow
          colors={props.colors}
          leading={lead("monitor")}
          title="Девайсов подключено"
          description={
            state().sync.peers.length ? `${state().sync.peers.length} в списке` : "Пока ни одного"
          }
        >
          <Button
            colors={props.colors}
            label="Открыть"
            onPress={() => props.onCommand("route", { route: "devices" })}
          />
        </SettingsRow>
      </SettingsSection>

      <SettingsSection colors={props.colors} title="Компьютер">
        <SettingsRow colors={props.colors} first title="Имя">
          <Text style={{ fontSize: 13, color: props.colors.foreground }}>
            {state().client.name}
          </Text>
        </SettingsRow>
      </SettingsSection>
    </Page>
  );
}
