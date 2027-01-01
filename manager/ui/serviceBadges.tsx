import { signal, Text, View } from "nsh";
import { Input } from "nsh/base";
import { Icon } from "@/nsh-ui";
import type { ApplicationTheme } from "@/nsh-ui";
import { SettingsSection, mixHex } from "@/kit";
import { ServiceLogo } from "@/serviceLogo";

type BadgeSpec = {
  id: string;
  logo: string;
  /** The glyph the tile wears offline, and its ink on `bg`. */
  glyph: string;
  ink: string;
  size: number;
  radius: number;
  borderWidth: number;
  left: number;
  top: number;
  bg: string;
  padding: number;
  delay: number;
  restTransform: string;
  hoverTransform: string;
};

const BADGES: BadgeSpec[] = [
  {
    id: "apple-health",
    logo: "manager/ui/assets/connectors/apple-health.png",
    glyph: "pulse",
    ink: "#ff2d55",
    size: 42,
    radius: 12,
    borderWidth: 2,
    left: 2,
    top: 14,
    bg: "#ffffff",
    padding: 0,
    delay: 0,
    restTransform: "translateY(0px) rotate(-11deg) scale(1)",
    hoverTransform: "translateY(-7px) rotate(-15deg) scale(1.05)",
  },
  {
    id: "steam",
    logo: "manager/ui/assets/connectors/steam.svg",
    glyph: "plug",
    ink: "#ffffff",
    size: 42,
    radius: 12,
    borderWidth: 2,
    left: 68,
    top: 14,
    bg: "#111d2e",
    padding: 2,
    delay: 60,
    restTransform: "translateY(0px) rotate(11deg) scale(1)",
    hoverTransform: "translateY(-7px) rotate(15deg) scale(1.05)",
  },
  {
    id: "obsidian",
    logo: "manager/ui/assets/connectors/obsidian.svg",
    glyph: "plug",
    ink: "#ffffff",
    size: 44,
    radius: 13,
    borderWidth: 2.5,
    left: 34,
    top: 5,
    bg: "#1c1233",
    padding: 6,
    delay: 30,
    restTransform: "translateY(0px) rotate(-1deg) scale(1)",
    hoverTransform: "translateY(-10px) rotate(1deg) scale(1.07)",
  },
];

function BadgeTile(props: { spec: BadgeSpec; borderColor: string; hovered: boolean }) {
  const { spec } = props;
  const inner = spec.size - spec.borderWidth * 2 - spec.padding * 2;
  return (
    <View
      class="absolute items-center justify-center overflow-hidden"
      style={{
        left: spec.left,
        top: spec.top,
        width: spec.size,
        height: spec.size,
        borderRadius: spec.radius,
        borderCurve: "continuous",
        borderWidth: spec.borderWidth,
        borderColor: props.borderColor,
        backgroundColor: spec.bg,
        boxShadow: [{ x: 0, y: 4, blur: 10, color: "#00000038" }],
        transform: props.hovered ? spec.hoverTransform : spec.restTransform,
        transitionProperty: "transform",
        transitionDuration: 340,
        transitionDelay: spec.delay,
        transitionTimingFunction: "cubic-bezier(0.22, 1, 0.36, 1)",
      }}
    >
      <ServiceLogo path={spec.logo} fallback={spec.glyph} fallbackColor={spec.ink} size={inner} />
    </View>
  );
}

/** Three tilted, overlapping brand icons in a soft arc that rise together
 * smoothly whenever the parent card is hovered. */
export function ServiceBadgesArc(props: { colors: ApplicationTheme; hovered: boolean }) {
  return (
    <View class="relative" style={{ width: 112, height: 60 }}>
      {BADGES.map((spec) => (
        <BadgeTile spec={spec} borderColor={props.colors.card} hovered={props.hovered} />
      ))}
    </View>
  );
}

/** Large interactive empty-state card for external services: the whole card
 * acts as a single button and lifts all three badges together on hover. */
export function EmptyExternalServicesCard(props: {
  colors: ApplicationTheme;
  onOpenStore: () => void;
}) {
  const hovered = signal(false);
  const cardHover = mixHex(props.colors.card, props.colors.foreground, 0.035);
  const pillBg = mixHex(props.colors.card, props.colors.foreground, 0.08);
  const pillHover = mixHex(props.colors.card, props.colors.foreground, 0.15);

  return (
    <SettingsSection colors={props.colors} title="Внешние сервисы">
      <View
        role="button"
        accessibilityLabel="Перейти в магазин коннекторов"
        onPress={props.onOpenStore}
        onMouseEnter={() => hovered.set(true)}
        onMouseLeave={() => hovered.set(false)}
        class="items-center"
        style={{
          paddingTop: 28,
          paddingBottom: 28,
          paddingLeft: 24,
          paddingRight: 24,
          cursor: "pointer",
          backgroundColor: hovered() ? cardHover : "transparent",
          transitionProperty: "background-color",
          transitionDuration: 220,
          transitionTimingFunction: "ease-out",
        }}
      >
        <ServiceBadgesArc colors={props.colors} hovered={hovered()} />
        <Text
          style={{
            marginTop: 12,
            color: props.colors.foreground,
            fontSize: 15,
            fontWeight: 600,
            lineHeight: 20,
            textAlign: "center",
          }}
        >
          Нет подключённых сервисов
        </Text>
        <Text
          style={{
            marginTop: 4,
            maxWidth: 360,
            color: props.colors.muted,
            fontSize: 12.5,
            lineHeight: 18,
            textAlign: "center",
          }}
        >
          Подключите Apple Health, Obsidian, Steam и другие сервисы, чтобы собирать данные в одном
          месте.
        </Text>
        <View
          class="items-center justify-center rounded-full"
          style={{
            marginTop: 14,
            height: 28,
            paddingLeft: 16,
            paddingRight: 16,
            backgroundColor: hovered() ? pillHover : pillBg,
            transitionProperty: "background-color",
            transitionDuration: 220,
            transitionTimingFunction: "ease-out",
          }}
        >
          <Text
            style={{
              fontSize: 12.5,
              lineHeight: 16,
              fontWeight: 500,
              color: props.colors.foreground,
            }}
          >
            Перейти в магазин коннекторов
          </Text>
        </View>
      </View>
    </SettingsSection>
  );
}

/** Search input pinned above a full-width list or connector store grid. */
export function ConnectorSearchBar(props: {
  colors: ApplicationTheme;
  value: string;
  onChange: (next: string) => void;
  placeholder?: string;
  autoFocus?: boolean;
  testID?: string;
}) {
  const placeholder = props.placeholder ?? "Поиск сервисов…";
  return (
    <View
      class="flex-row items-center rounded-[10px]"
      style={{
        height: 36,
        paddingLeft: 12,
        paddingRight: 12,
        gap: 8,
        backgroundColor: props.colors.card,
      }}
    >
      <Icon name="search" size={15} color={props.colors.muted} />
      <Input
        testID={props.testID}
        autoFocus={props.autoFocus ?? true}
        value={props.value}
        onChange={(e) => props.onChange(e.value)}
        placeholder={placeholder}
        accessibilityLabel={placeholder}
        style={{
          flex: 1,
          height: 32,
          backgroundColor: "transparent",
          borderWidth: 0,
          color: props.colors.foreground,
          fontSize: 13,
        }}
      />
      {props.value ? (
        <View
          role="button"
          accessibilityLabel="Очистить поиск"
          onPress={() => props.onChange("")}
          class="items-center justify-center rounded-full"
          hoverStyle={{ backgroundColor: mixHex(props.colors.card, props.colors.foreground, 0.1) }}
          style={{ width: 22, height: 22, cursor: "pointer" }}
        >
          <Text style={{ fontSize: 13, lineHeight: 13, color: props.colors.muted }}>×</Text>
        </View>
      ) : null}
    </View>
  );
}
