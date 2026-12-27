import { Text, View, signal } from "nsh";
import { Icon } from "@/nsh-ui";
import type { ApplicationTheme } from "@/nsh-ui";
import { SettingsRow, darkColors, hoverWash } from "@/kit";

const UI = 13;
const openSelect = signal<string | null>(null);

/**
 * Atlas's `SelectRow` on Mundus's own `nsh` primitives (`nsh-platform-gpui`
 * 0.10.0 does not ship `Popover` in `nsh/base`): a settings row whose value
 * pill opens a right-aligned dropdown list with the checkmark on the left.
 */
export function SelectRow(props: {
  id: string;
  colors: ApplicationTheme;
  title: string;
  description?: string;
  first?: boolean;
  flush?: boolean;
  label: string;
  value: string;
  options: { value: string; label: string }[];
  onSelect: (value: string) => void;
  disabled?: boolean;
}) {
  const colors = props.colors;
  const expanded = () => openSelect() === props.id;
  const wash = hoverWash(colors);
  const current = props.options.find((option) => option.value === props.value);
  return (
    <View style={{ position: "relative", zIndex: expanded() ? 30 : 0 }}>
      <View
        role="button"
        accessibilityLabel={props.title}
        accessibilityState={{ disabled: !!props.disabled }}
        onPress={props.disabled ? undefined : () => openSelect.set(expanded() ? null : props.id)}
        style={{ cursor: props.disabled ? "default" : "pointer" }}
      >
        <SettingsRow
          colors={colors}
          title={props.title}
          description={props.description}
          first={props.first}
          flush={props.flush}
        >
          <View
            accessibilityLabel={props.label}
            class="flex-row items-center rounded-md"
            hoverStyle={props.disabled ? undefined : { backgroundColor: wash }}
            style={{
              gap: 8,
              paddingHorizontal: 8,
              marginRight: props.flush ? -8 : 0,
              height: UI + 12,
              opacity: props.disabled ? 0.6 : 1,
              backgroundColor: expanded() ? wash : "transparent",
            }}
          >
            <Text
              style={{
                color: colors.foreground,
                fontWeight: 500,
                fontSize: UI,
              }}
            >
              {current?.label ?? props.value}
            </Text>
            <View style={{ transform: [{ rotate: expanded() ? "-90deg" : "90deg" }] }}>
              <Icon name="chevron" size={11} color={colors.muted} />
            </View>
          </View>
        </SettingsRow>
      </View>
      {expanded() ? (
        <View
          accessibilityLabel="Варианты выбора"
          class="absolute flex-col rounded-lg border p-1"
          style={{
            top: 46,
            right: props.flush ? 0 : 16,
            zIndex: 40,
            width: 164,
            backgroundColor: colors.card,
            borderColor: colors.border,
            boxShadow: darkColors(colors)
              ? "0 5px 14px rgba(0,0,0,0.42)"
              : "0 5px 14px rgba(0,0,0,0.14)",
          }}
        >
          {props.options.map((option) => (
            <View
              key={option.value}
              onPress={() => {
                openSelect.set(null);
                props.onSelect(option.value);
              }}
              role="option"
              accessibilityState={{ selected: option.value === props.value }}
              class="flex-row items-center gap-2 rounded-md px-2"
              hoverStyle={{ backgroundColor: wash }}
              style={{
                backgroundColor: option.value === props.value ? wash : "transparent",
                height: UI + 15,
                cursor: "pointer",
              }}
            >
              <View style={{ width: 14, alignItems: "center" }}>
                {option.value === props.value ? (
                  <Icon name="check" size={14} color={colors.foreground} />
                ) : null}
              </View>
              <Text class="flex-1" style={{ color: colors.foreground, fontSize: UI }}>
                {option.label}
              </Text>
            </View>
          ))}
        </View>
      ) : null}
    </View>
  );
}
