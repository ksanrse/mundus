import { Clipboard, signal, Text, View } from "nsh";
import { Icon, StatusDot } from "@/nsh-ui";
import type { ApplicationTheme, IconName } from "@/nsh-ui";
import { Button, SettingsRow, SettingsSection, Toggle, mixHex, rowDivider } from "@/kit";
import { Page } from "@/page";
import type { PageProps } from "@/commands";
import { CONNECTORS, ConnectorStore } from "@/pages/connectors";
import { NodesSections } from "@/pages/nodes";
import { SyncPolicySection } from "@/pages/syncPolicy";
import { effectivePeers } from "@/devDevices";
import { platformLook } from "@/platforms";

/** Whether this computer's pairing code was just copied (the button says so). */
const codeCopied = signal(false);
let codeCopiedTimer: ReturnType<typeof setTimeout> | undefined;

function copyOwnCode(code: string) {
  void Clipboard.writeText(code);
  codeCopied.set(true);
  clearTimeout(codeCopiedTimer);
  codeCopiedTimer = setTimeout(() => codeCopied.set(false), 1500);
}

/** The device whose trust revocation awaits inline confirmation. */
const confirmDisable = signal("");

/** A device's platform glyph on a raised square, the row's anchor. */
function DeviceTile(props: { colors: ApplicationTheme; icon: IconName }) {
  return (
    <View
      class="items-center justify-center shrink-0"
      style={{
        width: 36,
        height: 36,
        borderRadius: 9,
        backgroundColor: mixHex(props.colors.card, props.colors.foreground, 0.08),
      }}
    >
      <Icon name={props.icon} size={20} color={props.colors.foreground} />
    </View>
  );
}

/** One half of the pairing card, after Rex's «Install on Other Devices». */
function PairOption(props: {
  colors: ApplicationTheme;
  icons: IconName[];
  title: string;
  description: string;
  action: string;
  onPress: () => void;
}) {
  const pillBg = mixHex(props.colors.card, props.colors.foreground, 0.08);
  const pillHover = mixHex(props.colors.card, props.colors.foreground, 0.14);
  return (
    <View class="min-w-0 flex-1 items-center" style={{ paddingHorizontal: 20 }}>
      <View class="flex-row items-center justify-center" style={{ height: 32, gap: 14 }}>
        {props.icons.map((name) => (
          <Icon name={name} size={props.icons.length > 1 ? 24 : 30} color={props.colors.muted} />
        ))}
      </View>
      <Text
        style={{
          marginTop: 12,
          color: props.colors.foreground,
          fontSize: 13.5,
          fontWeight: 600,
          lineHeight: 19,
          textAlign: "center",
        }}
      >
        {props.title}
      </Text>
      <Text
        style={{
          marginTop: 3,
          marginBottom: 14,
          maxWidth: 220,
          color: props.colors.muted,
          fontSize: 12,
          lineHeight: 17,
          textAlign: "center",
        }}
      >
        {props.description}
      </Text>
      <Button
        compact
        colors={props.colors}
        label={props.action}
        style={{ backgroundColor: pillBg, paddingLeft: 14, paddingRight: 14 }}
        hoverStyle={{ backgroundColor: pillHover }}
        onPress={props.onPress}
      />
    </View>
  );
}

export function DevicesPage(props: PageProps) {
  const state = () => props.state();
  const peers = () => effectivePeers(state());
  const incoming = () => state().sync.incoming;
  const ownCode = () => state().sync.ownCode;
  const trustOf = (id: string) =>
    state().registry.devices.find((device) => device.deviceId === id)?.enabled ?? true;

  const pillBg = mixHex(props.colors.card, props.colors.foreground, 0.08);
  const pillHover = mixHex(props.colors.card, props.colors.foreground, 0.14);
  const unlinkRed = "#ef4444";
  const unlinkBg = mixHex(props.colors.card, unlinkRed, 0.24);
  const unlinkHover = mixHex(props.colors.card, unlinkRed, 0.36);
  const unlinkInk = mixHex(unlinkRed, props.colors.foreground, 0.22);

  return (
    <Page colors={props.colors} title="Девайсы">
      {incoming().length ? (
        <SettingsSection colors={props.colors} title="Запросы на подключение">
          {incoming().map((req, index) => (
            <SettingsRow
              key={req.id}
              colors={props.colors}
              first={index === 0}
              leading={<DeviceTile colors={props.colors} icon={platformLook(req.platform).icon} />}
              title={req.name}
              description="Хочет подключиться к этому компьютеру"
            >
              <View class="flex-row items-center" style={{ gap: 8 }}>
                <Button
                  compact
                  colors={props.colors}
                  label="Отклонить"
                  onPress={() => props.onCommand("sync.decline", { id: req.id })}
                />
                <Button
                  compact
                  colors={props.colors}
                  primary
                  selected
                  label="Принять"
                  onPress={() => props.onCommand("sync.accept", { id: req.id })}
                />
              </View>
            </SettingsRow>
          ))}
        </SettingsSection>
      ) : null}

      {peers().length ? (
        <SettingsSection colors={props.colors} title="Связанные устройства">
          {peers().map((device, index) => {
            const look = platformLook(device.platform);
            const status = device.status === "online" ? "Онлайн" : "Не в сети";
            const base = look.label ? `${look.label} · ${status}` : status;
            const trusted = trustOf(device.id);
            const confirming = confirmDisable() === device.id;
            const description = confirming
              ? "Отозвать доверие? Устройство не сможет синхронизироваться."
              : trusted
                ? `${base} · доверено`
                : `${base} · Доверие отозвано`;
            return (
              <SettingsRow
                key={device.id}
                colors={props.colors}
                first={index === 0}
                leading={<DeviceTile colors={props.colors} icon={look.icon} />}
                title={device.name}
                description={description}
              >
                <View class="flex-row items-center" style={{ gap: 8 }}>
                  <StatusDot
                    colors={props.colors}
                    tone={!trusted ? "danger" : device.status === "online" ? "success" : "muted"}
                  />
                  {confirming ? (
                    <>
                      <Button
                        compact
                        colors={props.colors}
                        label="Отмена"
                        onPress={() => confirmDisable.set("")}
                      />
                      <Button
                        compact
                        colors={props.colors}
                        label="Да, отозвать"
                        textColor={unlinkInk}
                        style={{ backgroundColor: unlinkBg }}
                        hoverStyle={{ backgroundColor: unlinkHover }}
                        onPress={() => {
                          confirmDisable.set("");
                          props.onCommand("device.disable", { id: device.id });
                        }}
                      />
                    </>
                  ) : trusted ? (
                    <>
                      <Button
                        compact
                        colors={props.colors}
                        label="Отозвать"
                        textColor={unlinkInk}
                        style={{ backgroundColor: unlinkBg }}
                        hoverStyle={{ backgroundColor: unlinkHover }}
                        onPress={() => confirmDisable.set(device.id)}
                      />
                      <Button
                        compact
                        colors={props.colors}
                        label="Отключить"
                        textColor={unlinkInk}
                        style={{ backgroundColor: unlinkBg }}
                        hoverStyle={{ backgroundColor: unlinkHover }}
                        onPress={() => props.onCommand("device.unlink", { id: device.id })}
                      />
                    </>
                  ) : null}
                </View>
              </SettingsRow>
            );
          })}
        </SettingsSection>
      ) : (
        <SettingsSection colors={props.colors}>
          <View
            class="items-center"
            style={{
              paddingTop: 30,
              paddingBottom: 28,
              paddingLeft: 24,
              paddingRight: 24,
            }}
          >
            <Icon name="globe" size={34} color={props.colors.muted} />
            <Text
              style={{
                marginTop: 12,
                color: props.colors.foreground,
                fontSize: 15,
                fontWeight: 600,
                lineHeight: 20,
                textAlign: "center",
              }}
            >
              Нет связанных устройств
            </Text>
            <Text
              style={{
                marginTop: 4,
                maxWidth: 340,
                color: props.colors.muted,
                fontSize: 12.5,
                lineHeight: 18,
                textAlign: "center",
              }}
            >
              Подключите другое устройство по коду, чтобы синхронизировать задачи, заметки и
              активность.
            </Text>
            <View style={{ marginTop: 14 }}>
              <Button
                compact
                colors={props.colors}
                label="Подключить устройство…"
                style={{ backgroundColor: pillBg, paddingLeft: 16, paddingRight: 16 }}
                hoverStyle={{ backgroundColor: pillHover }}
                onPress={() => props.onCommand("connect.open")}
              />
            </View>
          </View>
        </SettingsSection>
      )}

      <SettingsSection colors={props.colors} title="Новое устройство">
        <View class="flex-row" style={{ paddingTop: 24, paddingBottom: 24 }}>
          <PairOption
            colors={props.colors}
            icons={["devices"]}
            title="Подключиться"
            description="К этому компьютеру, по его коду"
            action={ownCode() ? "Скрыть код" : "Показать код"}
            onPress={() => props.onCommand(ownCode() ? "pairing.hide" : "pairing.code")}
          />
          <View
            style={{
              width: 1,
              marginTop: 4,
              marginBottom: 4,
              backgroundColor: rowDivider(props.colors),
            }}
          />
          <PairOption
            colors={props.colors}
            icons={["windows", "apple", "linux"]}
            title="Подключить по коду"
            description="Код показывает другое устройство"
            action="Ввести код…"
            onPress={() => props.onCommand("connect.open")}
          />
        </View>
        {ownCode() ? (
          <View>
            <SettingsRow
              colors={props.colors}
              leading={<Icon name="key" size={16} color={props.colors.muted} />}
              title="Код этого компьютера"
              description="Введите этот код на другом устройстве"
            >
              <Button
                compact
                colors={props.colors}
                label={codeCopied() ? "Скопировано" : "Копировать"}
                style={{ backgroundColor: pillBg, paddingLeft: 14, paddingRight: 14 }}
                onPress={() => copyOwnCode(ownCode() ?? '')}
              />
            </SettingsRow>
            <View
              role="button"
              accessibilityLabel="Скопировать код"
              onPress={() => copyOwnCode(ownCode() ?? '')}
              style={{
                marginLeft: 16,
                marginRight: 16,
                marginBottom: 12,
                paddingLeft: 10,
                paddingRight: 10,
                paddingTop: 8,
                paddingBottom: 8,
                borderRadius: 6,
                backgroundColor: pillBg,
                cursor: "pointer",
              }}
            >
              <Text
                style={{
                  color: props.colors.foreground,
                  fontSize: 12.5,
                  fontWeight: 500,
                  flexShrink: 1,
                  flexWrap: "wrap",
                }}
              >
                {ownCode()}
              </Text>
            </View>
          </View>
        ) : null}
      </SettingsSection>

      <SyncPolicySection {...props} />
      <NodesSections {...props} />
    </Page>
  );
}

/**
 * Where Mundus gets what it knows: local activity tracking (with its live
 * Engine toggle) and connected external services.
 */
export function SourcesPage(props: PageProps) {
  const state = () => props.state();
  const activityOn = () => state().settings.telemetry;
  const hasExternal = () =>
    CONNECTORS.some((connector) => state().connectors?.[connector.id]?.connected === true);

  return (
    <Page
      colors={props.colors}
      title="Источники"
      hint="Откуда Mundus берёт данные на этом компьютере"
      footer={
        hasExternal() ? (
          <View
            onPress={() => props.onCommand("route", { route: "connectors" })}
            role="button"
            accessibilityLabel="Перейти в магазин коннекторов"
            hoverStyle={{ opacity: 0.9 }}
            class="items-center justify-center rounded-[10px]"
            style={{
              paddingTop: 10,
              paddingBottom: 10,
              backgroundColor: props.colors.accent,
              cursor: "pointer",
            }}
          >
            <Text
              style={{
                fontSize: 14,
                lineHeight: 16,
                fontWeight: "500",
                color: props.colors.accentText,
              }}
            >
              Перейти в магазин коннекторов
            </Text>
          </View>
        ) : undefined
      }
    >
      <SettingsSection colors={props.colors} title="На этом компьютере">
        <SettingsRow
          colors={props.colors}
          first
          leading={<DeviceTile colors={props.colors} icon="pulse" />}
          title="Активность"
          description={activityOn() ? "Время работы в приложениях" : "Сбор активности выключен"}
        >
          <View class="flex-row items-center" style={{ gap: 10 }}>
            <Button
              compact
              colors={props.colors}
              label="Открыть"
              onPress={() => props.onCommand("route", { route: "activity" })}
            />
            <Toggle
              colors={props.colors}
              label="Активность"
              on={activityOn()}
              onPress={() => props.onCommand("settings.telemetry", { value: !activityOn() })}
            />
          </View>
        </SettingsRow>
      </SettingsSection>
      {ConnectorStore(props)}
    </Page>
  );
}
