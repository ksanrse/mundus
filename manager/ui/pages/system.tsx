import { Text, View } from "nsh";
import { Button, ProgressBar, SettingsRow, SettingsSection, Toggle, rowDivider } from "@/kit";
import { SelectRow } from "@/select";
import { AppIconPreview, AppIconSection, appIconFromStored } from "@/appIconPicker";
import type { PageProps } from "@/commands";
import { Page } from "@/page";
import { productVersion } from "@/state";
import {
  UPDATE_CHANNEL_OPTIONS,
  channelFromStored,
  effectiveUpdates,
  markUpdateChecked,
  phaseOf,
  resetUpdateNoticeDismissal,
  updateAction,
  updateHeadline,
  updateSubtitle,
} from "@/updateModel";

export function PreferencesPage(props: PageProps) {
  const state = () => props.state();
  const updates = () => effectiveUpdates(state());
  const version = () => productVersion(state()) || updates().currentVersion;
  const phase = () => phaseOf(updates());
  const action = () => updateAction(updates(), Boolean(version()));
  const subtitle = () => updateSubtitle(updates(), version());
  const channelBusy = () => phase().kind === "checking" || phase().kind === "downloading";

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
    <Page colors={props.colors} title="Общие">
      {/* Updates card modeled after Atlas's UpdatesSection: app mark, explicit
          status headline/subtitle, compact pill action button, and channel
          dropdown in one card, all driven by the shared update phase. */}
      <SettingsSection colors={props.colors} overflowVisible>
        <View
          style={{
            paddingLeft: 14,
            paddingRight: 14,
            paddingTop: 12,
            paddingBottom: 12,
            borderBottomWidth: 1,
            borderColor: rowDivider(props.colors),
            gap: 10,
          }}
        >
          <View class="flex-row items-center" style={{ gap: 12 }}>
            <AppIconPreview
              variant={appIconFromStored(state().settings.appIcon)}
              colors={props.colors}
              size={40}
            />
            <View class="min-w-0 flex-1" style={{ gap: 2 }}>
              <Text style={{ color: props.colors.foreground, fontSize: 13, fontWeight: 600 }}>
                {updateHeadline(updates(), version())}
              </Text>
              {subtitle() ? (
                <Text style={{ color: props.colors.muted, fontSize: 12 }}>{subtitle()}</Text>
              ) : null}
            </View>
            <Button
              compact
              colors={props.colors}
              label={action().label}
              disabled={action().disabled}
              selected={action().selected}
              onPress={() => {
                const cmd = action().command;
                if (!cmd) return;
                if (cmd === "updates.check") {
                  markUpdateChecked();
                  resetUpdateNoticeDismissal();
                }
                props.onCommand(cmd, {});
              }}
            />
          </View>
          {phase().kind === "downloading" ? (
            <ProgressBar
              colors={props.colors}
              percent={(phase() as { kind: "downloading"; percent: number }).percent}
              height={4}
            />
          ) : null}
        </View>
        {SelectRow({
          id: "update-channel",
          colors: props.colors,
          title: "Канал обновлений",
          label: "Выбрать канал обновлений",
          first: true,
          disabled: channelBusy(),
          value: channelFromStored(state().settings.updateChannel),
          options: UPDATE_CHANNEL_OPTIONS,
          onSelect: (value) => {
            resetUpdateNoticeDismissal();
            props.onCommand("settings.updateChannel", { value: value === "nightly" });
          },
        })}
      </SettingsSection>

      <AppIconSection
        colors={props.colors}
        value={appIconFromStored(state().settings.appIcon)}
        onSelect={(value) => props.onCommand("settings.appIcon", { value })}
      />

      <SettingsSection colors={props.colors} title="Способности">
        {toggle(
          "Активность",
          state().settings.telemetry,
          "settings.telemetry",
          state().settings.telemetry
            ? "Время работы в приложениях — хранится только на этом устройстве"
            : "Сбор активности выключен",
          true,
        )}
      </SettingsSection>
    </Page>
  );
}
