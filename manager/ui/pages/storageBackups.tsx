import { Text, View } from "nsh";
import { PillButton } from "../nsh-ui";
import type { ApplicationTheme } from "../nsh-ui";
import type { BackupRow } from "../state";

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
        borderColor: props.colors.border,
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
