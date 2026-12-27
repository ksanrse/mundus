import { Image, Text, View } from "nsh";
import { CARD_GAP, CARD_RADIUS } from "@/chrome";
import { ProgressBar, mixHex } from "@/kit";
import { Icon } from "@/nsh-ui";
import type { ApplicationTheme } from "@/nsh-ui";
import type { ManagerState } from "@/state";
import { dismissUpdateNotice, noticeModel } from "@/updateModel";

const CLOSE_GLYPH =
  "data:image/svg+xml,%3Csvg%20xmlns%3D%22http%3A%2F%2Fwww.w3.org%2F2000%2Fsvg%22%20viewBox%3D%220%200%2024%2024%22%3E%3Cpath%20d%3D%22M6%206l12%2012M18%206L6%2018%22%20fill%3D%22none%22%20stroke%3D%22currentColor%22%20stroke-width%3D%222%22%20stroke-linecap%3D%22round%22%2F%3E%3C%2Fsvg%3E";

const DOWNLOAD_GLYPH =
  "data:image/svg+xml,%3Csvg%20xmlns%3D%22http%3A%2F%2Fwww.w3.org%2F2000%2Fsvg%22%20viewBox%3D%220%200%2024%2024%22%3E%3Cpath%20d%3D%22M12%204v11m0%200l-4-4m4%204l4-4M5%2019h14%22%20fill%3D%22none%22%20stroke%3D%22currentColor%22%20stroke-width%3D%222%22%20stroke-linecap%3D%22round%22%20stroke-linejoin%3D%22round%22%2F%3E%3C%2Fsvg%3E";

/**
 * The update notice as a capsule in the bottom-right corner, matching Atlas's
 * `UpdateNotice`: says what the update is doing, offers the action pill, and
 * can be dismissed without dimming the page.
 *
 * Mounted conditionally on `updateNoticeVisible(...)`; every dynamic read sits
 * inside a JSX expression so NSH updates the capsule in place while mounted.
 */
export function UpdateNotice(props: {
  colors: ApplicationTheme;
  updates: () => ManagerState["updates"];
  onCommand: (name: string) => void;
}) {
  const { colors } = props;
  const model = () => noticeModel(props.updates());
  const glyphColor = () => (model()?.busy ? colors.muted : colors.accent);
  return (
    <View
      testID="update-notice"
      accessibilityLiveRegion="polite"
      class="absolute"
      style={{
        right: CARD_GAP + 8,
        bottom: CARD_GAP + 8,
        width: 340,
        zIndex: 30,
        borderRadius: CARD_RADIUS,
        borderWidth: 1,
        borderColor: colors.border,
        backgroundColor: colors.card,
        paddingLeft: 12,
        paddingRight: 6,
        paddingTop: 8,
        paddingBottom: 8,
      }}
    >
      <View class="flex-row items-center" style={{ gap: 8 }}>
        {model()?.ready ? (
          <Icon name="check" size={16} color={glyphColor()} />
        ) : (
          <Image src={DOWNLOAD_GLYPH} style={{ width: 16, height: 16, tintColor: glyphColor() }} />
        )}
        <Text
          class="flex-1"
          style={{
            color: model()?.busy ? colors.muted : colors.foreground,
            fontSize: 12,
            fontWeight: 500,
          }}
        >
          {model()?.text ?? ""}
        </Text>
        {model()?.action && model()?.command ? (
          <View
            role="button"
            accessibilityLabel={model()?.action ?? ""}
            onPress={() => {
              const cmd = model()?.command;
              if (cmd) props.onCommand(cmd);
            }}
            hoverStyle={{ backgroundColor: mixHex(colors.card, colors.accent, 0.2) }}
            style={{
              paddingHorizontal: 10,
              paddingVertical: 5,
              borderRadius: 8,
              backgroundColor: mixHex(colors.card, colors.accent, 0.13),
              cursor: "pointer",
            }}
          >
            <Text style={{ color: colors.accent, fontSize: 12, fontWeight: 600 }}>
              {model()?.action}
            </Text>
          </View>
        ) : null}
        <View
          role="button"
          accessibilityLabel="Скрыть уведомление"
          onPress={() => {
            const current = model();
            if (current) dismissUpdateNotice(current.key);
          }}
          hoverStyle={{ backgroundColor: mixHex(colors.card, colors.foreground, 0.1) }}
          class="items-center justify-center shrink-0"
          style={{ width: 24, height: 24, borderRadius: 6, cursor: "pointer" }}
        >
          <Image src={CLOSE_GLYPH} style={{ width: 12, height: 12, tintColor: colors.muted }} />
        </View>
      </View>
      {model()?.percent !== null && model()?.percent !== undefined ? (
        <View style={{ paddingRight: 6, marginTop: 7 }}>
          <ProgressBar colors={colors} percent={model()?.percent ?? 0} height={3} />
        </View>
      ) : null}
    </View>
  );
}
