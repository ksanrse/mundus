import { Scroll, Text, View } from "nsh";
import { settingsMetrics as M, SkeletonCard } from "./nsh-ui";
import type { ApplicationTheme } from "./nsh-ui";
import {
  CARD_GAP,
  CARD_PADDING_X,
  CARD_RADIUS,
  LABEL_GAP,
  PAGE_GUTTER,
  PAGE_TOP,
  SECTION_GAP,
  captionStrip,
  headerHeight,
} from "./chrome";
import { dragBinding } from "./host";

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
 * The band over the sheet: an empty row the window is dragged by, floating over
 * the sheet's top edge the way Atlas keeps its bar over a page without tabs.
 * Nothing of the pages lives here — no back and forward buttons, the sidebar
 * owns the route — and it stops where the caption buttons start, so a press on
 * one of them is never a titlebar press.
 */
export function PageBar() {
  return (
    <View
      class="absolute left-0 right-0 top-0 flex-row items-center"
      style={{
        height: headerHeight(),
        marginRight: captionStrip(),
      }}
      {...dragBinding()}
    />
  );
}

/**
 * The sheet the page lies on: rounded off from the sidebar and the window's
 * edges, with a hairline border, so the shell's tone shows in the gap around it.
 * Atlas's own shape, carried by every page of the Manager.
 */
export function Sheet(props: { colors: ApplicationTheme; children: any }) {
  return (
    <View
      class="relative min-h-0 min-w-0 flex-1"
      style={{
        marginLeft: CARD_GAP,
        marginTop: CARD_GAP,
        marginRight: CARD_GAP,
        marginBottom: CARD_GAP,
        borderRadius: CARD_RADIUS,
        borderWidth: 1,
        borderColor: props.colors.border,
        backgroundColor: props.colors.background,
        overflow: "hidden",
      }}
    >
      {props.children}
      {/* Keep the caption area opaque. The fade ends before the resting heading. */}
      <View
        class="absolute left-0 right-0 top-0"
        style={{
          height: PAGE_TOP,
          pointerEvents: "none",
          backgroundImage: `linear-gradient(180deg, ${props.colors.background} 0%, ${props.colors.background} 80%, ${props.colors.background}00 100%)`,
        }}
      />
    </View>
  );
}

export function Page(props: {
  colors: ApplicationTheme;
  title?: string;
  hint?: string;
  actions?: any;
  footer?: any;
  /** The air above the heading; a page under the window's own chrome asks for
   * more than `PAGE_TOP`, which is what the sheet's band already leaves. */
  top?: number;
  children: any;
}) {
  return (
    <View class="min-h-0 flex-1 flex-col" style={{ backgroundColor: props.colors.background }}>
      <Scroll
        scrollbar={false}
        class="min-h-0 flex-1"
        style={{ backgroundColor: props.colors.background }}
      >
        <View
          class="w-full"
          style={{
            paddingLeft: PAGE_GUTTER,
            paddingRight: PAGE_GUTTER,
            paddingTop: props.top ?? PAGE_TOP,
            paddingBottom: M.pageBottom,
          }}
        >
          <View class="flex-row items-center" style={{ marginBottom: LABEL_GAP * 2, gap: 12 }}>
            <View class="min-w-0 flex-col" style={{ gap: 4 }}>
              {props.title ? (
                <Text
                  style={{
                    fontSize: 24,
                    lineHeight: 30,
                    fontWeight: "700",
                    color: props.colors.foreground,
                  }}
                >
                  {props.title}
                </Text>
              ) : null}
              {props.hint ? (
                <Text
                  style={{
                    fontSize: 13,
                    lineHeight: 19,
                    color: props.colors.muted,
                  }}
                >
                  {props.hint}
                </Text>
              ) : null}
            </View>
            <View class="flex-1" />
            {props.actions ?? null}
          </View>
          <View style={{ gap: SECTION_GAP }}>{props.children}</View>
        </View>
      </Scroll>
      {props.footer ? (
        <View
          style={{
            paddingLeft: PAGE_GUTTER,
            paddingRight: PAGE_GUTTER,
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
      class="rounded-xl border overflow-hidden"
      style={{
        backgroundColor: props.colors.card,
        borderColor: props.colors.border,
        padding: props.padded ? 12 : 0,
      }}
    >
      {props.children}
    </View>
  );
}
