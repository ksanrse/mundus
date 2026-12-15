// The burger at the sidebar's top-left — where the traffic lights sit on macOS —
// opens the window's own menu, drawn in the app like Atlas's burger
// (`ui/chrome.tsx`'s `WindowMenuRows`): a header, hairlines and items, the same
// system commands the macOS menu binds (`manager/src/menu.rs`).
import { Image, signal, Text, View } from "nsh";
import type { ApplicationTheme } from "./nsh-ui";
import type { Command } from "./commands";
import { sidebarTopInset } from "./chrome";

// Atlas's own chrome sizes (`ui/chrome.tsx`): the burger is a 24-point square
// of radius 6 at the bar's left end (16 in), the glyph 14, and the menu hangs 4
// points under it, 164 wide, rounded 8, padded 4, with 28-point rows.
const TOGGLE_SIZE = 24;
const CONTROL_RADIUS = 6;
const CLUSTER_START = 16;
const MENU_OFFSET = 4;
/** The glyph's box, the caption buttons' own (`manager/src/chrome.rs`). */
const GLYPH = 14;

/** Whether the burger's menu is open. The App draws the menu while this is true,
 * at its own root — nsh re-runs only the JSX that reads a signal where it
 * stands, so a conditional inside a child component would never re-run. */
export const burgerOpen = signal(false);

type MenuItem =
  | { type: "header"; label: string }
  | { type: "separator" }
  | { type: "item"; label: string; action: string };

/** The system commands of the window, as the macOS menu names them. */
const ITEMS: MenuItem[] = [
  { type: "header", label: "Mundus" },
  { type: "item", label: "Свернуть", action: "window.minimize" },
  { type: "item", label: "Закрыть окно", action: "window.close" },
  { type: "separator" },
  { type: "item", label: "Завершить Mundus", action: "app.quit" },
];

/** The film a menu row takes under the pointer — the sidebar's own wash. */
function hoverWash(colors: ApplicationTheme): string {
  const hex = colors.shell.replace("#", "");
  const [r, g, b] = [0, 2, 4].map((index) => parseInt(hex.slice(index, index + 2), 16));
  const dark = (0.299 * r + 0.587 * g + 0.114 * b) / 255 < 0.5;
  return dark ? "rgba(235,235,235,0.11)" : "rgba(26,26,26,0.06)";
}

/** The burger button itself. Its glyph is Atlas's own (`ui/icons.ts`'s `menu`:
 * three round-capped bars in a 24-point box), drawn at the chrome's 14 like
 * every other control — three Views at that width read a size heavier. */
const BURGER_GLYPH =
  "data:image/svg+xml,%3Csvg%20xmlns%3D%22http%3A%2F%2Fwww.w3.org%2F2000%2Fsvg%22%20viewBox%3D%220%200%2024%2024%22%3E%3Cpath%20d%3D%22M4%207h16M4%2012h16M4%2017h16%22%20fill%3D%22none%22%20stroke%3D%22currentColor%22%20stroke-width%3D%222%22%20stroke-linecap%3D%22round%22%2F%3E%3C%2Fsvg%3E";

export function BurgerButton(props: { colors: ApplicationTheme }) {
  return (
    <View
      role="button"
      accessibilityLabel="Меню"
      onPress={() => burgerOpen.set(!burgerOpen())}
      class="items-center justify-center"
      hoverStyle={{ backgroundColor: hoverWash(props.colors) }}
      style={{
        width: TOGGLE_SIZE,
        height: TOGGLE_SIZE,
        borderRadius: CONTROL_RADIUS,
        cursor: "pointer",
      }}
    >
      <Image
        src={BURGER_GLYPH}
        style={{ width: GLYPH, height: GLYPH, tintColor: props.colors.muted }}
      />
    </View>
  );
}

/**
 * The way back beside the burger: the store has no sidebar to walk out of, so
 * the window's own chrome carries the press that returns to the page the
 * store was opened from. The glyph is the kit's chevron with its points
 * mirrored (the set has no left one) — a mirrored `transform` on the image is
 * not applied, so the left arrow is drawn as its own path.
 */
const BACK_GLYPH =
  "data:image/svg+xml,%3Csvg%20xmlns%3D%22http%3A%2F%2Fwww.w3.org%2F2000%2Fsvg%22%20viewBox%3D%220%200%2024%2024%22%3E%3Cpath%20d%3D%22M14.5%2018L8.5%2012L14.5%206%22%20fill%3D%22none%22%20stroke%3D%22currentColor%22%20stroke-width%3D%222%22%20stroke-linecap%3D%22round%22%20stroke-linejoin%3D%22round%22%2F%3E%3C%2Fsvg%3E";

export function BackButton(props: { colors: ApplicationTheme; onPress: () => void }) {
  return (
    <View
      role="button"
      accessibilityLabel="Назад"
      onPress={props.onPress}
      class="items-center justify-center"
      hoverStyle={{ backgroundColor: hoverWash(props.colors) }}
      style={{
        width: TOGGLE_SIZE,
        height: TOGGLE_SIZE,
        borderRadius: CONTROL_RADIUS,
        cursor: "pointer",
      }}
    >
      <Image
        src={BACK_GLYPH}
        style={{ width: GLYPH, height: GLYPH, tintColor: props.colors.muted }}
      />
    </View>
  );
}

/**
 * The burger's drop-down, drawn at the App's root under the button. The backdrop
 * closes it; an item runs its command and closes.
 */
export function WindowMenu(props: { colors: ApplicationTheme; onCommand: Command }) {
  const colors = props.colors;
  const wash = hoverWash(colors);
  return (
    <View class="absolute inset-0" style={{ zIndex: 40 }}>
      <View
        class="absolute inset-0"
        accessibilityLabel="Закрыть меню"
        role="button"
        onPress={() => burgerOpen.set(false)}
      />
      <View
        class="absolute flex-col"
        style={{
          top: sidebarTopInset() + CLUSTER_START + TOGGLE_SIZE + MENU_OFFSET,
          left: CLUSTER_START,
          width: 164,
          borderRadius: 8,
          borderWidth: 1,
          borderColor: colors.border,
          backgroundColor: colors.card,
          padding: 4,
          boxShadow: "0 5px 14px rgba(0,0,0,0.42)",
        }}
      >
        {ITEMS.map((item, index) =>
          item.type === "header" ? (
            <Text
              key={index}
              class="px-2 pb-1 pt-1 text-[11px] font-medium"
              style={{ color: colors.muted }}
            >
              {item.label}
            </Text>
          ) : item.type === "separator" ? (
            <View
              key={index}
              class="mx-1 my-1"
              style={{ height: 1, backgroundColor: colors.border }}
            />
          ) : (
            <View
              key={index}
              onPress={() => {
                burgerOpen.set(false);
                props.onCommand(item.action);
              }}
              role="menuitem"
              accessibilityLabel={item.label}
              class="flex-row items-center rounded-md px-2"
              hoverStyle={{ backgroundColor: wash }}
              style={{ height: 28, cursor: "pointer", gap: 8 }}
            >
              <Text class="flex-1" style={{ color: colors.foreground, fontSize: 13 }}>
                {item.label}
              </Text>
            </View>
          ),
        )}
      </View>
    </View>
  );
}
