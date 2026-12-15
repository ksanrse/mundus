import { Scroll, Text, View } from "nsh";
import { Icon, settingsMetrics as M } from "./nsh-ui";
import type { ApplicationTheme, IconName, NavGroup } from "./nsh-ui";
import type { ManagerState } from "./state";
import { BurgerButton } from "./windowMenu";
import { TITLEBAR_HEIGHT } from "./chrome";

/**
 * A colour moved toward black or white.
 *
 * The kit's tiles are gradient plates with a white sheen — the colour language
 * of a launcher. Mundus keeps one flat fill of that family for the update row,
 * a shade darker than the page, so the progress plate reads as a plate without
 * the gloss. NSH paints a gradient, so the fill is a single solid colour here.
 */
function shade(hex: string, amount: number, toward: "black" | "white" = "black"): string {
  const parse = (value: string) => {
    const clean = value.replace("#", "");
    return [0, 2, 4].map((index) => parseInt(clean.slice(index, index + 2), 16));
  };
  const from = parse(hex);
  const target = toward === "black" ? [0, 0, 0] : [255, 255, 255];
  const channel = (index: number) => {
    const value = Math.round(from[index] + (target[index] - from[index]) * amount);
    return Math.max(0, Math.min(255, value)).toString(16).padStart(2, "0");
  };
  return `#${[0, 1, 2].map(channel).join("")}`;
}

/** The sidebar's own rhythm: roomier than the kit's, which packs rows tight. */
const GAP = {
  padX: 12,
  rowPadX: 12,
  rowHeight: 36,
  logoRowHeight: 48,
  blockGap: 10,
  groupGap: 14,
  entryGap: 2,
  tileLabel: 10,
};

/** The glyph's column: a bare icon at the size Atlas draws in its sidebar. */
const GLYPH = 16;

/**
 * The film a sidebar button takes under the pointer — Atlas' own wash, not a
 * second colour invented here: a light film on a dark shell, a dark one on a
 * light shell. Eleven percent is enough for the row to answer the pointer
 * without a border or a shadow, which a flat list cannot afford.
 */
function hoverWash(colors: ApplicationTheme): string {
  const hex = colors.shell.replace("#", "");
  const [r, g, b] = [0, 2, 4].map((index) => parseInt(hex.slice(index, index + 2), 16));
  const dark = (0.299 * r + 0.587 * g + 0.114 * b) / 255 < 0.5;
  return dark ? "rgba(235,235,235,0.11)" : "rgba(26,26,26,0.06)";
}

/** The update row's fill: the page colour, a shade deeper. */
export function plateColor(colors: ApplicationTheme): string {
  return shade(colors.background, 0.22);
}

/**
 * The Mundus mark in a pill of its own — the running server's avatar. Graphite
 * under a white glyph, like everything else in the scheme: the brand keeps its
 * shape, not its cobalt.
 */
function MarkTile(props: { size?: number }) {
  const size = props.size ?? M.logoTileSize;
  return (
    <View
      class="items-center justify-center"
      style={{
        width: size,
        height: size,
        borderRadius: size / 2,
        backgroundImage: "linear-gradient(160deg, #3d4145 0%, #24272a 100%)",
        borderWidth: 1,
        borderColor: "rgba(255,255,255,0.22)",
      }}
    >
      <Icon name="mundus" size={Math.round(size * 0.56)} color="#eceeef" />
    </View>
  );
}

/**
 * One glyph, no plate: the row's meaning sits in the icon itself, the way the
 * sidebar of Atlas reads. A plate behind every row would put a second shape on
 * the column and make the labels look inset.
 */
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
 * The update control at the bottom of the sidebar — not a banner over the
 * page. An available version glows blue («Обновление», press to download); a
 * downloaded package glows green («Установить и перезапустить»). Nothing is
 * downloaded or installed without a press here. Up to date: no row at all.
 *
 * A plain function, not a component: the host patches one state object in
 * place, and a component boundary would keep the first state's button on
 * screen after the Engine moved the update along.
 */
function UpdateButton(props: {
  colors: ApplicationTheme;
  updates: ManagerState["updates"];
  onCommand: (name: string) => void;
}) {
  const { colors, updates } = props;
  const button = (
    background: string,
    ink: string,
    label: string,
    caption: string | null,
    onPress: () => void,
  ) => (
    <View
      onPress={onPress}
      role="button"
      accessibilityLabel={label}
      class="flex-row items-center rounded-[10px]"
      hoverStyle={{ opacity: 0.9 }}
      style={{
        marginTop: GAP.blockGap,
        gap: GAP.tileLabel,
        paddingLeft: GAP.rowPadX,
        paddingRight: GAP.rowPadX,
        paddingTop: 8,
        paddingBottom: 8,
        backgroundColor: background,
      }}
    >
      <Icon name="refresh" size={16} color={ink} />
      <View class="flex-1" style={{ gap: 1 }}>
        <Text style={{ fontSize: 13, fontWeight: "600", lineHeight: 16, color: ink }}>{label}</Text>
        {caption ? (
          <Text style={{ fontSize: 11, lineHeight: 14, color: ink }}>{caption}</Text>
        ) : null}
      </View>
    </View>
  );
  // While the package downloads the plate keeps the button's exact size and
  // simply fills up: the Engine reports `state: "downloading"`, and `percent`
  // may still be 0 on the first ticks — the row must not vanish or shrink
  // then, only the fill grows.
  if (updates.state === "downloading" || (updates.percent > 0 && updates.percent < 100)) {
    const percent = Math.max(0, Math.min(100, Math.round(updates.percent)));
    const fillWidth = (percent / 100) * (M.sidebarWidth - GAP.padX * 2);
    return (
      <View
        class="relative flex-row items-center overflow-hidden rounded-[10px]"
        style={{
          marginTop: GAP.blockGap,
          backgroundColor: plateColor(colors),
        }}
      >
        <View
          class="absolute"
          style={{
            left: 0,
            top: 0,
            bottom: 0,
            width: fillWidth,
            borderRadius: 10,
            backgroundColor: colors.accent,
          }}
        />
        <View
          class="flex-1 flex-row items-center"
          style={{
            gap: GAP.tileLabel,
            paddingLeft: GAP.rowPadX,
            paddingRight: GAP.rowPadX,
            paddingTop: 8,
            paddingBottom: 8,
          }}
        >
          <Icon name="refresh" size={16} color={colors.accent} />
          <View class="flex-1" style={{ gap: 1 }}>
            <Text
              style={{ fontSize: 13, fontWeight: "600", lineHeight: 16, color: colors.foreground }}
            >
              Загружается
            </Text>
            {updates.newVersion ? (
              <Text style={{ fontSize: 11, lineHeight: 14, color: colors.muted }}>
                {`Версия ${updates.newVersion}`}
              </Text>
            ) : null}
          </View>
          <Text style={{ fontSize: 13, fontWeight: "600", lineHeight: 16, color: colors.accent }}>
            {percent > 0 ? `${percent}%` : "…"}
          </Text>
        </View>
      </View>
    );
  }
  if (updates.canInstall || updates.state === "downloaded") {
    return button(
      colors.success,
      colors.background,
      "Установить и перезапустить",
      updates.newVersion ? `Версия ${updates.newVersion}` : null,
      () => props.onCommand("updates.install"),
    );
  }
  if (updates.state === "available" && updates.newVersion && !updates.deferred) {
    return button(
      colors.accent,
      colors.accentText,
      "Обновление",
      `Версия ${updates.newVersion}`,
      () => props.onCommand("updates.download"),
    );
  }
  return null;
}

/**
 * The sidebar. Its own column, so its first row clears the window's own
 * controls: macOS puts the traffic lights over the top-left corner, and a row
 * starting at the very top sits under them.
 */
export function Sidebar(props: {
  colors: ApplicationTheme;
  groups: NavGroup[];
  current: string;
  updates: ManagerState["updates"];
  /** Points the window's own controls need above the first row. */
  topInset: number;
  onNavigate: (route: string) => void;
  onCommand: (name: string) => void;
}) {
  return (
    <View
      class="h-full shrink-0 flex-col"
      style={{
        width: M.sidebarWidth,
        backgroundColor: props.colors.shell,
        paddingTop: props.topInset,
        paddingBottom: M.sidebarTop,
        paddingLeft: GAP.padX,
        paddingRight: GAP.padX,
      }}
    >
      {/* The burger where the traffic lights sit on macOS: a 24-point square
          at the bar's left end (16 in), in a 48-point row — Atlas's own
          chrome sizes. It opens the window's own menu at the App's root. */}
      <View
        class="flex-row items-center"
        style={{ height: TITLEBAR_HEIGHT, paddingLeft: 4 }}
      >
        <BurgerButton colors={props.colors} />
      </View>
      <Scroll scrollbar={false} class="min-h-0 flex-1">
        <View style={{ gap: GAP.groupGap }}>
          {props.groups.map((group, index) => (
            <View
              key={group.id}
              style={{
                gap: GAP.entryGap,
                marginBottom: index === 0 ? 0 : 0,
              }}
            >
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
      {/* A plain call, not a component: the host memoizes a child component's
          props, and the download progress would freeze on its first value. */}
      {UpdateButton({ colors: props.colors, updates: props.updates, onCommand: props.onCommand })}
    </View>
  );
}
