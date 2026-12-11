import { View } from "nsh";
import { platform } from "os";
import { Card, CardRow, SectionLabel } from "../nsh-ui";
import type { PageProps } from "../commands";
import { Switch } from "../switch";
import { isRead, minutes } from "../state";
import { Page, Pending } from "../page";

export function ActivityPage(props: PageProps) {
  const usage = () => props.state().usage;
  /** The days are summed from the usage table, so the first read of a session
   * takes a moment: a skeleton meanwhile, never «нечего показать». */
  const cold = () => !isRead(props.state(), "usage");
  return (
    <Page colors={props.colors} title="Активность">
      <Pending cold={cold()} colors={props.colors} rows={2}>
        <View>
          <SectionLabel colors={props.colors}>Экранное время</SectionLabel>
          <Card colors={props.colors}>
            <CardRow
              colors={props.colors}
              title="Сегодня"
              subtitle={minutes(usage().todayMinutes)}
            />
            <CardRow
              colors={props.colors}
              title="За неделю"
              subtitle={minutes(usage().weekMinutes)}
              last
            />
          </Card>
        </View>
        <View>
          <SectionLabel colors={props.colors}>Чаще всего</SectionLabel>
          <Card colors={props.colors}>
            {usage().top.length ? (
              usage().top.map((program, index) => (
                <CardRow
                  key={program.name}
                  colors={props.colors}
                  title={program.name}
                  subtitle={minutes(program.minutes)}
                  last={index === usage().top.length - 1}
                />
              ))
            ) : (
              <CardRow
                colors={props.colors}
                title="Пока нечего показать"
                subtitle={
                  platform() === "darwin"
                    ? "Движок пока считает активность только на Windows"
                    : "Учёт активности выключен или пуст"
                }
                last
              />
            )}
          </Card>
        </View>
      </Pending>
    </Page>
  );
}

export function PreferencesPage(props: PageProps) {
  const state = () => props.state();
  return (
    <Page colors={props.colors} title="Настройки">
      <View>
        <SectionLabel colors={props.colors}>Общие</SectionLabel>
        <Card colors={props.colors}>
          <CardRow
            colors={props.colors}
            title="Запуск при входе"
            subtitle="Движок стартует сам при входе — диктовка работает без Manager"
            right={
              <Switch
                colors={props.colors}
                value={state().settings.autostart}
                accessibilityLabel="Запуск при входе"
                onChange={(value) => props.onCommand("settings.autostart", { value })}
              />
            }
          />
          <CardRow
            colors={props.colors}
            title="Телеметрия"
            subtitle="Общая статистика использования Engine"
            right={
              <Switch
                colors={props.colors}
                value={state().settings.telemetry}
                accessibilityLabel="Телеметрия"
                onChange={(value) => props.onCommand("settings.telemetry", { value })}
              />
            }
          />
          <CardRow
            colors={props.colors}
            title="Отчёты о сбоях"
            subtitle="Если Движок упал при запуске, отчёт уйдёт сам — без вашего участия"
            right={
              <Switch
                colors={props.colors}
                value={state().settings.autoCrashReport}
                accessibilityLabel="Автоматически отправлять отчёты о сбоях"
                onChange={(value) => props.onCommand("settings.autoCrashReport", { value })}
              />
            }
          />
          <CardRow
            colors={props.colors}
            title="Ночные сборки"
            subtitle="Кроме стабильных выпусков ставить nightly: новые версии раньше, но это пробные сборки"
            last
            right={
              <Switch
                colors={props.colors}
                value={state().settings.updateChannel === "nightly"}
                accessibilityLabel="Ночные сборки"
                onChange={(value) => props.onCommand("settings.updateChannel", { value })}
              />
            }
          />
        </Card>
      </View>
      <View>
        <SectionLabel colors={props.colors}>Помощь</SectionLabel>
        <Card colors={props.colors}>
          <CardRow
            colors={props.colors}
            title="Сообщить об ошибке"
            subtitle="Движок приложит свои логи за последние часы и заведёт тикет"
            onPress={() => props.onCommand("report.open", { kind: "bug" })}
          />
          <CardRow
            colors={props.colors}
            title="Предложить идею"
            subtitle="Чего не хватает — с логами за выбранное окно"
            last
            onPress={() => props.onCommand("report.open", { kind: "feature" })}
          />
        </Card>
      </View>
    </Page>
  );
}
