import { Text, View } from "nsh";
import type { PageProps } from "@/commands";
import { Page } from "@/page";
import { Button, SettingsRow, SettingsSection, Toggle, mixHex } from "@/kit";
import { Icon } from "@/nsh-ui";
import type { IconName } from "@/nsh-ui";
import { effectivePeers } from "@/devDevices";
import { statusLabel } from "@/state";
import { MundusServerBadge } from "@/appIconPicker";

/** The Server screen: Engine lifecycle, runtime settings, sync summary link
 * to Devices, and engine diagnostics. Device pairing itself lives on Devices. */
export function ServerPage(props: PageProps) {
  const state = () => props.state();
  const engineRunning = () => state().engine.status === "running";
  const engineBusy = () =>
    state().engine.status === "starting" || state().engine.status === "stopping";
  const lead = (name: IconName) => <Icon name={name} size={16} color={props.colors.muted} />;

  // Rex's soft danger pill for "Stop Server...": muted red wash on the card
  // surface with light coral ink rather than a harsh solid red block.
  const stopBg = mixHex(props.colors.card, props.colors.danger, 0.22);
  const stopHover = mixHex(props.colors.card, props.colors.danger, 0.32);
  const stopInk = mixHex(props.colors.danger, "#ffffff", 0.38);

  const syncSummary = () => {
    const count = effectivePeers(state()).length;
    const syncText = state().sync.running ? "Синхронизация включена" : "Синхронизация выключена";
    const peersText = count ? `${count} в списке` : "Пока ни одного";
    return `${syncText} · ${peersText}`;
  };

  const toggle = (
    label: string,
    value: boolean,
    command: string,
    description?: string,
    first?: boolean,
  ) => (
    <SettingsRow colors={props.colors} title={label} description={description} first={first}>
      <Toggle
        colors={props.colors}
        label={label}
        on={value}
        onPress={() => props.onCommand(command, { value: !value })}
      />
    </SettingsRow>
  );

  return (
    <Page colors={props.colors} title="Сервер">
      <SettingsSection colors={props.colors}>
        <View
          class="flex-row items-center"
          style={{
            paddingLeft: 14,
            paddingRight: 14,
            paddingTop: 12,
            paddingBottom: 12,
            gap: 12,
          }}
        >
          <MundusServerBadge size={40} />
          <View class="min-w-0 flex-1" style={{ gap: 2 }}>
            <Text style={{ color: props.colors.foreground, fontSize: 13, fontWeight: 600 }}>
              Mundus Server
            </Text>
            <Text style={{ color: props.colors.muted, fontSize: 12 }}>
              {statusLabel(state().engine.status)}
            </Text>
          </View>
          <Button
            compact
            colors={props.colors}
            primary
            disabled={engineBusy()}
            selected={!engineRunning()}
            label={engineRunning() ? "Остановить" : "Запустить"}
            onPress={() => props.onCommand(engineRunning() ? "server.stop" : "server.start")}
            textColor={engineRunning() ? stopInk : undefined}
            hoverStyle={engineRunning() ? { backgroundColor: stopHover } : undefined}
            style={engineRunning() ? { backgroundColor: stopBg } : undefined}
          />
        </View>
      </SettingsSection>

      <SettingsSection colors={props.colors} title="Движок">
        {toggle(
          "Запуск при входе",
          state().settings.autostart,
          "settings.autostart",
          "Движок стартует сам при входе, без Manager",
          true,
        )}
        {toggle(
          "Отчёты о сбоях",
          state().settings.autoCrashReport,
          "settings.autoCrashReport",
          "Автоматическая отправка при падении Engine",
        )}
      </SettingsSection>

      <SettingsSection colors={props.colors} title="Синхронизация">
        <SettingsRow
          colors={props.colors}
          first
          leading={lead("monitor")}
          title="Связанные устройства"
          description={syncSummary()}
        >
          <Button
            compact
            colors={props.colors}
            label="Открыть"
            onPress={() => props.onCommand("route", { route: "devices" })}
          />
        </SettingsRow>
      </SettingsSection>

      <SettingsSection colors={props.colors} title="Диагностика">
        <SettingsRow
          colors={props.colors}
          first
          title="Сообщить об ошибке"
          description="Приложит логи движка за выбранное время и заведёт тикет"
          onPress={() => props.onCommand("report.open", {})}
        />
      </SettingsSection>
    </Page>
  );
}
