import { Text, View, signal } from "nsh";
import type { ApplicationTheme } from "@/nsh-ui";
import { STORE_GUTTER } from "@/chrome";
import { Button, ProgressBar, SettingsRow, SettingsSection } from "@/kit";
import { Page } from "@/page";
import type { AppIconVariant } from "@/state";
import { formatBytes, type ImportJobStatus } from "@/obsidianImportTypes";
import { ConnectHero, createOrbitController } from "@/pages/obsidianImport/connectHero";

function phaseLabel(phase: string): string {
  switch (phase) {
    case "images":
      return "Загрузка изображений";
    case "notes":
      return "Импорт заметок и записей дневника";
    case "links":
      return "Восстановление связей между заметками";
    case "done":
      return "Импорт завершён";
    default:
      return "Подготовка импорта";
  }
}

function formatCount(n: number): string {
  return n.toLocaleString("ru-RU");
}

function truncateMiddle(value: string, maxLen = 52): string {
  if (value.length <= maxLen) return value;
  const keep = Math.max(8, Math.floor((maxLen - 1) / 2));
  return `${value.slice(0, keep)}…${value.slice(-keep)}`;
}

function pluralRu(n: number, one: string, few: string, many: string): string {
  const mod100 = Math.abs(n) % 100;
  const mod10 = mod100 % 10;
  if (mod100 > 10 && mod100 < 20) return many;
  if (mod10 > 1 && mod10 < 5) return few;
  if (mod10 === 1) return one;
  return many;
}

function ReportRow(props: {
  colors: ApplicationTheme;
  label: string;
  value: string;
  first?: boolean;
}) {
  return (
    <SettingsRow colors={props.colors} first={props.first} title={props.label}>
      <Text
        class="shrink-0"
        style={{ fontSize: 13.5, fontWeight: "500", color: props.colors.foreground }}
      >
        {props.value}
      </Text>
    </SettingsRow>
  );
}

export function StepRun(props: {
  colors: ApplicationTheme;
  appIcon: () => AppIconVariant;
  job: () => ImportJobStatus;
  onCancel: () => void;
}) {
  const showUnresolved = signal(false);
  const showAllUnresolved = signal(false);
  const orbit = createOrbitController();

  const isActive = () => {
    const s = props.job().status;
    return s === "running" || s === "idle";
  };

  const pct = () => {
    const j = props.job();
    if (j.status === "done") return 100;
    if (j.total <= 0) return 0;
    return Math.min(100, Math.round((j.current / j.total) * 100));
  };

  const heroMode = () => {
    const s = props.job().status;
    if (s === "done") return "done" as const;
    if (s === "error" || s === "cancelled") return "error" as const;
    return "busy" as const;
  };

  const heroSubtitle = () => {
    const j = props.job();
    if (j.status === "running") {
      return j.total > 0
        ? `${phaseLabel(j.phase)} · ${formatCount(j.current)} из ${formatCount(j.total)}`
        : phaseLabel(j.phase);
    }
    if (j.status === "done" && j.report) {
      return `Импорт завершён за ${(j.report.durationMs / 1000).toFixed(2)} с`;
    }
    if (j.status === "cancelled") return "Импорт отменён";
    if (j.status === "error") return j.error || "Ошибка импорта";
    return "Подготовка импорта";
  };

  const report = () => props.job().report;
  const rise = () => orbit.riseProgress();
  const topOffset = () => {
    if (props.job().status === "error" || props.job().status === "cancelled") return 96;
    return Math.round(132 * (1 - rise()));
  };
  const showReport = () => Boolean(report()) && rise() > 0.01;

  return (
    <Page colors={props.colors} top={10} gutter={STORE_GUTTER}>
      <View class="flex-col" style={{ gap: 14 }}>
        <View style={{ paddingTop: topOffset() }}>
          <ConnectHero
            colors={props.colors}
            appIcon={props.appIcon}
            mode={heroMode}
            subtitle={heroSubtitle}
            controller={orbit}
          />
        </View>

        {isActive() ? (
          <View class="w-full flex-col items-center" style={{ paddingTop: 4, gap: 10 }}>
            <View testID="obsidian-import-progress" class="w-full" style={{ maxWidth: 340 }}>
              <ProgressBar colors={props.colors} percent={pct()} />
            </View>
            {props.job().currentFile ? (
              <Text
                style={{
                  fontSize: 12,
                  color: props.colors.muted,
                  textAlign: "center",
                  maxWidth: 360,
                }}
              >
                {truncateMiddle(props.job().currentFile)}
              </Text>
            ) : null}
            <Button compact colors={props.colors} label="Отменить" onPress={props.onCancel} />
          </View>
        ) : null}

        {showReport() ? (
          <View
            testID="obsidian-import-report"
            class="flex-col"
            style={{
              gap: 12,
              opacity: rise(),
              transform: [{ translateY: Math.round((1 - rise()) * 16) }],
            }}
          >
            <SettingsSection colors={props.colors}>
              <ReportRow
                first
                colors={props.colors}
                label="Создано / обновлено / без изменений"
                value={`${formatCount(report()!.created)} / ${formatCount(report()!.updated)} / ${formatCount(report()!.unchanged)}`}
              />
              <ReportRow
                colors={props.colors}
                label="Обычные заметки"
                value={formatCount(report()!.notesImported)}
              />
              <ReportRow
                colors={props.colors}
                label="Записи дневника"
                value={formatCount(report()!.journalImported)}
              />
              <ReportRow
                colors={props.colors}
                label="Теги и связи между заметками"
                value={`${formatCount(report()!.tagsCreated)} ${pluralRu(report()!.tagsCreated, "тег", "тега", "тегов")} · ${formatCount(report()!.linksCreated)} ${pluralRu(report()!.linksCreated, "связь", "связи", "связей")}`}
              />
              <ReportRow
                colors={props.colors}
                label="Изображения"
                value={
                  report()!.imagesStored > 0
                    ? `${formatCount(report()!.imagesStored)} шт. (${formatBytes(report()!.imagesStoredBytes)})`
                    : "0"
                }
              />
              <ReportRow
                colors={props.colors}
                label="Пропущено шаблонов / неподдерживаемых"
                value={`${formatCount(report()!.skippedTemplates)} / ${formatCount(report()!.skippedUnsupported)}`}
              />
              <ReportRow
                colors={props.colors}
                label="Время импорта"
                value={`${(report()!.durationMs / 1000).toFixed(2)} с`}
              />
            </SettingsSection>

            {report()!.unresolvedLinks.length > 0 ? (
              <SettingsSection colors={props.colors}>
                <SettingsRow
                  colors={props.colors}
                  first
                  title={`Неразрешённые ссылки (оставлены текстом без скобок): ${formatCount(report()!.unresolvedLinks.length)}`}
                >
                  <Button
                    compact
                    className="shrink-0"
                    colors={props.colors}
                    label={showUnresolved() ? "Скрыть" : "Показать"}
                    onPress={() => showUnresolved.set(!showUnresolved())}
                  />
                </SettingsRow>
                {showUnresolved() ? (
                  <View
                    class="flex-col"
                    style={{ paddingLeft: 16, paddingRight: 16, paddingBottom: 14, gap: 4 }}
                  >
                    {(showAllUnresolved()
                      ? report()!.unresolvedLinks
                      : report()!.unresolvedLinks.slice(0, 30)
                    ).map((item) => (
                      <Text style={{ fontSize: 12, color: props.colors.muted }}>{item}</Text>
                    ))}
                    {report()!.unresolvedLinks.length > 30 ? (
                      <View style={{ paddingTop: 6, alignItems: "flex-start" }}>
                        <Button
                          compact
                          colors={props.colors}
                          label={
                            showAllUnresolved()
                              ? "Свернуть список"
                              : `Показать все (${formatCount(report()!.unresolvedLinks.length)})`
                          }
                          onPress={() => showAllUnresolved.set(!showAllUnresolved())}
                        />
                      </View>
                    ) : null}
                  </View>
                ) : null}
              </SettingsSection>
            ) : null}
          </View>
        ) : null}
      </View>
    </Page>
  );
}
