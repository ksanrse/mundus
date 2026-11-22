import { View } from "nsh";
import {
  Card,
  CardRow,
  PillButton,
  SectionLabel,
  SkeletonCard,
  StatusDot,
} from "@makekosmos/imago-nsh";
import type { PageProps } from "../commands";
import type { LocalModelRow } from "../state";
import { isRead } from "../state";
import { Page } from "../page";

const FORMAT_ORDER = ["gguf", "coreml", "mlx", "onnx"];

function formatTitle(format: string): string {
  switch (format.toLowerCase()) {
    case "gguf":
      return "GGUF";
    case "coreml":
      return "CoreML";
    case "mlx":
      return "MLX";
    case "onnx":
      return "ONNX";
    default:
      return format.toUpperCase();
  }
}

function groupByFormat(models: LocalModelRow[]): { format: string; rows: LocalModelRow[] }[] {
  const byFormat = new Map<string, LocalModelRow[]>();
  for (const row of models) {
    const key = (row.format || "other").toLowerCase();
    const list = byFormat.get(key) ?? [];
    list.push(row);
    byFormat.set(key, list);
  }
  const ordered: { format: string; rows: LocalModelRow[] }[] = [];
  for (const fmt of FORMAT_ORDER) {
    const rows = byFormat.get(fmt);
    if (rows?.length) {
      ordered.push({ format: fmt, rows });
      byFormat.delete(fmt);
    }
  }
  const rest = Array.from(byFormat.keys()).sort();
  for (const fmt of rest) {
    const rows = byFormat.get(fmt);
    if (rows?.length) ordered.push({ format: fmt, rows });
  }
  return ordered;
}

function rowSubtitle(row: LocalModelRow): string {
  const parts: string[] = [formatTitle(row.format)];
  if (row.size) parts.push(row.size);
  if (row.active) parts.push("активна в Hex");
  if (row.system) parts.push("системная");
  if (row.fileName && row.fileName !== row.name) parts.push(row.fileName);
  return parts.join(" · ");
}

/** Page showing all locally cached models grouped by format, with deletion. */
export function ModelsPage(props: PageProps) {
  const inv = () => props.state().models;
  const groups = () => groupByFormat(inv().models);

  return (
    <Page colors={props.colors} title="Модели">
      {!isRead(props.state(), "models") ? (
        <SkeletonCard colors={props.colors} rows={4} />
      ) : (
        <>
          <Card colors={props.colors}>
            <CardRow
              colors={props.colors}
              icon="chip"
              accent="#15b8a4"
              accentTo="#915bfc"
              title={
                inv().models.length
                  ? `${inv().models.length} мод. · ${inv().totalSize || "0 Б"}`
                  : "Установленных моделей нет"
              }
              subtitle={inv().root || "Каталог моделей Mundus"}
              last
            />
          </Card>

          {!inv().models.length ? (
            <Card colors={props.colors}>
              <CardRow
                colors={props.colors}
                icon="chip"
                iconFill={props.colors.raised}
                accent={props.colors.muted}
                title="Модели ещё не загружены"
                subtitle="Скачайте модель распознавания на странице Диктовки"
                last
                right={
                  <PillButton
                    colors={props.colors}
                    tone="accent"
                    label="Открыть Диктовку"
                    onPress={() =>
                      props.onCommand("route", { route: "plugin/computer.mundus.dictation" })
                    }
                  />
                }
              />
            </Card>
          ) : (
            groups().map((group) => (
              <View key={group.format}>
                <SectionLabel colors={props.colors}>{formatTitle(group.format)}</SectionLabel>
                <Card colors={props.colors}>
                  {group.rows.map((row, index) => (
                    <CardRow
                      key={row.id}
                      colors={props.colors}
                      icon="chip"
                      iconFill={props.colors.raised}
                      accent={row.active ? props.colors.success : props.colors.muted}
                      title={row.name}
                      subtitle={rowSubtitle(row)}
                      last={index === group.rows.length - 1}
                      right={
                        <View class="flex-row items-center gap-2">
                          {row.active ? <StatusDot colors={props.colors} tone="success" /> : null}
                          {row.deletable ? (
                            <PillButton
                              colors={props.colors}
                              tone="danger"
                              label="Удалить"
                              onPress={() =>
                                props.onCommand("models.delete", { id: row.id, name: row.name })
                              }
                            />
                          ) : null}
                        </View>
                      }
                    />
                  ))}
                </Card>
              </View>
            ))
          )}
        </>
      )}
    </Page>
  );
}
