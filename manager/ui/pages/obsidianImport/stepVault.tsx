import { Image, Text, View, computed, signal } from "nsh";
import type { ApplicationTheme } from "@/nsh-ui";
import { SettingsRow, mixHex } from "@/kit";
import { STORE_GUTTER } from "@/chrome";
import { Page } from "@/page";
import type { Command } from "@/commands";
import type { ObsidianImportState, DiscoveredVault } from "@/obsidianImportTypes";

/**
 * Monochrome recoloring of `manager/ui/assets/connectors/obsidian.svg`
 * preserving the original faceted crystal geometry in neutral grayscale.
 */
const OBSIDIAN_MONO_SVG =
  "data:image/svg+xml;utf8," +
  encodeURIComponent(
    `<svg fill="none" viewBox="0 0 512 512" xmlns="http://www.w3.org/2000/svg">` +
      `<path d="M382.3 475.6c-3.1 23.4-26 41.6-48.7 35.3-32.4-8.9-69.9-22.8-103.6-25.4l-51.7-4a34 34 0 0 1-22-10.2l-89-91.7a34 34 0 0 1-6.7-37.7s55-121 57.1-127.3c2-6.3 9.6-61.2 14-90.6 1.2-7.9 5-15 11-20.3L248 8.9a34.1 34.1 0 0 1 49.6 4.3L386 125.6a37 37 0 0 1 7.6 22.4c0 21.3 1.8 65 13.6 93.2 11.5 27.3 32.5 57 43.5 71.5a17.3 17.3 0 0 1 1.3 19.2 1494 1494 0 0 1-44.8 70.6c-15 22.3-21.9 49.9-25 73.1z" fill="#717682"/>` +
      `<path d="M165.9 478.3c41.4-84 40.2-144.2 22.6-187-16.2-39.6-46.3-64.5-70-80-.6 2.3-1.3 4.4-2.2 6.5L60.6 342a34 34 0 0 0 6.6 37.7l89.1 91.7a34 34 0 0 0 9.6 7z" fill="#ffffff" fill-opacity=".14"/>` +
      `<path d="M278.4 307.8c11.2 1.2 22.2 3.6 32.8 7.6 34 12.7 65 41.2 90.5 96.3 1.8-3.1 3.6-6.2 5.6-9.2a1536 1536 0 0 0 44.8-70.6 17 17 0 0 0-1.3-19.2c-11-14.6-32-44.2-43.5-71.5-11.8-28.2-13.5-72-13.6-93.2 0-8.1-2.6-16-7.6-22.4L297.6 13.2a34 34 0 0 0-1.5-1.7 96 96 0 0 1 2 54 198.3 198.3 0 0 1-17.6 41.3l-7.2 14.2a171 171 0 0 0-19.4 71c-1.2 29.4 4.8 66.4 24.5 115.8z" fill="#ffffff" fill-opacity=".26"/>` +
      `<path d="M278.4 307.8c-19.7-49.4-25.8-86.4-24.5-115.9a171 171 0 0 1 19.4-71c2.3-4.8 4.8-9.5 7.2-14.1 7.1-13.9 14-27 17.6-41.4a96 96 0 0 0-2-54A34.1 34.1 0 0 0 248 9l-105.4 94.8a34.1 34.1 0 0 0-10.9 20.3l-12.8 85-.5 2.3c23.8 15.5 54 40.4 70.1 80a147 147 0 0 1 7.8 24.8c28-6.8 55.7-11 82.1-8.3z" fill="#ffffff" fill-opacity=".42"/>` +
      `<path d="M333.6 511c22.7 6.2 45.6-12 48.7-35.4a187 187 0 0 1 19.4-63.9c-25.6-55-56.5-83.6-90.4-96.3-36-13.4-75.2-9-115 .7 8.9 40.4 3.6 93.3-30.4 162.2 4 1.8 8.1 3 12.5 3.3 0 0 24.4 2 53.6 4.1 29 2 72.4 17.1 101.6 25.2z" fill="#000000" fill-opacity=".18"/>` +
      `</svg>`,
  );

const SELECTED_GREEN = "#1f9d55";

function fileUriToPath(uri: string): string {
  if (!uri.startsWith("file://")) return uri;
  const raw = uri.replace(/^file:\/\//, "");
  try {
    return decodeURIComponent(raw);
  } catch {
    return raw;
  }
}

function sameVaultList(a: DiscoveredVault[], b: DiscoveredVault[]): boolean {
  if (a.length !== b.length) return false;
  for (let i = 0; i < a.length; i++) {
    if (a[i].path !== b[i].path || a[i].name !== b[i].name || a[i].exists !== b[i].exists) {
      return false;
    }
  }
  return true;
}

/**
 * Isolated vault row so toggling selection updates only the button pill
 * without tearing down and re-decoding the row's SVG icon.
 */
function VaultRow(props: {
  vault: DiscoveredVault;
  first: boolean;
  colors: ApplicationTheme;
  tileBg: string;
  selectedPath: () => string;
  onSelect: (path: string) => void;
}) {
  const chosen = () => props.selectedPath() === props.vault.path;
  const pillFill = () =>
    chosen() ? SELECTED_GREEN : mixHex(props.colors.card, props.colors.foreground, 0.08);
  const pillHover = () =>
    chosen()
      ? { opacity: 0.9 }
      : { backgroundColor: mixHex(props.colors.card, props.colors.foreground, 0.14) };

  return (
    <SettingsRow
      colors={props.colors}
      first={props.first}
      leading={
        <View
          class="items-center justify-center shrink-0"
          style={{
            width: 34,
            height: 34,
            borderRadius: 9,
            backgroundColor: props.tileBg,
          }}
        >
          <Image src={OBSIDIAN_MONO_SVG} style={{ width: 20, height: 20 }} />
        </View>
      }
      title={props.vault.name}
      description={props.vault.path}
    >
      <View
        onPress={!props.vault.exists ? undefined : () => props.onSelect(props.vault.path)}
        hoverStyle={!props.vault.exists ? undefined : pillHover()}
        role="button"
        accessibilityState={{ selected: chosen(), disabled: !props.vault.exists }}
        class="shrink-0 items-center justify-center rounded-full"
        style={{
          height: 28,
          paddingHorizontal: 13,
          backgroundColor: pillFill(),
          cursor: !props.vault.exists ? "default" : "pointer",
          opacity: !props.vault.exists ? 0.5 : 1,
          transitionProperty: "background-color",
          transitionDuration: 160,
          transitionTimingFunction: "ease-out",
        }}
      >
        <Text
          style={{
            fontSize: 13,
            lineHeight: 16,
            fontWeight: "500",
            color: chosen() ? "#ffffff" : props.colors.foreground,
          }}
        >
          {!props.vault.exists ? "Не найдено" : chosen() ? "Выбрано" : "Выбрать"}
        </Text>
      </View>
    </SettingsRow>
  );
}

export function StepVault(props: {
  colors: ApplicationTheme;
  imp: () => ObsidianImportState;
  selectedPath: () => string;
  onSelectVault: (path: string) => void;
  onCommand: Command;
}) {
  const dragOver = signal(false);
  let cachedVaults: DiscoveredVault[] = [];
  // Keep referential stability across unrelated `obsidianImport` updates
  // (e.g. `scanState: "loading" -> "ready"`) so vault rows and SVG icons never remount.
  const stableVaults = computed(() => {
    const next = props.imp().vaults;
    if (sameVaultList(cachedVaults, next)) return cachedVaults;
    cachedVaults = next;
    return cachedVaults;
  });

  const tileBg = mixHex(props.colors.card, props.colors.foreground, 0.07);

  const isCustomSelected = () => {
    const sel = props.selectedPath();
    if (!sel) return false;
    return !stableVaults().some((v) => v.path === sel);
  };

  const hintText = () => {
    const s = props.imp();
    if (s.scanState === "error") return s.scanError || "Не удалось прочитать папку хранилища";
    if (isCustomSelected()) return props.selectedPath();
    return "Нажмите или перетащите папку хранилища сюда";
  };

  return (
    <Page colors={props.colors} top={10} gutter={STORE_GUTTER}>
      <View class="flex-col" style={{ gap: 10 }}>
        {stableVaults().length > 0 ? (
          <View class="rounded-xl overflow-hidden" style={{ backgroundColor: props.colors.card }}>
            {stableVaults().map((vault, idx) => (
              <VaultRow
                vault={vault}
                first={idx === 0}
                colors={props.colors}
                tileBg={tileBg}
                selectedPath={props.selectedPath}
                onSelect={props.onSelectVault}
              />
            ))}
          </View>
        ) : null}

        <View class="rounded-xl overflow-hidden" style={{ backgroundColor: props.colors.card }}>
          <View
            testID="obsidian-dropzone"
            role="button"
            accessibilityLabel="Выбрать папку"
            onPress={() => {
              if (!props.imp().picking) props.onCommand("obsidian.pickFolder");
            }}
            onFileDragEnter={() => dragOver.set(true)}
            onFileDragLeave={() => dragOver.set(false)}
            onFileDrop={(e) => {
              dragOver.set(false);
              const first = e.uris[0];
              if (!first) return;
              props.onSelectVault(fileUriToPath(first));
            }}
            hoverStyle={{ backgroundColor: props.colors.raised }}
            class="flex-col items-center justify-center"
            style={{
              paddingTop: 24,
              paddingBottom: 24,
              paddingLeft: 16,
              paddingRight: 16,
              backgroundColor: dragOver() ? props.colors.raised : props.colors.card,
              cursor: "pointer",
              gap: 10,
            }}
          >
            <View
              class="items-center justify-center"
              style={{
                width: 48,
                height: 48,
                borderRadius: 12,
                backgroundColor: tileBg,
              }}
            >
              <Image
                src={OBSIDIAN_MONO_SVG}
                style={{ width: 28, height: 28 }}
                accessibilityLabel="Obsidian"
              />
            </View>
            <Text
              style={{
                fontSize: 13.5,
                lineHeight: 18,
                fontWeight: "500",
                color: isCustomSelected() ? SELECTED_GREEN : props.colors.foreground,
              }}
            >
              {dragOver()
                ? "Отпустите папку хранилища"
                : isCustomSelected()
                  ? "Выбрано"
                  : "Выбрать папку"}
            </Text>
            <Text
              style={{
                fontSize: 12,
                lineHeight: 16,
                textAlign: "center",
                maxWidth: 460,
                color: props.imp().scanState === "error" ? props.colors.danger : props.colors.muted,
              }}
            >
              {hintText()}
            </Text>
          </View>
        </View>
      </View>
    </Page>
  );
}
