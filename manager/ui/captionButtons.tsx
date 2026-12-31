import { signal, View } from "nsh";
import type { WindowControl } from "nsh/desktop";
import { Icon } from "@/nsh-ui";
import type { ApplicationTheme, IconName } from "@/nsh-ui";
import { CAPTION_BUTTON_SIZE, CAPTION_INSET, captionButtonTop, captionStrip } from "@/chrome";
import { hoverWash } from "@/kit";

type Caption = {
  control: WindowControl;
  command: string;
  glyph: IconName;
  label: string;
};

const CAPTIONS: Caption[] = [
  { control: "minimize", command: "window.minimize", glyph: "windowMin", label: "Свернуть окно" },
  { control: "maximize", command: "window.zoom", glyph: "windowMax", label: "Развернуть окно" },
  { control: "close", command: "window.close", glyph: "windowClose", label: "Закрыть окно" },
];

/**
 * The window's own caption buttons for Windows and Linux, drawn where the
 * system's are hidden (`titleBar.controls: "app"`). With `onCommand` a press
 * goes through the app's window commands (the Manager's close hides the window
 * instead of quitting); without it the view is the system's `windowControl`,
 * which keeps Windows 11's snap layouts over the maximize button.
 */
export function CaptionButtons(props: {
  colors: ApplicationTheme;
  onCommand?: (command: string) => void;
  /** In flow, for a bar that already stops short of the window's edge. */
  inline?: boolean;
}) {
  const closeHovered = signal(false);
  const wash = hoverWash(props.colors);
  return (
    <View
      class={props.inline ? "flex-row items-center" : "absolute flex-row"}
      desktop={{ windowDrag: false }}
      style={
        props.inline
          ? { height: CAPTION_BUTTON_SIZE, paddingRight: CAPTION_INSET }
          : {
              position: "absolute",
              zIndex: 40,
              top: captionButtonTop(),
              right: 0,
              width: captionStrip(),
              height: CAPTION_BUTTON_SIZE,
              paddingRight: CAPTION_INSET,
              pointerEvents: "box-none",
            }
      }
    >
      {CAPTIONS.map((item) => {
        const close = item.control === "close";
        const onCommand = props.onCommand;
        return (
          <View
            onPress={onCommand ? () => onCommand(item.command) : undefined}
            onMouseEnter={close ? () => closeHovered.set(true) : undefined}
            onMouseLeave={close ? () => closeHovered.set(false) : undefined}
            role="button"
            accessibilityLabel={item.label}
            class="items-center justify-center"
            desktop={
              onCommand ? { windowDrag: false } : { windowDrag: false, windowControl: item.control }
            }
            hoverStyle={{ backgroundColor: close ? "#e81123" : wash }}
            style={{
              width: CAPTION_BUTTON_SIZE,
              height: CAPTION_BUTTON_SIZE,
              borderRadius: 6,
              cursor: "pointer",
            }}
          >
            <Icon
              name={item.glyph}
              size={14}
              color={close && closeHovered() ? "#ffffff" : props.colors.muted}
            />
          </View>
        );
      })}
    </View>
  );
}
