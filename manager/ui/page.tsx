import { Image, Scroll, Text, View } from "nsh";
import { CardRow as BaseCardRow, settingsMetrics as M, SkeletonCard } from "@/nsh-ui";
import type { ApplicationTheme } from "@/nsh-ui";
import {
  CARD_PADDING_X,
  PAGE_BODY_TOP,
  PAGE_GUTTER,
  SECTION_GAP,
  drawsCaptionButtons,
  headerHeight,
} from "@/chrome";
import { CaptionButtons } from "@/captionButtons";
import { dragBinding } from "@/host";
import { mixHex, rowDivider } from "@/kit";

const ARROW_LEFT_GLYPH =
  "data:image/svg+xml,%3Csvg%20xmlns%3D%22http%3A%2F%2Fwww.w3.org%2F2000%2Fsvg%22%20viewBox%3D%220%200%2024%2024%22%3E%3Cpath%20d%3D%22M14.5%2018L8.5%2012L14.5%206%22%20fill%3D%22none%22%20stroke%3D%22currentColor%22%20stroke-width%3D%222%22%20stroke-linecap%3D%22round%22%20stroke-linejoin%3D%22round%22%2F%3E%3C%2Fsvg%3E";
const ARROW_RIGHT_GLYPH =
  "data:image/svg+xml,%3Csvg%20xmlns%3D%22http%3A%2F%2Fwww.w3.org%2F2000%2Fsvg%22%20viewBox%3D%220%200%2024%2024%22%3E%3Cpath%20d%3D%22M9.5%206L15.5%2012L9.5%2018%22%20fill%3D%22none%22%20stroke%3D%22currentColor%22%20stroke-width%3D%222%22%20stroke-linecap%3D%22round%22%20stroke-linejoin%3D%22round%22%2F%3E%3C%2Fsvg%3E";

/**
 * A page's body while its data has not arrived: skeleton cards instead of the
 * empty states the page would otherwise show, so a read in flight never reads
 * as «nothing here». The page's own heading and controls stay outside this, so
 * its shape is the same before and after the answers land.
 */
export function Pending(props: {
  cold: boolean;
  colors: ApplicationTheme;
  rows?: number;
  avatar?: boolean;
  children: any;
}) {
  return (
    <>
      {props.cold ? (
        <SkeletonCard colors={props.colors} rows={props.rows ?? 3} avatar={props.avatar} />
      ) : (
        props.children
      )}
    </>
  );
}

/**
 * The sheet's top titlebar, modeled after Atlas's standalone Settings header:
 * a draggable band carrying the back/forward history pill and the active
 * section title. Stops short of the Windows caption buttons so presses there
 * never turn into a window drag.
 */
export function PageBar(props: {
  colors: ApplicationTheme;
  title: string;
  leftInset?: number;
  canBack: boolean;
  canForward: boolean;
  onBack: () => void;
  onForward: () => void;
  onCommand: (command: string) => void;
}) {
  const ink = (amount: number) => mixHex(props.colors.background, props.colors.foreground, amount);
  return (
    <View
      class="flex-row items-center"
      style={{
        height: headerHeight(),
        flexShrink: 0,
        paddingLeft: (props.leftInset ?? 0) + PAGE_GUTTER,
        // Windows and Linux end the row with the app's own caption buttons,
        // which take their own trailing inset; macOS keeps the page's gutter.
        paddingRight: drawsCaptionButtons() ? 0 : PAGE_GUTTER,
        gap: 12,
      }}
      {...dragBinding()}
    >
      <View
        desktop={{ windowDrag: false }}
        class="flex-row items-center"
        style={{
          height: 28,
          borderRadius: 999,
          backgroundColor: ink(0.06),
          borderWidth: 1,
          borderColor: props.colors.border,
          paddingHorizontal: 2,
        }}
      >
        <View
          role="button"
          accessibilityLabel="Назад"
          accessibilityState={{ disabled: !props.canBack }}
          onPress={props.canBack ? () => props.onBack() : undefined}
          class="items-center justify-center"
          hoverStyle={props.canBack ? { backgroundColor: ink(0.08) } : undefined}
          style={{
            width: 26,
            height: 24,
            borderRadius: 999,
            cursor: props.canBack ? "pointer" : "default",
            opacity: props.canBack ? 1 : 0.35,
          }}
        >
          <Image
            src={ARROW_LEFT_GLYPH}
            style={{ width: 13, height: 13, tintColor: props.colors.foreground }}
          />
        </View>
        <View style={{ width: 1, height: 14, backgroundColor: props.colors.border }} />
        <View
          role="button"
          accessibilityLabel="Вперёд"
          accessibilityState={{ disabled: !props.canForward }}
          onPress={props.canForward ? () => props.onForward() : undefined}
          class="items-center justify-center"
          hoverStyle={props.canForward ? { backgroundColor: ink(0.08) } : undefined}
          style={{
            width: 26,
            height: 24,
            borderRadius: 999,
            cursor: props.canForward ? "pointer" : "default",
            opacity: props.canForward ? 1 : 0.35,
          }}
        >
          <Image
            src={ARROW_RIGHT_GLYPH}
            style={{ width: 13, height: 13, tintColor: props.colors.foreground }}
          />
        </View>
      </View>
      <Text
        style={{
          color: props.colors.foreground,
          fontWeight: 600,
          fontSize: 14,
        }}
      >
        {props.title}
      </Text>
      <View class="flex-1" />
      {drawsCaptionButtons() ? (
        <CaptionButtons colors={props.colors} onCommand={props.onCommand} inline />
      ) : null}
    </View>
  );
}

/**
 * The right-hand page pane, separated from the sidebar by a single vertical
 * hairline divider (no floating rounded chrome frame).
 */
export function Sheet(props: { colors: ApplicationTheme; children: any }) {
  return (
    <View
      class="relative min-h-0 min-w-0 flex-1 flex-col"
      style={{
        borderLeftWidth: 1,
        borderColor: rowDivider(props.colors),
        backgroundColor: props.colors.shell,
        overflow: "hidden",
      }}
    >
      {props.children}
    </View>
  );
}

export function Page(props: {
  colors: ApplicationTheme;
  title?: string;
  hint?: string;
  actions?: any;
  footer?: any;
  /** Optional extra air above the first card. */
  top?: number;
  /** Optional horizontal gutter override (defaults to `PAGE_GUTTER`). */
  gutter?: number;
  children: any;
}) {
  const gutter = props.gutter ?? PAGE_GUTTER;
  return (
    <View class="min-h-0 flex-1 flex-col" style={{ backgroundColor: props.colors.shell }}>
      <Scroll
        scrollbar={false}
        class="min-h-0 flex-1"
        style={{ backgroundColor: props.colors.shell }}
      >
        <View
          class="w-full"
          style={{
            paddingLeft: gutter,
            paddingRight: gutter,
            paddingTop: props.top ?? PAGE_BODY_TOP,
            paddingBottom: M.pageBottom,
          }}
        >
          {props.actions ? (
            <View class="flex-row items-center justify-end" style={{ marginBottom: 14, gap: 12 }}>
              {props.actions}
            </View>
          ) : null}
          <View style={{ gap: SECTION_GAP }}>{props.children}</View>
        </View>
      </Scroll>
      {props.footer ? (
        <View
          style={{
            paddingLeft: gutter,
            paddingRight: gutter,
            paddingBottom: M.sidebarTop,
          }}
        >
          {props.footer}
        </View>
      ) : null}
    </View>
  );
}

/**
 * A section's heading: Atlas reads it a size over the page's body and a weight
 * heavier, so a page scans by its sections before it reads a row. The kit's own
 * `SectionLabel` is 13/500, and the vendored kit is not ours to re-format.
 */
export function SectionLabel(props: { children: string; colors: ApplicationTheme; right?: any }) {
  return (
    <View
      class="flex-row items-center justify-between"
      style={{ marginBottom: 12, paddingLeft: CARD_PADDING_X }}
    >
      <Text
        style={{ fontSize: 12, lineHeight: 19, fontWeight: "600", color: props.colors.foreground }}
      >
        {props.children}
      </Text>
      {props.right ?? null}
    </View>
  );
}

/** A card's fill and its Atlas radius, so every block on a page agrees. */
export function Card(props: { colors: ApplicationTheme; children?: any; padded?: boolean }) {
  return (
    <View
      class="rounded-xl overflow-hidden"
      style={{
        backgroundColor: props.colors.card,
        padding: props.padded ? 12 : 0,
      }}
    >
      {props.children}
    </View>
  );
}

/** `CardRow` from `nsh-ui` with the softer `rowDivider` between rows. */
export function CardRow(props: Parameters<typeof BaseCardRow>[0]) {
  return <BaseCardRow {...props} colors={{ ...props.colors, border: rowDivider(props.colors) }} />;
}
