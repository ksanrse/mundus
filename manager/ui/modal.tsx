import { Text, View, keymap } from "nsh";
import { Button, mixHex } from "@/kit";
import type { ApplicationTheme } from "@/nsh-ui";

/**
 * The one modal shell of the Manager, at Atlas's Dialog: a dimmed page, a
 * 440-point card rounded-xl with a 14-point title. The backdrop is the card's
 * sibling, not its ancestor — a press inside the card must not close it.
 * Binds Escape with `overFocused` so Escape dismisses even from a focused input.
 */
export function Modal(props: {
  title: string;
  colors: ApplicationTheme;
  onDismiss: () => void;
  children: any;
  footer?: any;
  width?: number;
  /** A control at the title's right end — a link out of the app, say. */
  titleRight?: any;
}) {
  keymap.bind("escape", () => props.onDismiss(), { when: "always", overFocused: true });
  return (
    <View class="absolute inset-0 items-center justify-center bg-[#00000080] px-4">
      <View
        onPress={props.onDismiss}
        accessibilityLabel="Закрыть окно"
        role="button"
        class="absolute inset-0"
      />
      <View
        class="z-10 w-full rounded-xl border p-4"
        style={{
          maxWidth: props.width ?? 440,
          borderColor: props.colors.border,
          backgroundColor: props.colors.card,
        }}
      >
        <View class="mb-3 flex-row items-center">
          <Text class="flex-1 text-[14px]" style={{ color: props.colors.foreground }}>
            {props.title}
          </Text>
          {props.titleRight ?? null}
        </View>
        <View style={{ gap: 10 }}>{props.children}</View>
        {props.footer ? (
          <View class="mt-4 flex-row items-center justify-end" style={{ gap: 8 }}>
            {props.footer}
          </View>
        ) : null}
      </View>
    </View>
  );
}

/** A footer button with no box of its own, as Atlas's `ModalGhost`. */
export function ModalGhost(props: {
  label: string;
  colors: ApplicationTheme;
  onPress: () => void;
  className?: string;
}) {
  return (
    <Button
      label={props.label}
      colors={props.colors}
      onPress={props.onPress}
      className={`border-0 px-0 py-0 ${props.className ?? ""}`}
      style={{ backgroundColor: "transparent", borderColor: "transparent" }}
    />
  );
}

/** The footer's affirmative, as Atlas's `ModalPrimary`. */
export function ModalPrimary(props: {
  label: string;
  colors: ApplicationTheme;
  onPress: () => void;
  className?: string;
}) {
  return (
    <Button
      label={props.label}
      colors={props.colors}
      onPress={props.onPress}
      selected
      primary
      className={`h-9 items-center justify-center px-3 py-0 ${props.className ?? ""}`}
      style={{ backgroundColor: props.colors.accent, borderColor: "transparent" }}
      textColor={props.colors.background}
    />
  );
}

/** A sentence in a modal: the question the user is answering. */
export function note(colors: ApplicationTheme, text: string) {
  return (
    <Text class="text-[12px] leading-[18px]" style={{ color: colors.muted }}>
      {text}
    </Text>
  );
}

export function Cancel(props: { colors: ApplicationTheme; onPress: () => void; label?: string }) {
  const bg = mixHex(props.colors.card, props.colors.foreground, 0.08);
  const hover = mixHex(props.colors.card, props.colors.foreground, 0.14);
  return (
    <Button
      compact
      colors={props.colors}
      label={props.label ?? "Отмена"}
      style={{ backgroundColor: bg }}
      hoverStyle={{ backgroundColor: hover }}
      onPress={props.onPress}
    />
  );
}

export function Confirm(props: {
  colors: ApplicationTheme;
  onPress: () => void;
  label: string;
  tone?: "accent" | "danger";
}) {
  if (props.tone === "danger") {
    const bg = mixHex(props.colors.card, props.colors.danger, 0.2);
    const hover = mixHex(props.colors.card, props.colors.danger, 0.3);
    const ink = mixHex(props.colors.danger, "#ffffff", 0.36);
    return (
      <Button
        compact
        colors={props.colors}
        label={props.label}
        textColor={ink}
        style={{ backgroundColor: bg }}
        hoverStyle={{ backgroundColor: hover }}
        onPress={props.onPress}
      />
    );
  }
  return (
    <Button
      compact
      colors={props.colors}
      primary
      selected
      label={props.label}
      onPress={props.onPress}
    />
  );
}
