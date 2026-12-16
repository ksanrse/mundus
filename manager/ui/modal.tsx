import { Text, View } from "nsh";
import { Button } from "./kit";
import type { ApplicationTheme } from "./nsh-ui";

/**
 * The one modal shell of the Manager, at Atlas's Dialog: a dimmed page, a
 * 440-point card rounded-xl with a 14-point title. The backdrop is the card's
 * sibling, not its ancestor — a press inside the card must not close it.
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
          <View class="mt-4 flex-row items-center justify-end" style={{ gap: 12 }}>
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
  return <Button colors={props.colors} label={props.label ?? "Отмена"} onPress={props.onPress} />;
}

export function Confirm(props: {
  colors: ApplicationTheme;
  onPress: () => void;
  label: string;
  tone?: "accent" | "danger";
}) {
  return (
    <Button
      colors={props.colors}
      primary
      selected={props.tone !== "danger"}
      label={props.label}
      onPress={props.onPress}
      textColor={props.tone === "danger" ? props.colors.danger : undefined}
      style={props.tone === "danger" ? { borderColor: props.colors.danger } : undefined}
    />
  );
}
