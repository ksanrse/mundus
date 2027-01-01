import { Image, Text, View, signal } from "nsh";
import type { ApplicationTheme } from "@/nsh-ui";
import { STORE_GUTTER } from "@/chrome";
import { Button, SettingsRow, SettingsSection, Toggle, rowDivider } from "@/kit";
import { Page } from "@/page";
import { ServiceLogo } from "@/serviceLogo";
import {
  formatShortDate,
  periodLabel,
  periodPlacementLabel,
  type FileCandidate,
  type PeriodKind,
  type PeriodPlacement,
  type PeriodicSelection,
  type ScanPlan,
} from "@/obsidianImportTypes";

const JOURNAL_GREEN = "#1f9d55";

/** Journal glyph from Atlas (`atlas/ui/icons.ts` → `glyphs.journal`). */
const ATLAS_JOURNAL_GLYPH =
  "data:image/svg+xml,%3Csvg%20width%3D%2224%22%20height%3D%2224%22%20viewBox%3D%220%200%2024%2024%22%20fill%3D%22none%22%20xmlns%3D%22http%3A%2F%2Fwww.w3.org%2F2000%2Fsvg%22%3E%0A%3Cpath%20d%3D%22M16%202V6M8%202V6%22%20stroke%3D%22currentColor%22%20stroke-width%3D%221.5%22%20stroke-linecap%3D%22round%22%20stroke-linejoin%3D%22round%22%2F%3E%0A%3Cpath%20d%3D%22M13%204H11C7.22876%204%205.34315%204%204.17157%205.17157C3%206.34315%203%208.22876%203%2012V14C3%2017.7712%203%2019.6569%204.17157%2020.8284C5.34315%2022%207.22876%2022%2011%2022H13C16.7712%2022%2018.6569%2022%2019.8284%2020.8284C21%2019.6569%2021%2017.7712%2021%2014V12C21%208.22876%2021%206.34315%2019.8284%205.17157C18.6569%204%2016.7712%204%2013%204Z%22%20stroke%3D%22currentColor%22%20stroke-width%3D%221.5%22%20stroke-linecap%3D%22round%22%20stroke-linejoin%3D%22round%22%2F%3E%0A%3Cpath%20d%3D%22M3%2010H21%22%20stroke%3D%22currentColor%22%20stroke-width%3D%221.5%22%20stroke-linecap%3D%22round%22%20stroke-linejoin%3D%22round%22%2F%3E%0A%3Cpath%20d%3D%22M10%2018.5002L9.99999%2013.8474C9.99999%2013.6557%209.86325%2013.5002%209.69458%2013.5002H9M14%2018.4983L15.4855%2013.8923C15.4951%2013.8626%2015.5%2013.8315%2015.5%2013.8002C15.5%2013.6346%2015.3657%2013.5002%2015.2%2013.5002L13%2013.5%22%20stroke%3D%22currentColor%22%20stroke-width%3D%221.5%22%20stroke-linecap%3D%22round%22%20stroke-linejoin%3D%22round%22%2F%3E%0A%3C%2Fsvg%3E%0A";

const ARROW_RIGHT_GLYPH =
  "data:image/svg+xml,%3Csvg%20width%3D%2224%22%20height%3D%2224%22%20viewBox%3D%220%200%2024%2024%22%20fill%3D%22none%22%20xmlns%3D%22http%3A%2F%2Fwww.w3.org%2F2000%2Fsvg%22%3E%3Cpath%20d%3D%22M5%2012H19M19%2012L13%206M19%2012L13%2018%22%20stroke%3D%22currentColor%22%20stroke-width%3D%221.75%22%20stroke-linecap%3D%22round%22%20stroke-linejoin%3D%22round%22%2F%3E%3C%2Fsvg%3E";

function KindPill(props: {
  colors: ApplicationTheme;
  isJournal: boolean;
  label?: string;
  onPress: () => void;
}) {
  return (
    <Button
      compact
      className="shrink-0"
      colors={props.colors}
      label={props.label ?? (props.isJournal ? "Дневник" : "Заметка")}
      textColor={props.isJournal ? "#ffffff" : undefined}
      style={props.isJournal ? { backgroundColor: JOURNAL_GREEN } : undefined}
      hoverStyle={props.isJournal ? { opacity: 0.9 } : undefined}
      onPress={props.onPress}
    />
  );
}

const FOLDER_PAGE_SIZE = 40;
const MAYBE_PREVIEW_LIMIT = 8;

export function StepJournal(props: {
  colors: ApplicationTheme;
  scan: () => ScanPlan | null;
  journalPaths: () => Set<string>;
  onToggleFile: (relPath: string, checked: boolean) => void;
  onToggleFolder: (folder: string, checked: boolean) => void;
  periodic: () => PeriodicSelection;
  onUpdatePeriodic: (
    kind: Exclude<PeriodKind, "daily">,
    asJournal: boolean,
    placement: PeriodPlacement,
  ) => void;
}) {
  const expanded = signal<Record<string, boolean>>({});
  const folderLimits = signal<Record<string, number>>({});
  const showAllMaybe = signal(false);

  const journalGroups = () => {
    const scan = props.scan();
    if (!scan) return [];
    const map = new Map<string, FileCandidate[]>();
    for (const f of scan.files) {
      const key = f.folder || "Корень хранилища";
      const list = map.get(key) ?? [];
      list.push(f);
      map.set(key, list);
    }
    const selected = props.journalPaths();
    return Array.from(map.entries())
      .map(([folder, files]) => {
        const checkedCount = files.filter((f) => selected.has(f.relPath)).length;
        const hasJournalCandidate = files.some(
          (f) => f.suggestedJournal || selected.has(f.relPath),
        );
        return {
          folder,
          rawFolder: files[0]?.folder ?? "",
          files,
          checkedCount,
          allChecked: files.length > 0 && checkedCount === files.length,
          partial: checkedCount > 0 && checkedCount < files.length,
          hasJournalCandidate,
        };
      })
      .filter((g) => g.hasJournalCandidate);
  };

  const toggleExpand = (folder: string) => {
    const cur = expanded();
    expanded.set({ ...cur, [folder]: !cur[folder] });
  };

  const maybeFiles = () =>
    (props.scan()?.files ?? []).filter((f) => f.maybeJournal && !f.suggestedJournal);
  const periodicBuckets = () => props.scan()?.periodicSummary ?? [];
  const groups = () => journalGroups();

  return (
    <Page colors={props.colors} top={10} gutter={STORE_GUTTER}>
      <View class="flex-col" style={{ gap: 14 }}>
        <View
          class="flex-col items-center justify-center"
          style={{ paddingTop: 6, paddingBottom: 8, gap: 12 }}
        >
          <View class="flex-row items-center justify-center" style={{ gap: 16 }}>
            <View
              class="items-center justify-center"
              style={{
                width: 48,
                height: 48,
                borderRadius: 13,
                backgroundColor: "#1c1233",
              }}
            >
              <ServiceLogo
                path="manager/ui/assets/connectors/obsidian.svg"
                fallback="logbook"
                fallbackColor="#a78bfa"
                size={30}
                radius={6}
              />
            </View>

            <Image
              src={ARROW_RIGHT_GLYPH}
              style={{ width: 20, height: 20, tintColor: props.colors.muted }}
              accessibilityLabel="перенос в"
            />

            <View
              class="items-center justify-center"
              style={{
                width: 48,
                height: 48,
                borderRadius: 13,
                backgroundColor: "#12282d",
              }}
            >
              <Image
                src={ATLAS_JOURNAL_GLYPH}
                style={{ width: 26, height: 26, tintColor: "#4cc3d3" }}
                accessibilityLabel="Дневник"
              />
            </View>
          </View>

          <Text
            style={{
              maxWidth: 430,
              fontSize: 12.5,
              lineHeight: 18,
              color: props.colors.muted,
              textAlign: "center",
            }}
          >
            В Mundus дневник хранится отдельным типом с привязкой к датам, поэтому дневниковые
            записи лучше сразу перенести в него.
          </Text>
        </View>

        {groups().length > 0 ? (
          <SettingsSection colors={props.colors}>
            {groups().map((group, idx) => {
              const open = !!expanded()[group.folder];
              const folderPillLabel = group.allChecked
                ? "Вся папка — дневник"
                : group.partial
                  ? `Дневник: ${group.checkedCount}/${group.files.length}`
                  : "Сделать дневником";
              return (
                <View>
                  <SettingsRow
                    colors={props.colors}
                    first={idx === 0}
                    onPress={() => toggleExpand(group.folder)}
                    leading={
                      <Text
                        style={{
                          width: 14,
                          fontSize: 12,
                          color: props.colors.muted,
                          textAlign: "center",
                        }}
                      >
                        {open ? "▾" : "▸"}
                      </Text>
                    }
                    title={group.folder}
                    description={`${group.checkedCount} из ${group.files.length} в дневнике`}
                  >
                    <KindPill
                      colors={props.colors}
                      isJournal={group.allChecked}
                      label={folderPillLabel}
                      onPress={() => props.onToggleFolder(group.rawFolder, !group.allChecked)}
                    />
                  </SettingsRow>

                  {open ? (
                    <View>
                      {group.files
                        .slice(0, folderLimits()[group.folder] ?? FOLDER_PAGE_SIZE)
                        .map((file) => {
                          const checked = props.journalPaths().has(file.relPath);
                          return (
                            <View
                              style={{
                                paddingLeft: 18,
                                borderTopWidth: 1,
                                borderColor: rowDivider(props.colors),
                              }}
                            >
                              <SettingsRow
                                colors={props.colors}
                                first
                                title={file.title}
                                description={
                                  file.reason
                                    ? `${formatShortDate(file.resolvedDate)} · ${file.reason}`
                                    : formatShortDate(file.resolvedDate)
                                }
                              >
                                <KindPill
                                  colors={props.colors}
                                  isJournal={checked}
                                  onPress={() => props.onToggleFile(file.relPath, !checked)}
                                />
                              </SettingsRow>
                            </View>
                          );
                        })}
                      {group.files.length > (folderLimits()[group.folder] ?? FOLDER_PAGE_SIZE) ? (
                        <View
                          style={{
                            paddingLeft: 34,
                            paddingRight: 16,
                            paddingTop: 10,
                            paddingBottom: 10,
                            borderTopWidth: 1,
                            borderColor: rowDivider(props.colors),
                            alignItems: "flex-start",
                          }}
                        >
                          <Button
                            compact
                            colors={props.colors}
                            label={`Показать ещё (осталось ${group.files.length - (folderLimits()[group.folder] ?? FOLDER_PAGE_SIZE)})`}
                            onPress={() => {
                              const cur = folderLimits();
                              const next =
                                (cur[group.folder] ?? FOLDER_PAGE_SIZE) + FOLDER_PAGE_SIZE;
                              folderLimits.set({ ...cur, [group.folder]: next });
                            }}
                          />
                        </View>
                      ) : null}
                    </View>
                  ) : null}
                </View>
              );
            })}
          </SettingsSection>
        ) : (
          <SettingsSection colors={props.colors}>
            <SettingsRow
              colors={props.colors}
              first
              title="Дневниковые папки не найдены"
              description="Все файлы импортируются как обычные заметки"
            />
          </SettingsSection>
        )}

        {maybeFiles().length > 0 ? (
          <SettingsSection
            colors={props.colors}
            title={`Не распознано как дневник, но похоже (${maybeFiles().length})`}
          >
            {(showAllMaybe() ? maybeFiles() : maybeFiles().slice(0, MAYBE_PREVIEW_LIMIT)).map(
              (file, idx) => {
                const checked = props.journalPaths().has(file.relPath);
                return (
                  <SettingsRow
                    colors={props.colors}
                    first={idx === 0}
                    title={file.relPath}
                    description={`${formatShortDate(file.resolvedDate)} · ${file.reason || "дата в имени"}`}
                  >
                    <KindPill
                      colors={props.colors}
                      isJournal={checked}
                      onPress={() => props.onToggleFile(file.relPath, !checked)}
                    />
                  </SettingsRow>
                );
              },
            )}
            {maybeFiles().length > MAYBE_PREVIEW_LIMIT ? (
              <View
                style={{
                  paddingLeft: 16,
                  paddingRight: 16,
                  paddingTop: 10,
                  paddingBottom: 10,
                  borderTopWidth: 1,
                  borderColor: rowDivider(props.colors),
                  alignItems: "flex-start",
                }}
              >
                <Button
                  compact
                  colors={props.colors}
                  label={
                    showAllMaybe() ? "Свернуть список" : `Показать все (${maybeFiles().length})`
                  }
                  onPress={() => showAllMaybe.set(!showAllMaybe())}
                />
              </View>
            ) : null}
          </SettingsSection>
        ) : null}

        {periodicBuckets().length > 0 ? (
          <SettingsSection colors={props.colors} title="Периодические заметки">
            {periodicBuckets()
              .filter((bucket) => bucket.kind !== "daily")
              .map((bucket, idx) => {
                const kind = bucket.kind as Exclude<PeriodKind, "daily">;
                const rule = props.periodic()[kind];
                return (
                  <View
                    style={{
                      borderTopWidth: idx === 0 ? 0 : 1,
                      borderColor: rowDivider(props.colors),
                    }}
                  >
                    <SettingsRow
                      colors={props.colors}
                      first
                      title={`${periodLabel(bucket.kind)} (${bucket.count})`}
                      description={`Например: ${bucket.sampleTitle}`}
                    >
                      <Toggle
                        colors={props.colors}
                        label={`Считать дневником: ${periodLabel(bucket.kind)}`}
                        on={rule.asJournal}
                        onPress={() =>
                          props.onUpdatePeriodic(kind, !rule.asJournal, rule.placement)
                        }
                      />
                    </SettingsRow>
                    {rule.asJournal ? (
                      <View
                        class="flex-row items-center"
                        style={{ paddingLeft: 16, paddingRight: 16, paddingBottom: 13, gap: 8 }}
                      >
                        <Button
                          compact
                          selected={rule.placement === "start"}
                          colors={props.colors}
                          label={periodPlacementLabel(kind, "start")}
                          onPress={() => props.onUpdatePeriodic(kind, true, "start")}
                        />
                        <Button
                          compact
                          selected={rule.placement === "end"}
                          colors={props.colors}
                          label={periodPlacementLabel(kind, "end")}
                          onPress={() => props.onUpdatePeriodic(kind, true, "end")}
                        />
                      </View>
                    ) : null}
                  </View>
                );
              })}
          </SettingsSection>
        ) : null}
      </View>
    </Page>
  );
}
