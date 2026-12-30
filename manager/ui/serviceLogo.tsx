import { Image, signal, Text, View } from "nsh";
import { rowDivider } from "@/kit";
import { Icon, settingsMetrics as M } from "@/nsh-ui";
import type { ApplicationTheme } from "@/nsh-ui";

/**
 * Service marks come from the repository on GitHub, not from the bundle: the
 * Manager embeds `bundle.js` alone, so an imported picture is an `asset:/` URL
 * with no file behind it in a release. Replacing a mark on `main` also reaches
 * installed Managers without a build. NSH keeps what it downloaded on disk.
 *
 * Released Managers read these paths, so a mark on `main` is replaced in
 * place, never moved or deleted.
 */
const REPOSITORY_FILES = "https://raw.githubusercontent.com/ksanrse/mundus/main/";

/** The mark at `path` (relative to the repository root), or `fallback` when
 * there is none or it could not be downloaded. */
export function ServiceLogo(props: {
  path?: string;
  fallback: string;
  fallbackColor: string;
  size: number;
  radius?: number;
}) {
  const failed = signal(false);
  return (
    <View
      class="items-center justify-center shrink-0"
      style={{ width: props.size, height: props.size }}
    >
      {props.path && !failed() ? (
        <Image
          src={REPOSITORY_FILES + props.path}
          onError={() => failed.set(true)}
          style={{
            width: props.size,
            height: props.size,
            borderRadius: props.radius ?? 0,
            objectFit: "contain",
          }}
        />
      ) : (
        <Icon
          name={props.fallback as never}
          size={Math.round(props.size * 0.6)}
          color={props.fallbackColor}
        />
      )}
    </View>
  );
}

/** A `CardRow` led by the service's own mark instead of a glyph on a tile. */
export function ServiceRow(props: {
  colors: ApplicationTheme;
  title: string;
  logo?: string;
  fallback: string;
  right?: any;
  last?: boolean;
}) {
  return (
    <View
      class="flex-row items-center gap-2.5"
      style={{
        height: M.cardRowHeight,
        paddingLeft: M.cardPaddingX,
        paddingRight: M.cardPaddingX,
        borderBottomWidth: props.last ? 0 : 1,
        borderColor: rowDivider(props.colors),
      }}
    >
      <ServiceLogo
        path={props.logo}
        fallback={props.fallback}
        fallbackColor={props.colors.accent}
        size={28}
        radius={6}
      />
      <Text
        class="flex-1"
        style={{ fontSize: 13, lineHeight: 18, fontWeight: "600", color: props.colors.foreground }}
      >
        {props.title}
      </Text>
      {props.right ?? null}
    </View>
  );
}
