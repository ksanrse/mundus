import { Scroll, Text, View } from "nsh";
import { Icon, settingsMetrics as M } from "@/nsh-ui";
import type { ApplicationTheme, IconName, NavGroup } from "@/nsh-ui";
import { TITLEBAR_HEIGHT, drawsWindowMenu } from "@/chrome";
import { MundusServerBadge } from "@/appIconPicker";

/** The sidebar's own rhythm: roomier than the kit's, which packs rows tight. */
const GAP = {
  padX: 12,
  rowPadX: 12,
  rowHeight: 36,
  logoRowHeight: 48,
  groupGap: 14,
  entryGap: 2,
  tileLabel: 10,
};

/** The glyph's column: a bare icon at the size Atlas draws in its sidebar. */
const GLYPH = 16;

/**
 * The film a sidebar button takes under the pointer — Atlas' own wash, not a
 * second colour invented here: a light film on a dark shell, a dark one on a
 * light shell.
 */
function hoverWash(colors: ApplicationTheme): string {
  const hex = colors.shell.replace("#", "");
  const [r, g, b] = [0, 2, 4].map((index) => parseInt(hex.slice(index, index + 2), 16));
  const dark = (0.299 * r + 0.587 * g + 0.114 * b) / 255 < 0.5;
  return dark ? "rgba(235,235,235,0.11)" : "rgba(26,26,26,0.06)";
}

/**
 * The Mundus mark in a pill of its own — the running server's avatar. Graphite
 * under a white glyph, like everything else in the scheme: the brand keeps its
 * shape, not its cobalt.
 */
function MarkTile(props: { size?: number }) {
  return <MundusServerBadge size={props.size ?? M.logoTileSize} />;
}

/** One glyph, no plate: the row's meaning sits in the icon itself, like Atlas. */
function SidebarGlyph(props: { icon: IconName; colors: ApplicationTheme }) {
  return (
    <View class="items-center justify-center" style={{ width: GLYPH, height: GLYPH }}>
      <Icon name={props.icon} size={GLYPH} color={props.colors.foreground} />
    </View>
  );
}

function SidebarRow(props: {
  label: string;
  icon: IconName;
  /** A second line under the label: the server says whether it runs. */
  caption?: string;
  logo?: boolean;
  selected: boolean;
  colors: ApplicationTheme;
  onPress: () => void;
}) {
  return (
    <View
      onPress={props.onPress}
      role="button"
      accessibilityLabel={props.label}
      accessibilityState={{ selected: props.selected }}
      hoverStyle={{ backgroundColor: hoverWash(props.colors) }}
      class="flex-row items-center rounded-[10px]"
      style={{
        height: props.caption ? GAP.logoRowHeight : GAP.rowHeight,
        gap: GAP.tileLabel,
        paddingLeft: GAP.rowPadX,
        paddingRight: GAP.rowPadX,
        backgroundColor: props.selected ? props.colors.raised : "transparent",
        cursor: "pointer",
      }}
    >
      {props.logo ? <MarkTile /> : <SidebarGlyph icon={props.icon} colors={props.colors} />}
      <View class="flex-1" style={{ gap: 2 }}>
        <Text
          style={{
            fontSize: 14,
            fontWeight: "500",
            lineHeight: 20,
            color: props.colors.foreground,
          }}
        >
          {props.label}
        </Text>
        {props.caption ? (
          <Text
            style={{
              fontSize: 12,
              lineHeight: 16,
              fontWeight: "500",
              color: props.colors.muted,
            }}
          >
            {props.caption}
          </Text>
        ) : null}
      </View>
    </View>
  );
}

/**
 * The sidebar. On macOS `topInset` already clears the traffic lights; only
 * platforms that draw an in-window burger menu reserve an extra titlebar band.
 */
export function Sidebar(props: {
  colors: ApplicationTheme;
  groups: NavGroup[];
  current: string;
  /** Points the window's own controls need above the first row. */
  topInset: number;
  onNavigate: (route: string) => void;
}) {
  return (
    <View
      class="h-full shrink-0 flex-col"
      style={{
        width: M.sidebarWidth,
        backgroundColor: props.colors.background,
        paddingTop: props.topInset,
        paddingBottom: M.sidebarTop,
        paddingLeft: GAP.padX,
        paddingRight: GAP.padX,
      }}
    >
      {drawsWindowMenu() ? (
        <View class="flex-row items-center" style={{ height: TITLEBAR_HEIGHT }} />
      ) : null}
      <Scroll scrollbar={false} class="min-h-0 flex-1">
        <View style={{ gap: GAP.groupGap }}>
          {props.groups.map((group) => (
            <View key={group.id} style={{ gap: GAP.entryGap }}>
              {group.entries.map((entry) => (
                <SidebarRow
                  key={entry.route}
                  label={entry.label}
                  icon={entry.icon}
                  caption={entry.caption}
                  logo={entry.route === "server"}
                  selected={props.current === entry.route}
                  colors={props.colors}
                  onPress={() => props.onNavigate(entry.route)}
                />
              ))}
            </View>
          ))}
        </View>
      </Scroll>
    </View>
  );
}
