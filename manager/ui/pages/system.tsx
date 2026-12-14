import { SettingsRow, SettingsSection, Toggle } from "../kit";
import type { PageProps } from "../commands";
import { Page } from "../page";

export function PreferencesPage(props: PageProps) {
  const state = () => props.state();
  const toggle = (
    label: string,
    value: boolean,
    command: string,
    description: string,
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
    <Page colors={props.colors} title="Настройки" hint="Запуск, обновления и помощь">
      <SettingsSection colors={props.colors} title="Общие">
        {toggle(
          "Запуск при входе",
          state().settings.autostart,
          "settings.autostart",
          "Движок стартует сам при входе, без Manager",
          true,
        )}
        {toggle(
          "Телеметрия",
          state().settings.telemetry,
          "settings.telemetry",
          "Общая статистика использования Engine",
        )}
        {toggle(
          "Отчёты о сбоях",
          state().settings.autoCrashReport,
          "settings.autoCrashReport",
          "Если Движок упал при запуске, отчёт уйдёт сам — без вашего участия",
        )}
        {toggle(
          "Ночные сборки",
          state().settings.updateChannel === "nightly",
          "settings.updateChannel",
          "Кроме стабильных выпусков ставить nightly: новые версии раньше, но это пробные сборки",
        )}
      </SettingsSection>
      <SettingsSection colors={props.colors} title="Помощь">
        <SettingsRow
          colors={props.colors}
          first
          title="Сообщить об ошибке или предложить идею"
          description="Откроется окно: движок приложит свои логи за выбранное время и заведёт тикет"
          onPress={() => props.onCommand("report.open", { kind: "bug" })}
        />
      </SettingsSection>
    </Page>
  );
}
