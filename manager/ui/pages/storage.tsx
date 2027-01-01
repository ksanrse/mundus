import { Text, View, signal } from "nsh";
import { PillButton } from "@/nsh-ui";
import { DitherDonut, DitherSwatch, pointOf, sliceAt } from "@/dither";
import type { Frame } from "@/dither";
import { Card, CardRow, SectionLabel } from "@/page";
import { Cancel, Confirm, Modal, note } from "@/modal";
import type { PageProps } from "@/commands";
import type { StoragePart } from "@/state";
import { isRead } from "@/state";
import { Page, Pending } from "@/page";
import { BackupRow, groupSmallParts, sizeText, stamp } from "@/pages/storageBackups";

/**
 * One hue per part, stable by id so a part keeps its colour when the sizes
 * move. The hues are monocode's series colours on a dark surface
 * (`crates/monocode-gpui/src/visuals.rs`'s `color`, branch
 * `mc/migrate-monocode-to-gpui`): the accent blue for the database, then the
 * series greens, purples, ambers and pinks; a part monocode does not name takes
 * the first spare hue its id hashes to. On a light surface the darker variants
 * of the same hues are used, as monocode's `color` does.
 */
const SERIES: Array<[string, string]> = [
  ["#4da3f5", "#4da3f5"],
  ["#4fd57f", "#0a924b"],
  ["#b77df8", "#863ad2"],
  ["#fea247", "#d96700"],
  ["#fa78b2", "#d12c80"],
  ["#3faff3", "#0077d7"],
  ["#2dd4bf", "#0d7f73"],
  ["#e2c541", "#8a6d00"],
  ["#fc5855", "#d01d21"],
];

function partColor(id: string, light: boolean): string {
  const pick = (dark: string, lightVariant: string) => (light ? lightVariant : dark);
  switch (id) {
    case "database":
    case "objects":
      return pick("#4da3f5", "#4da3f5");
    case "packages":
      return pick("#b77df8", "#863ad2");
    case "file_index":
    case "search_index":
    case "free_pages":
      return pick("#2dd4bf", "#0d7f73");
    case "usage_tracker":
      return pick("#fea247", "#d96700");
    case "installations":
    case "links":
      return pick("#fa78b2", "#d12c80");
    case "logs":
      return pick("#fc5855", "#d01d21");
    case "updates":
      return pick("#e2c541", "#8a6d00");
    case "types":
      return pick("#4fd57f", "#0a924b");
    case "sync":
      return pick("#3faff3", "#0077d7");
    case "sqlite_reserved":
    case "backups":
      return pick("#e2c541", "#8a6d00");
    case "other":
      return pick("#8b919a", "#6b7280");
    default: {
      let hash = 0;
      for (const letter of id) hash = (hash * 31 + letter.charCodeAt(0)) | 0;
      const [dark, lightVariant] = SERIES[Math.abs(hash) % SERIES.length];
      return pick(dark, lightVariant);
    }
  }
}

/** Whether the surface is light, as monocode's `color` reads the ink's lightness. */
function lightSurface(background: string): boolean {
  if (!/^#[0-9a-f]{6}$/i.test(background)) return false;
  const channel = (at: number) => parseInt(background.slice(at, at + 2), 16);
  return (0.2126 * channel(1) + 0.7152 * channel(3) + 0.0722 * channel(5)) / 255 > 0.5;
}

/** Biggest first, so the bar leads with what fills the disk. */
function sorted(parts: StoragePart[] | undefined): StoragePart[] {
  return [...(parts ?? [])].sort((left, right) => right.bytes - left.bytes);
}

/** The bar's segments. In the database scope the bar shows the database's own
 * files instead of the database as one part. */
function segments(parts: StoragePart[], databaseOnly: boolean): StoragePart[] {
  if (!databaseOnly) return sorted(parts);
  const database = parts.find((part) => part.id === "database");
  if (!database) return [];
  const items = (database.detail ?? []).map((item, index) => ({
    ...item,
    id: item.id || `database_file_${index}`,
  }));
  if (items.length === 0) return [database];
  const attributed = items.reduce((sum, item) => sum + item.bytes, 0);
  const remainder = database.bytes - attributed;
  if (remainder > 0) {
    items.push({
      id: "sqlite_reserved",
      label: "Журнал и резерв SQLite",
      description: "Журнал изменений, память координации и свободные страницы SQLite.",
      bytes: remainder,
      size: sizeText(remainder),
    });
  }
  return sorted(items);
}

const databaseOnly = signal(false);
const openIds = signal<string[]>([]);
/** The part whose row is open: its slice stays bright while the others dim, and
 * the ring's hole names it. Null while none is open. */
function activePart(parts: StoragePart[]): string | null {
  return openIds().find((id) => parts.some((part) => part.id === id)) ?? null;
}

/** The part under the pointer, whose slice the ring holds bright while it is
 * there. nsh 0.9.0 has no `onMouseEnter` — the pointer move is what reaches JS —
 * so the ring's own frame decides whether a move is still over it. */
const hoveredPart = signal<string | null>(null);
/** The backup a pointer is over, whose row trades its size for the restore button. */
const hoveredBackup = signal<string | null>(null);
/** The row a clean is waiting on confirmation for, if any. */
const pendingClean = signal<string | null>(null);

function toggle(id: string) {
  const open = openIds();
  openIds.set(open.includes(id) ? open.filter((entry) => entry !== id) : [...open, id]);
}

export function StoragePage(props: PageProps) {
  const state = () => props.state();
  const rawParts = () => segments(state().storage.parts, databaseOnly());
  const parts = () => groupSmallParts(rawParts());
  const total = () => parts().reduce((sum, part) => sum + part.bytes, 0);
  const inks = () =>
    parts().map((part) => partColor(part.id, lightSurface(props.colors.background)));
  /** The ring's frame in the header, captured once laid out; the pointer moves are
   * read against it to say whether they are still over the ring. */
  let ringFrame: Frame | null = null;
  /** What a pointer move over the header says: the slice it is on, or none. */
  const pointedAt = (position: { x: number; y: number }): string | null => {
    const frame = ringFrame;
    if (!frame) return null;
    const x = position.x - frame.origin.x;
    const y = position.y - frame.origin.y;
    if (x < 0 || y < 0 || x > frame.size.width || y > frame.size.height) return null;
    return sliceAt(parts(), { x, y });
  };
  const open = (id: string) => openIds().includes(id);
  /** The sizes are a walk of the data directory, so they take a moment on the
   * first read of a session: skeleton until then, the real numbers after —
   * exact, never rounded or guessed. */
  const cold = () => !isRead(props.state(), "storage") || !isRead(props.state(), "backups");
  return (
    <Page colors={props.colors} title="Хранилище" hint="Сколько занимают данные и как их сохранить">
      <Pending cold={cold()} colors={props.colors} rows={4}>
        <Card colors={props.colors} padded>
          <View class="flex-row" style={{ justifyContent: "flex-end" }}>
            <View
              class="flex-row"
              style={{
                position: "relative",
                width: 196,
                height: 27,
                padding: 2,
                borderRadius: 999,
                borderWidth: 1,
                borderColor: props.colors.border,
                backgroundColor: props.colors.raised,
              }}
            >
              <View
                style={{
                  position: "absolute",
                  top: 2,
                  width: 96,
                  height: 23,
                  borderRadius: 999,
                  backgroundColor: props.colors.accent,
                  left: databaseOnly() ? 98 : 2,
                  transitionProperty: "all",
                  transitionDuration: 100,
                  transitionTimingFunction: "ease-in-out",
                }}
              />
              {[
                { label: "Все", database: false },
                { label: "База данных", database: true },
              ].map((scope) => (
                <View
                  onPress={() => {
                    if (databaseOnly() === scope.database) return;
                    databaseOnly.set(scope.database);
                  }}
                  testID={scope.database ? "scope-db" : "scope-all"}
                  role="button"
                  accessibilityLabel={scope.label}
                  class="items-center justify-center"
                  style={{ width: 96, height: 23 }}
                >
                  <Text
                    style={{
                      fontSize: 13,
                      lineHeight: 15,
                      fontWeight: "500",
                      color:
                        databaseOnly() === scope.database
                          ? props.colors.accentText
                          : props.colors.muted,
                    }}
                  >
                    {scope.label}
                  </Text>
                </View>
              ))}
            </View>
          </View>
          <View
            class="items-center"
            style={{ gap: 14, marginTop: 10, marginBottom: 20 }}
            onMouseMove={(event) => {
              const id = pointedAt(pointOf(event));
              if (id !== hoveredPart()) hoveredPart.set(id);
            }}
          >
            <DitherDonut
              parts={parts()}
              inks={inks()}
              active={hoveredPart() ?? activePart(parts())}
              onFrame={(frame) => {
                ringFrame = frame;
              }}
              figure={sizeText(total())}
              ink={props.colors.foreground}
              muted={props.colors.muted}
              testID="storage-ring"
              onPress={(id) => {
                if (parts().find((part) => part.id === id)?.detail?.length) toggle(id);
              }}
            />
            <Text style={{ fontSize: 12, lineHeight: 16, color: props.colors.muted }}>
              {databaseOnly()
                ? "Содержимое рабочей базы Mundus Core и журнал SQLite"
                : "Установки, данные и локальные ИИ-модели Mundus"}
            </Text>
          </View>

          <View>
            {parts().map((part) => (
              <View key={part.id}>
                <View
                  class="flex-row items-center"
                  style={{
                    gap: 10,
                    paddingVertical: 4,
                    borderRadius: 8,
                    paddingHorizontal: 6,
                  }}
                  hoverStyle={{ backgroundColor: "rgba(255,255,255,0.05)" }}
                  onMouseMove={() => {
                    if (hoveredPart() !== part.id) hoveredPart.set(part.id);
                  }}
                  onPress={() => {
                    if (part.detail?.length) toggle(part.id);
                  }}
                >
                  <DitherSwatch color={partColor(part.id, lightSurface(props.colors.background))} />
                  <View style={{ flexGrow: 1, flexShrink: 1, minWidth: 0 }}>
                    <Text
                      style={{
                        fontSize: 13,
                        lineHeight: 18,
                        color: props.colors.foreground,
                      }}
                    >
                      {part.label}
                    </Text>
                  </View>
                  <View
                    style={{
                      width: 116,
                      height: 28,
                      flexShrink: 0,
                      alignItems: "flex-end",
                      justifyContent: "center",
                    }}
                  >
                    {part.cleanable && hoveredPart() === part.id ? (
                      <PillButton
                        colors={props.colors}
                        tone="danger"
                        label="Очистить"
                        onPress={() => pendingClean.set(part.id)}
                      />
                    ) : (
                      <Text class="font-mono" style={{ fontSize: 12.5, color: props.colors.muted }}>
                        {sizeText(part.bytes)}
                      </Text>
                    )}
                  </View>
                </View>
                {open(part.id) && part.detail?.length ? (
                  <View style={{ paddingLeft: 32, paddingBottom: 8 }}>
                    {part.detail.map((item, index) => {
                      const cleanable =
                        part.id === "other" &&
                        Boolean(rawParts().find((entry) => entry.id === item.id)?.cleanable);
                      return (
                        <View
                          key={`${part.id}-${item.id}-${index}`}
                          class="flex-row items-center"
                          style={{ gap: 10, paddingVertical: 4 }}
                        >
                          <View style={{ flexGrow: 1, flexShrink: 1, minWidth: 0 }}>
                            <Text
                              style={{
                                fontSize: 12,
                                lineHeight: 16,
                                color: props.colors.muted,
                              }}
                            >
                              {item.label || item.id}
                            </Text>
                            {item.description ? (
                              <Text
                                style={{
                                  fontSize: 11,
                                  lineHeight: 14,
                                  color: props.colors.muted,
                                  opacity: 0.8,
                                }}
                              >
                                {item.description}
                              </Text>
                            ) : null}
                          </View>
                          {cleanable ? (
                            <PillButton
                              colors={props.colors}
                              tone="danger"
                              label="Очистить"
                              onPress={() => pendingClean.set(item.id)}
                            />
                          ) : null}
                          <Text
                            class="font-mono"
                            style={{ fontSize: 12, color: props.colors.muted }}
                          >
                            {sizeText(item.bytes)}
                          </Text>
                        </View>
                      );
                    })}
                  </View>
                ) : null}
              </View>
            ))}
          </View>
        </Card>

        <View>
          <SectionLabel colors={props.colors}>Резервные копии</SectionLabel>
          <Card colors={props.colors}>
            {state().backups.length ? (
              state().backups.map((backup, index, list) =>
                BackupRow({
                  colors: props.colors,
                  backup,
                  last: index === list.length - 1,
                  hovered: hoveredBackup() === backup.id,
                  onHover: () => {
                    if (hoveredBackup() !== backup.id) hoveredBackup.set(backup.id);
                  },
                  onRestore: () => props.onCommand("backups.restore", { id: backup.id }),
                }),
              )
            ) : (
              <CardRow
                colors={props.colors}
                title="Копий нет"
                subtitle="Engine ещё не сделал ни одной"
                last
              />
            )}
            <CardRow
              colors={props.colors}
              title="Сделать копию сейчас"
              subtitle="Снимок базы рядом с данными Engine"
              last={false}
              right={
                <PillButton
                  colors={props.colors}
                  tone="accent"
                  label="Создать"
                  onPress={() => props.onCommand("backups.create")}
                />
              }
            />
            <CardRow
              colors={props.colors}
              title="Хранить копий"
              subtitle="Старые снимки удаляются автоматически после каждого нового"
              last
              right={
                <View class="flex-row items-center" style={{ gap: 6 }}>
                  <PillButton
                    colors={props.colors}
                    label="−"
                    onPress={() =>
                      props.onCommand("settings.backupRetention", {
                        value: Math.max(1, state().settings.backupRetentionCount - 1),
                      })
                    }
                  />
                  <Text class="font-mono" style={{ fontSize: 13, color: props.colors.foreground }}>
                    {String(state().settings.backupRetentionCount)}
                  </Text>
                  <PillButton
                    colors={props.colors}
                    label="+"
                    onPress={() =>
                      props.onCommand("settings.backupRetention", {
                        value: Math.min(100, state().settings.backupRetentionCount + 1),
                      })
                    }
                  />
                </View>
              }
            />
          </Card>
        </View>
      </Pending>

      {pendingClean() ? (
        <Modal
          title={`Очистить «${parts().find((part) => part.id === pendingClean())?.label ?? pendingClean()}»?`}
          colors={props.colors}
          onDismiss={() => pendingClean.set(null)}
          footer={
            <>
              <Cancel colors={props.colors} onPress={() => pendingClean.set(null)} />
              <Confirm
                colors={props.colors}
                label="Очистить"
                onPress={() => {
                  const id = pendingClean();
                  pendingClean.set(null);
                  if (id) props.onCommand("storage.clean", { id });
                }}
              />
            </>
          }
        >
          {note(
            props.colors,
            `Будет удалено: ${sizeText(parts().find((part) => part.id === pendingClean())?.bytes ?? 0)}. Действие необратимо — данные категории исчезнут, восстановить их будет нельзя.`,
          )}
        </Modal>
      ) : null}
    </Page>
  );
}
