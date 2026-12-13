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
