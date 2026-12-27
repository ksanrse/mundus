import { Image, Text, View } from "nsh";
import type { ApplicationTheme } from "@/nsh-ui";
import { SettingsSection, mixHex, rowDivider } from "@/kit";
import type { AppIconVariant } from "@/state";

export function appIconFromStored(value: string | null | undefined): AppIconVariant {
  if (value === "light" || value === "dark" || value === "color") return value;
  return "dynamic";
}

const MUNDUS_GLYPH_PATH =
  "M848.85895 312.15771C833.823 246.3922 789.67505 200.34573 750.2724 209.29922C719.13416 216.38741 414.19922 453.55243 336.24701 504.18228C403.00226 439.42935 679.25177 166.39703 693.11469 137.61795C710.65662 101.21774 675.57306 47.923195 614.73621 18.664467C553.89935 -10.594261 490.39661 -4.8384075 472.80139 31.615091C458.93848 60.394169 320.19763 399.6716 311.18674 492.19101C302.17584 399.6716 394.95541 60.447464 381.0925 31.615091C363.5506 -4.8384075 299.99451 -10.594261 239.15767 18.664467C178.32083 47.923195 143.23724 101.21774 160.77916 137.61795C174.64207 166.39703 219.37186 439.48267 286.12711 504.18228C208.12158 453.55243 134.75906 216.38741 103.62083 209.29922C64.164856 200.29243 20.016878 246.3389 5.0342722 312.15771C-10.001652 377.92322 9.7798576 438.57248 49.235832 447.57925C80.374062 454.66742 187.75366 543.08728 279.99533 531.3092C191.75259 560.6745 94.663284 517.02222 69.656731 536.95441C38.038635 562.16272 46.516647 625.37006 88.638565 678.13171C130.70715 730.89337 190.47778 753.22388 222.09589 728.01556C247.10245 708.08337 249.01703 632.46222 297.32394 553C265.2793 640.29651 304.74017 735.79651 304.74017 767.77325C304.74017 808.22388 359.44498 841 427 841C494.55502 841 549.2605 808.22388 549.2605 767.77325C549.2605 735.84979 357.2009 640.29651 325.15625 553C373.46317 632.46222 606.89819 708.08337 631.90472 728.01556C663.52283 753.22388 723.29346 730.89337 765.36206 678.13171C807.43066 625.37006 815.96136 562.16272 784.34326 536.95441C759.33673 517.02222 430.72763 560.6745 342.48489 531.3092C434.72656 543.08728 773.57263 454.66742 804.76416 447.57925C844.22015 438.57248 864.00165 377.97653 848.9657 312.15771L848.85895 312.15771Z";

function gradientGlyphUri(top: string, mid: string, bottom: string): string {
  const svg = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 854 841" fill="none"><defs><linearGradient id="g" x1="0%" y1="0%" x2="0%" y2="100%"><stop offset="0%" stop-color="${top}"/><stop offset="48%" stop-color="${mid}"/><stop offset="100%" stop-color="${bottom}"/></linearGradient></defs><path d="${MUNDUS_GLYPH_PATH}" fill="url(#g)" fill-rule="nonzero"/></svg>`;
  return `data:image/svg+xml,${encodeURIComponent(svg)}`;
}

type MiniStyle = {
  bg: string;
  border: string;
  uri: string;
};

const MINI_STYLES: Record<"light" | "dark" | "tinted" | "color", MiniStyle> = {
  light: {
    bg: "linear-gradient(180deg, #ffffff 0%, #f5f6f8 55%, #e8eaee 100%)",
    border: "rgba(0,0,0,0.12)",
    uri: gradientGlyphUri("#ff2d1a", "#ff6d00", "#ffd000"),
  },
  dark: {
    bg: "linear-gradient(180deg, #2e2f33 0%, #1c1d20 52%, #111214 100%)",
    border: "rgba(255,255,255,0.20)",
    uri: gradientGlyphUri("#ff2d1a", "#ff6d00", "#ffd000"),
  },
  tinted: {
    bg: "linear-gradient(180deg, rgba(160,190,224,0.38) 0%, rgba(74,104,142,0.48) 100%)",
    border: "rgba(255,255,255,0.28)",
    uri: gradientGlyphUri("#ffffff", "#e2effc", "#b8d4f4"),
  },
  color: {
    bg: "linear-gradient(160deg, #a62108 0%, #ea3508 48%, #631404 100%)",
    border: "rgba(255,204,132,0.42)",
    uri: gradientGlyphUri("#ff5c2b", "#ff961f", "#ffe047"),
  },
};

/** Detects whether the active theme background is dark so "dynamic" resolves live. */
function isDarkBackground(hex: string): boolean {
  const clean = hex.replace("#", "");
  if (clean.length < 6) return true;
  const r = Number.parseInt(clean.slice(0, 2), 16);
  const g = Number.parseInt(clean.slice(2, 4), 16);
  const b = Number.parseInt(clean.slice(4, 6), 16);
  return 0.299 * r + 0.587 * g + 0.114 * b < 128;
}

/** Live squircle icon matching the user's currently selected app icon (General page). */
export function AppIconPreview(props: {
  variant: AppIconVariant;
  colors: ApplicationTheme;
  size?: number;
}) {
  const tone: keyof typeof MINI_STYLES =
    props.variant === "dynamic"
      ? isDarkBackground(props.colors.background)
        ? "dark"
        : "light"
      : props.variant;
  return <SquircleGlyph tone={tone} size={props.size ?? 40} />;
}

/** Circular brand badge with the warm orange-red Mundus palette (Server card & sidebar). */
export function MundusServerBadge(props: { size?: number }) {
  const size = props.size ?? 40;
  const glyphSize = Math.round(size * 0.62);
  return (
    <View
      class="items-center justify-center shrink-0"
      style={{
        width: size,
        height: size,
        borderRadius: size / 2,
        backgroundImage: MINI_STYLES.color.bg,
        borderWidth: 1,
        borderColor: MINI_STYLES.color.border,
      }}
    >
      <Image src={MINI_STYLES.color.uri} style={{ width: glyphSize, height: glyphSize }} />
    </View>
  );
}

/** One macOS-style squircle miniature rendered from gradient `mundus.svg`. */
function SquircleGlyph(props: { tone: keyof typeof MINI_STYLES; size?: number }) {
  const size = props.size ?? 44;
  const spec = MINI_STYLES[props.tone];
  const glyphSize = Math.round(size * 0.68);
  return (
    <View
      class="items-center justify-center shrink-0"
      style={{
        width: size,
        height: size,
        borderRadius: Math.round(size * 0.24),
        backgroundImage: spec.bg,
        borderWidth: 1,
        borderColor: spec.border,
      }}
    >
      <Image src={spec.uri} style={{ width: glyphSize, height: glyphSize }} />
    </View>
  );
}

/** Subtle wallpaper-tinted preview tile modeled after Rex's App Icon picker. */
function PreviewTile(props: {
  label: string;
  caption?: string;
  selected: boolean;
  colors: ApplicationTheme;
  onPress: () => void;
  width: number;
  gap?: number;
  children: any;
}) {
  return (
    <View style={{ alignItems: "center", gap: 7, flexShrink: 0 }}>
      <View
        role="button"
        accessibilityLabel={props.label}
        accessibilityState={{ selected: props.selected }}
        onPress={props.onPress}
        style={{
          padding: 3,
          borderRadius: 17,
          borderWidth: 2,
          borderColor: props.selected ? props.colors.accent : "transparent",
          cursor: "pointer",
        }}
      >
        <View
          class="flex-row items-center justify-center"
          style={{
            width: props.width,
            height: 60,
            gap: props.gap ?? 0,
            borderRadius: 13,
            backgroundImage: "linear-gradient(135deg, #1b3b70 0%, #10254a 52%, #1d4d8f 100%)",
            borderWidth: 1,
            borderColor: mixHex(props.colors.background, props.colors.foreground, 0.12),
          }}
        >
          {props.children}
        </View>
      </View>
      <View class="flex-row items-center" style={{ gap: 4 }}>
        <Text
          style={{
            fontSize: 12,
            fontWeight: props.selected ? 600 : 400,
            color: props.selected ? props.colors.foreground : props.colors.muted,
          }}
        >
          {props.label}
        </Text>
        {props.caption ? (
          <Text style={{ fontSize: 12, color: props.colors.muted }}>{props.caption}</Text>
        ) : null}
      </View>
    </View>
  );
}

const ALTERNATES: { id: "light" | "dark" | "color"; label: string }[] = [
  { id: "light", label: "Светлая" },
  { id: "dark", label: "Тёмная" },
  { id: "color", label: "Цветная" },
];

/** Rex-style App Icon picker: Dynamic (Light / Dark / Tinted) + Light / Dark / Color. */
export function AppIconSection(props: {
  colors: ApplicationTheme;
  value: AppIconVariant;
  onSelect: (variant: AppIconVariant) => void;
}) {
  return (
    <SettingsSection colors={props.colors} title="Иконка приложения">
      <View
        class="flex-row items-start"
        style={{
          paddingLeft: 14,
          paddingRight: 14,
          paddingTop: 14,
          paddingBottom: 14,
          gap: 12,
          flexWrap: "wrap",
        }}
      >
        <View style={{ gap: 8 }}>
          <Text style={{ fontSize: 12, fontWeight: 500, color: props.colors.muted }}>
            Динамическая
          </Text>
          <PreviewTile
            label="Mundus"
            caption="— По умолчанию"
            width={164}
            gap={8}
            selected={props.value === "dynamic"}
            colors={props.colors}
            onPress={() => props.onSelect("dynamic")}
          >
            <SquircleGlyph tone="light" size={38} />
            <SquircleGlyph tone="dark" size={38} />
            <SquircleGlyph tone="tinted" size={38} />
          </PreviewTile>
        </View>

        <View
          style={{
            width: 1,
            height: 58,
            marginTop: 26,
            backgroundColor: rowDivider(props.colors),
          }}
        />

        <View style={{ gap: 8 }}>
          <Text style={{ fontSize: 12, fontWeight: 500, color: props.colors.muted }}>Варианты</Text>
          <View class="flex-row items-start" style={{ gap: 8, flexWrap: "wrap" }}>
            {ALTERNATES.map((item) => (
              <PreviewTile
                key={item.id}
                label={item.label}
                width={82}
                selected={props.value === item.id}
                colors={props.colors}
                onPress={() => props.onSelect(item.id)}
              >
                <SquircleGlyph tone={item.id} size={40} />
              </PreviewTile>
            ))}
          </View>
        </View>
      </View>
    </SettingsSection>
  );
}
