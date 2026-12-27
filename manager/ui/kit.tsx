import { Text, View } from "nsh";
import type { ApplicationTheme } from "@/nsh-ui";

/**
 * The controls every page draws the same way, at Atlas's own numbers: a
 * button is a bordered 13-point box, a group is a rounded-xl card of 13/500
 * rows with 16-point side padding, a section title is 12/600, a switch sits in
 * a 45×29 box. Copied from Atlas's `kit.tsx` / `settings.tsx` so the two
 * apps read as one; the palette stays the Manager's own.
 */

/** The interface's body size; Atlas reads it from a signal, we keep one. */
const UI = 13;

/** Linearly mixes `tint` into `base` by `amount` (0..1) — Atlas's `mixHex`. */
export function mixHex(base: string, tint: string, amount: number): string {
  const parse = (hex: string) => {
    const clean = hex.replace("#", "");
    return [0, 2, 4].map((index) => Number.parseInt(clean.slice(index, index + 2), 16));
  };
  const from = parse(base);
  const to = parse(tint);
  if (from.some(Number.isNaN) || to.some(Number.isNaN)) return base;
  const ch = (i: number) =>
    Math.max(0, Math.min(255, Math.round(from[i] + (to[i] - from[i]) * amount)))
      .toString(16)
      .padStart(2, "0");
  return `#${ch(0)}${ch(1)}${ch(2)}`;
}

/** Whether the palette paints on a dark background, for the hover wash. */
export function darkColors(colors: ApplicationTheme): boolean {
  const n = Number.parseInt(colors.background.replace("#", ""), 16);
  if (Number.isNaN(n)) return true;
  const y = (((n >> 16) & 255) * 299 + ((n >> 8) & 255) * 587 + (n & 255) * 114) / 1000;
  return y < 128;
}

/** Atlas's subtle hover film over a row or dropdown option. */
export function hoverWash(colors: ApplicationTheme): string {
  return darkColors(colors) ? "rgba(235,235,235,0.11)" : "rgba(26,26,26,0.06)";
}

/** Subtle hairline divider between rows inside a card, softer than `colors.border`. */
export function rowDivider(colors: ApplicationTheme): string {
  return mixHex(colors.card, colors.border, 0.35);
}

/** A pressable label: a bordered box, or a compact pill when `compact` is set. */
export function Button(props: {
  label: string;
  colors: ApplicationTheme;
  onPress: () => void;
  selected?: boolean;
  disabled?: boolean;
  compact?: boolean;
  primary?: boolean;
  textColor?: string;
  className?: string;
  hoverStyle?: Record<string, unknown>;
  style?: Record<string, unknown>;
}) {
  const pillFill = () =>
    props.selected ? props.colors.accent : mixHex(props.colors.card, props.colors.foreground, 0.08);
  const pillHover = () =>
    props.selected
      ? { opacity: 0.9 }
      : { backgroundColor: mixHex(props.colors.card, props.colors.foreground, 0.14) };
  return (
    <View
      onPress={props.disabled ? undefined : props.onPress}
      hoverStyle={
        props.disabled ? undefined : (props.hoverStyle ?? (props.compact ? pillHover() : undefined))
      }
      role="button"
      accessibilityLabel={props.primary ? props.label : undefined}
      accessibilityState={{
        selected: !!props.selected,
        disabled: !!props.disabled,
      }}
      class={
        props.compact
          ? `items-center justify-center rounded-full ${props.className ?? ""}`
          : `rounded-md border px-3 py-2 ${props.className ?? ""}`
      }
      style={
        props.compact
          ? {
              height: 28,
              paddingHorizontal: 13,
              backgroundColor: pillFill(),
              cursor: props.disabled ? "default" : "pointer",
              opacity: props.disabled ? 0.5 : 1,
              ...props.style,
            }
          : {
              backgroundColor: props.selected ? props.colors.card : props.colors.background,
              borderColor: props.selected ? props.colors.accent : props.colors.border,
              opacity: props.disabled ? 0.5 : 1,
              ...props.style,
            }
      }
    >
      <Text
        style={{
          fontSize: UI,
          fontWeight: props.primary ? 600 : props.compact ? 500 : 400,
          color:
            props.textColor ??
            (props.compact
              ? props.selected
                ? props.colors.accentText
                : props.colors.foreground
              : props.selected
                ? props.colors.foreground
                : props.colors.muted),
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
  overflowVisible?: boolean;
  children: any;
}) {
  return (
    <View
      style={{
        marginBottom: 22,
        position: props.overflowVisible ? "relative" : undefined,
        zIndex: props.overflowVisible ? 20 : undefined,
      }}
    >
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
        class={props.overflowVisible ? "rounded-xl" : "rounded-xl overflow-hidden"}
        style={{
          backgroundColor: props.colors.card,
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
        borderColor: rowDivider(colors),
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
      hoverStyle={{ backgroundColor: hoverWash(colors) }}
      style={{ cursor: "pointer", borderRadius: 10 }}
    >
      {body}
    </View>
  );
}

// Atlas's toggle geometry (`atlas/src/nsh_bridge/toggle_widget.rs`): a 44.8×28.8
// pill with a 20.8 track, 1.6 inset, and an elongated 24×17.6 thumb travelling
// smoothly over 220 ms.
const TOGGLE_WIDTH = 44.8;
const TOGGLE_HEIGHT = 28.8;
const TOGGLE_TRACK = 20.8;
const TOGGLE_INSET = 1.6;
const TOGGLE_THUMB = 24.0;
const TOGGLE_THUMB_HEIGHT = TOGGLE_TRACK - 2 * TOGGLE_INSET;
const TOGGLE_TRAVEL = TOGGLE_WIDTH - TOGGLE_THUMB - 2 * TOGGLE_INSET;

/** Atlas's settings switch: same pill geometry, palette-mixed tints, and ease-out travel. */
export function Toggle(props: {
  colors: ApplicationTheme;
  label: string;
  on: boolean;
  onPress: () => void;
  disabled?: boolean;
}) {
  const colors = props.colors;
  const dark = darkColors(colors);
  const surface = colors.card;
  const trackOn = dark
    ? mixHex(colors.accent, "#000000", 0.14)
    : mixHex(colors.accent, "#ffffff", 0.1);
  const trackOff = mixHex(surface, colors.foreground, dark ? 0.18 : 0.1);
  const borderOn = mixHex(trackOn, "#ffffff", 0.12);
  const borderOff = mixHex(trackOff, colors.foreground, 0.08);
  const thumb = mixHex(surface, "#ffffff", dark ? 0.96 : 1.0);
  const thumbBorder = mixHex(thumb, "#000000", dark ? 0.1 : 0.08);

  return (
    <View
      onPress={props.disabled ? undefined : () => props.onPress()}
      role="switch"
      accessibilityLabel={props.label}
      accessibilityState={{ checked: props.on, disabled: !!props.disabled }}
      class="shrink-0"
      style={{
        position: "relative",
        width: TOGGLE_WIDTH,
        height: TOGGLE_HEIGHT,
        cursor: props.disabled ? "default" : "pointer",
        opacity: props.disabled ? 0.5 : 1,
      }}
    >
      <View
        style={{
          position: "absolute",
          top: (TOGGLE_HEIGHT - TOGGLE_TRACK) / 2,
          left: 0,
          width: TOGGLE_WIDTH,
          height: TOGGLE_TRACK,
          borderRadius: 9999,
          backgroundColor: props.on ? trackOn : trackOff,
          borderWidth: 1,
          borderColor: props.on ? borderOn : borderOff,
          transitionProperty: "background-color",
          transitionDuration: 220,
          transitionTimingFunction: "ease-out",
        }}
      />
      <View
        style={{
          position: "absolute",
          top: (TOGGLE_HEIGHT - TOGGLE_THUMB_HEIGHT) / 2,
          left: TOGGLE_INSET,
          width: TOGGLE_THUMB,
          height: TOGGLE_THUMB_HEIGHT,
          borderRadius: 9999,
          backgroundColor: thumb,
          borderWidth: 1,
          borderColor: thumbBorder,
          transform: `translateX(${props.on ? TOGGLE_TRAVEL : 0}px)`,
          transitionProperty: "transform",
          transitionDuration: 220,
          transitionTimingFunction: "cubic-bezier(0.22, 1, 0.36, 1)",
        }}
      />
    </View>
  );
}

/** Thin rounded progress track (Longbridge Nex style), sized with Taffy flexGrow. */
export function ProgressBar(props: {
  colors: ApplicationTheme;
  percent: number;
  height?: number;
  style?: Record<string, unknown>;
}) {
  const height = props.height ?? 4;
  const clamped = Math.max(0, Math.min(100, props.percent));
  const track = mixHex(props.colors.card, props.colors.foreground, 0.12);
  return (
    <View
      role="progressbar"
      class="w-full flex-row overflow-hidden rounded-full"
      style={{
        height,
        backgroundColor: track,
        ...props.style,
      }}
    >
      {clamped > 0 ? (
        <View
          style={{
            flexGrow: clamped,
            height,
            borderRadius: 9999,
            backgroundColor: props.colors.accent,
          }}
        />
      ) : null}
      {clamped < 100 ? <View style={{ flexGrow: 100 - clamped, height }} /> : null}
    </View>
  );
}
