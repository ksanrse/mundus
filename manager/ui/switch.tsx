import { View } from "nsh";
import type { ApplicationTheme } from "@makekosmos/imago-nsh";

export function Switch(props: {
  value: boolean;
  colors: ApplicationTheme;
  onChange: (value: boolean) => void;
  accessibilityLabel?: string;
}) {
  const SIDE = 2;
  const KNOB = 18;
  return (
    <View
      onPress={() => props.onChange(!props.value)}
      role="switch"
      accessibilityLabel={props.accessibilityLabel}
      accessibilityState={{ checked: props.value }}
      class="justify-center"
      style={{
        width: 44,
        height: 22,
        borderRadius: 11,
        backgroundColor: props.value
          ? props.colors.accent
          : (props.colors.input ?? props.colors.raised),
        boxShadow: !props.value
          ? [{ x: 0, y: 0, spread: 1, color: "#2f3543", inset: true }]
          : undefined,
        cursor: "pointer",
        transitionProperty: "background-color",
        transitionDuration: 110,
        transitionTimingFunction: "ease-out",
      }}
    >
      <View
        style={{
          position: "absolute",
          width: KNOB,
          height: KNOB,
          borderRadius: KNOB / 2,
          left: SIDE,
          top: SIDE,
          backgroundColor: "#ffffff",
          boxShadow: "0 1px 1.75px #00000038",
          transform: `translateX(${props.value ? 44 - KNOB - SIDE * 2 : 0}px)`,
          transitionProperty: "transform",
          transitionDuration: 110,
          transitionTimingFunction: "cubic-bezier(0.4, 0, 0.2, 1)",
        }}
      />
    </View>
  );
}
