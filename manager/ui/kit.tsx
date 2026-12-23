import { Text, View } from "nsh";
import { Switch } from "./nsh-ui";
import type { ApplicationTheme } from "./nsh-ui";

/**
 * The controls every page draws the same way, at Atlas's own numbers: a
 * button is a bordered 13-point box, a group is a rounded-xl card of 13/500
 * rows with 16-point side padding, a section title is 12/600, a switch sits in
 * a 45×29 box. Copied from Atlas's `kit.tsx` / `settings.tsx` so the two
 * apps read as one; the palette stays the Manager's own.
 */

/** The interface's body size; Atlas reads it from a signal, we keep one. */
const UI = 13;

/** A pressable label: a bordered box that takes the accent when selected. */
export function Button(props: {
  label: string;
  colors: ApplicationTheme;
  onPress: () => void;
  selected?: boolean;
  disabled?: boolean;
  primary?: boolean;
  textColor?: string;
  className?: string;
  style?: Record<string, unknown>;
}) {
  return (
    <View
      onPress={props.disabled ? undefined : props.onPress}
      role="button"
      accessibilityLabel={props.primary ? props.label : undefined}
      accessibilityState={{
        selected: !!props.selected,
        disabled: !!props.disabled,
      }}
      class={`rounded-md border px-3 py-2 ${props.className ?? ""}`}
      style={{
        backgroundColor: props.selected ? props.colors.card : props.colors.background,
        borderColor: props.selected ? props.colors.accent : props.colors.border,
        opacity: props.disabled ? 0.5 : 1,
        ...props.style,
      }}
    >
      <Text
        style={{
          fontSize: UI,
          fontWeight: props.primary ? 600 : 400,
          color: props.textColor ?? (props.selected ? props.colors.foreground : props.colors.muted),
        }}
      >
        {props.label}
      </Text>
    </View>
  );
}

/** A dimmed page over everything with one card in the middle (Atlas's Dialog). */
export function Dialog(props: {
  title: string;
  colors: ApplicationTheme;
  onDismiss?: () => void;
  footer?: any;
  children: any;
}) {
  return (
    <View class="absolute inset-0 items-center justify-center bg-[#00000080] px-4">
      <View
        class="w-full max-w-[440px] rounded-xl border p-4"
        style={{
          borderColor: props.colors.border,
          backgroundColor: props.colors.card,
        }}
      >
        <Text class="mb-3 text-[14px]" style={{ color: props.colors.foreground }}>
          {props.title}
        </Text>
        <View style={{ gap: 10 }}>{props.children}</View>
        {props.footer ? (
          <View class="mt-4 flex-row items-center justify-end" style={{ gap: 12 }}>
            {props.footer}
          </View>
        ) : null}
      </View>
    </View>
  );
}

/** The quiet line that names a group of rows. */
export function SectionTitle(props: { children: string; colors: ApplicationTheme }) {
  return (
    <Text
      style={{
        marginBottom: 12,
        color: props.colors.foreground,
        fontSize: UI - 1,
        fontWeight: 600,
        lineHeight: UI + 6,
      }}
    >
      {props.children}
    </Text>
  );
}

/** A titled group of rows: the rounded card a settings page is built from. */
export function SettingsSection(props: {
  colors: ApplicationTheme;
  title?: string;
  note?: string;
  children: any;
}) {
  return (
    <View style={{ marginBottom: 22 }}>
      {props.title ? <SectionTitle colors={props.colors}>{props.title}</SectionTitle> : null}
      {props.note ? (
        <Text
          style={{
            marginBottom: 8,
            color: props.colors.muted,
            fontSize: UI - 1,
            lineHeight: UI + 4,
          }}
        >
          {props.note}
        </Text>
      ) : null}
      <View
        class="rounded-xl border overflow-hidden"
        style={{
          backgroundColor: props.colors.card,
          borderColor: props.colors.border,
        }}
      >
        {props.children}
      </View>
    </View>
  );
}

/**
 * One line of a group: a label, an optional description, and the control on
 * the right. `first` drops the divider the row above would draw.
 */
export function SettingsRow(props: {
  colors: ApplicationTheme;
  title: string;
  description?: string;
  first?: boolean;
  onPress?: () => void;
  flush?: boolean;
  leading?: any;
  children?: any;
}) {
  const colors = props.colors;
  const body = (
    <View
      class="flex-row items-center"
      style={{
        gap: 16,
        paddingHorizontal: props.flush ? 0 : 16,
        paddingTop: 13,
        paddingBottom: 13,
        borderTopWidth: props.first ? 0 : 1,
        borderColor: colors.border,
      }}
    >
      {props.leading}
      <View class="min-w-0 flex-1">
        <Text
          style={{
            color: colors.foreground,
            fontSize: UI,
            fontWeight: 500,
            lineHeight: UI + 7,
          }}
        >
          {props.title}
        </Text>
        {props.description ? (
          <Text
            style={{
              color: colors.muted,
              fontSize: UI - 1,
              lineHeight: UI + 4,
              marginTop: 3,
            }}
          >
            {props.description}
          </Text>
        ) : null}
      </View>
      {props.children}
    </View>
  );
  if (!props.onPress) return body;
  return (
    <View
      onPress={props.onPress}
      role="button"
      accessibilityLabel={props.title}
      hoverStyle={{ backgroundColor: colors.raised }}
      style={{ cursor: "pointer", borderRadius: 10 }}
    >
      {body}
    </View>
  );
}

/** A switch in Atlas's 45×29 box (the host's own toggle inside). */
export function Toggle(props: {
  colors: ApplicationTheme;
  label: string;
  on: boolean;
  onPress: () => void;
  disabled?: boolean;
}) {
  return (
    <View class="shrink-0 items-center justify-center" style={{ width: 45, height: 29 }}>
      <Switch
        value={props.on}
        colors={props.colors}
        onChange={() => props.onPress()}
        accessibilityLabel={props.label}
      />
    </View>
  );
}
