import { Text, View } from "nsh";
import { rowDivider } from "@/kit";
import { PillButton } from "@/nsh-ui";
import type { ApplicationTheme } from "@/nsh-ui";
import type { BackupRow, StoragePart } from "@/state";

/** Bytes as a row reads them: a decimal unit and one significance step. */
export function sizeText(bytes: number): string {
  const units = ["Б", "КБ", "МБ", "ГБ", "ТБ"];
  let value = bytes;
  let unit = 0;
  while (value >= 1000 && unit < units.length - 1) {
    value /= 1000;
    unit += 1;
  }
  if (unit === 0) return `${bytes} Б`;
  return value >= 10 ? `${Math.round(value)} ${units[unit]}` : `${value.toFixed(1)} ${units[unit]}`;
}

/** Threshold below which a storage slice is too narrow to read on the ring and
 * folds into a single expandable «Другое» bucket. */
const SMALL_PART_SHARE = 0.03;

/** Folds tiny storage segments (< 3% of total) into one expandable «Другое» row
 * so the donut never draws invisible slivers at 12 o'clock. */
export function groupSmallParts(parts: StoragePart[]): StoragePart[] {
  const total = parts.reduce((sum, part) => sum + Math.max(part.bytes, 0), 0);
  if (total <= 0) return parts;
  const major: StoragePart[] = [];
  const minor: StoragePart[] = [];
  for (const part of parts) {
    if (part.bytes / total < SMALL_PART_SHARE) {
      minor.push(part);
    } else {
      major.push(part);
    }
  }
  if (minor.length === 0 || major.length === 0) return parts;
  const otherBytes = minor.reduce((sum, part) => sum + Math.max(part.bytes, 0), 0);
  return [
    ...major,
    {
      id: "other",
      label: "Другое",
      description: "",
      bytes: otherBytes,
      size: sizeText(otherBytes),
      detail: minor.map((part) => ({
        id: part.id,
        label: part.label,
        description: part.description ?? "",
        bytes: part.bytes,
        size: sizeText(part.bytes),
      })),
    },
  ];
}

/** When a backup was taken, as its row reads it: `07/11/2026 \ 23:17`. */
export function stamp(milliseconds: number): string {
  if (!milliseconds) return "";
  const date = new Date(milliseconds);
  const pad = (value: number) => String(value).padStart(2, "0");
  // A backslash built at runtime: a literal `\ ` in the source is an escaped
  // space to the text view and the slash is eaten.
  const slash = String.fromCharCode(92);
  return `${pad(date.getDate())}/${pad(date.getMonth() + 1)}/${date.getFullYear()} ${slash} ${pad(date.getHours())}:${pad(date.getMinutes())}`;
}

/**
 * One backup's row, called inline from the page so its hover reads stay in the
 * page's JSX: the date in mono on the left, and on the right either the size or,
 * under the pointer, the restore button — in a fixed slot, so nothing shifts.
 */
export function BackupRow(props: {
  colors: ApplicationTheme;
  backup: BackupRow;
  last: boolean;
  hovered: boolean;
  onHover: () => void;
  onRestore: () => void;
}) {
  return (
    <View
      onMouseMove={props.onHover}
      class="flex-row items-center"
      style={{
        gap: 10,
        minHeight: 50,
        paddingLeft: 10,
        paddingRight: 10,
        paddingTop: 6,
        paddingBottom: 6,
        borderBottomWidth: props.last ? 0 : 1,
        borderColor: rowDivider(props.colors),
      }}
    >
      <Text
        class="font-mono"
        style={{ fontSize: 13, lineHeight: 18, fontWeight: 600, color: props.colors.foreground }}
      >
        {stamp(props.backup.modified).toUpperCase()}
      </Text>
      <View style={{ flexGrow: 1 }} />
      <View
        style={{
          width: 116,
          height: 28,
          flexShrink: 0,
          alignItems: "flex-end",
          justifyContent: "center",
        }}
      >
        {props.hovered ? (
          <PillButton
            colors={props.colors}
            tone="danger"
            label="Восстановить"
            onPress={props.onRestore}
          />
        ) : (
          <Text class="font-mono" style={{ fontSize: 12.5, color: props.colors.muted }}>
            {props.backup.size}
          </Text>
        )}
      </View>
    </View>
  );
}
