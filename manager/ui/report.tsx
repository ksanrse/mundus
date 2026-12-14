// «Сообщить об ошибке»: one row of the settings page and one dialog, copied
// one-to-one from Atlas (`ui/report-issue.tsx`) — a bug and an idea are the same
// door there, so the dialog asks one question and files what was written. Only
// the palette type and the primitives differ: Mundus' `ApplicationTheme` and its
// own `Modal`/`Button`, with the same markup.
import { signal, Text, View } from "nsh";
import { Input } from "nsh/base";
import { Button } from "./kit";
import { Modal, ModalGhost, ModalPrimary } from "./modal";
import type { ApplicationTheme } from "./nsh-ui";
import type { Command } from "./commands";
import type { ReportResult } from "./state";

export type ReportWindow = "1h" | "3h" | "24h";

/// What a report carries, exactly as the bridge's `report.submit` takes it.
export interface ReportRequest {
  requestId: string;
  kind: "bug";
  title: string;
  description: string;
  window: ReportWindow;
}

/// The ingest's answer as the host relays it: the ticket it filed, or why there
/// is none.
export interface ReportResultAnswer {
  requestId: string | null;
  ok: boolean;
  deduplicated?: boolean;
  identifier?: string;
  url?: string;
  error?: string;
}

/// Everything the dialog does outside itself, filled by the App from the
/// bridge and the state.
export interface ReportPorts {
  submit: (request: ReportRequest) => void;
  /// The last answer of the host, `null` before the first report.
  result: () => ReportResultAnswer | null;
  open: (url: string) => void;
}

const windows: { value: ReportWindow; label: string }[] = [
  { value: "1h", label: "1 час" },
  { value: "3h", label: "3 часа" },
  { value: "24h", label: "24 часа" },
];

/** The ticket's title: the first line of what the person wrote stands in for
 * it, cut where a ticket list stops being readable. */
export function issueTitle(text: string) {
  const line =
    text
      .split("\n")
      .map((part) => part.trim())
      .find((part) => part.length > 0) ?? "";
  return line.length > 80 ? `${line.slice(0, 79)}…` : line;
}

/** Whether the dialog is open: the settings row opens it, and App.tsx draws the
 * dialog while it is open. */
const composing = signal(false);

/// A dialog's attempt gets an id of its own: an answer to a previous report
/// must not read as this one's.
let nextReport = 0;

export function reportComposing() {
  return composing();
}

export function openReport() {
  composing.set(true);
}

export function closeReport() {
  composing.set(false);
}

/** The last answer to a report, mirrored from the state event (nsh re-runs
 * only the JSX that reads a signal where it stands, so the dialog reads this
 * through the ports, not through a prop read once at mount). */
export const reportResult = signal<ReportResult | null>(null);

/** The request id of the last submit, so a stale answer is not this one's. */
let lastRequestId: string | null = null;

export function noteReportRequest(id: string) {
  lastRequestId = id;
}

export function lastReportRequestId() {
  return lastRequestId;
}

export function ReportDialog(props: { colors: ApplicationTheme; ports: ReportPorts }) {
  const colors = props.colors;
  const ports = props.ports;
  const description = signal("");
  const span = signal<ReportWindow>("1h");
  const sent = signal(false);
  const requestId = signal<string | null>(null);

  /// The answer to this dialog's own attempt, not one left over from before.
  const answer = () => {
    const value = ports.result();
    return value && value.requestId === requestId() ? value : null;
  };

  const send = () => {
    if (sent() || description().trim().length === 0) return;
    const id = `report-${nextReport++}`;
    requestId.set(id);
    sent.set(true);
    ports.submit({
      requestId: id,
      kind: "bug",
      title: issueTitle(description()),
      description: description().trim(),
      window: span(),
    });
  };

  const openTicket = () => {
    const url = answer()?.url;
    closeReport();
    if (url) ports.open(url);
  };

  return (
    <Modal
      title="Сообщить об ошибке"
      colors={colors}
      onDismiss={closeReport}
      width={460}
      footer={
        <View class="flex-1 flex-row items-center justify-between" style={{ gap: 12 }}>
          <ModalGhost
            label="Закрыть"
            colors={colors}
            className="items-center justify-center"
            onPress={closeReport}
          />
          {answer() ? (
            answer()!.ok ? (
              <ModalPrimary
                label="Открыть тикет"
                colors={colors}
                className="min-w-[112px]"
                onPress={openTicket}
              />
            ) : (
              <ModalPrimary
                label="Повторить"
                colors={colors}
                className="min-w-[112px]"
                onPress={() => {
                  sent.set(false);
                  send();
                }}
              />
            )
          ) : (
            <ModalPrimary
              label={sent() ? "Отправляем…" : "Отправить"}
              colors={colors}
              className="min-w-[112px]"
              onPress={send}
            />
          )}
        </View>
      }
    >
      {answer() ? (
        <View>
          <Text style={{ color: colors.foreground, fontSize: 13, lineHeight: 19 }}>
            {answer()!.ok
              ? answer()!.deduplicated
                ? `Этот отчёт уже отправляли: тикет ${answer()!.identifier}.`
                : `Готово: тикет ${answer()!.identifier}.`
              : answer()!.error}
          </Text>
          {answer()!.ok && answer()!.url ? (
            <Text style={{ marginTop: 8, color: colors.muted, fontSize: 12 }}>
              {answer()!.url}
            </Text>
          ) : null}
        </View>
      ) : (
        <View>
          <Input
            multiline
            value={description()}
            onChange={(event: { value?: string } | string) =>
              description.set(typeof event === "string" ? event : (event.value ?? ""))
            }
            placeholder="Что случилось и что вы делали перед этим"
            accessibilityLabel="Описание"
            class="mb-3 min-h-[92px] rounded-[10px] px-3 py-2"
            style={{
              backgroundColor: mixHex(colors.card, colors.foreground, 0.1),
              color: colors.foreground,
              fontSize: 13,
            }}
          />
          <WindowSelect
            colors={colors}
            value={span()}
            options={windows}
            onSelect={(value) => span.set(value as ReportWindow)}
          />
          {sent() ? (
            <Text style={{ marginTop: 8, color: colors.muted, fontSize: 12 }}>
              Отправляем отчёт…
            </Text>
          ) : null}
        </View>
      )}
    </Modal>
  );
}

/** The log-window picker: Atlas's `SelectRow` row with its drop-down, on
 * Mundus' primitives (no Popover there, so the list hangs under the row). */
const openWindowSelect = signal(false);

function WindowSelect(props: {
  colors: ApplicationTheme;
  value: ReportWindow;
  options: { value: ReportWindow; label: string }[];
  onSelect: (value: ReportWindow) => void;
}) {
  const colors = props.colors;
  const expanded = () => openWindowSelect();
  return (
    <View style={{ position: "relative" }}>
      <View
        role="button"
        accessibilityLabel="Журнал за период"
        onPress={() => openWindowSelect.set(!expanded())}
        class="flex-row items-center justify-between rounded-md border px-3"
        style={{
          height: 34,
          borderColor: colors.border,
          backgroundColor: expanded() ? mixHex(colors.card, colors.foreground, 0.06) : "transparent",
          cursor: "pointer",
        }}
      >
        <Text style={{ color: colors.muted, fontSize: 12 }}>Журнал за период</Text>
        <Text style={{ color: colors.foreground, fontWeight: 500, fontSize: 13 }}>
          {props.options.find((option) => option.value === props.value)?.label ?? props.value}
        </Text>
      </View>
      {expanded() ? (
        <View
          class="absolute"
          style={{
            top: 38,
            right: 0,
            zIndex: 40,
            width: 164,
            borderRadius: 8,
            borderWidth: 1,
            borderColor: colors.border,
            backgroundColor: colors.card,
            padding: 4,
            boxShadow: "0 5px 14px rgba(0,0,0,0.42)",
          }}
        >
          {props.options.map((option) => (
            <View
              key={option.value}
              onPress={() => {
                openWindowSelect.set(false);
                props.onSelect(option.value);
              }}
              role="option"
              accessibilityState={{ selected: option.value === props.value }}
              class="flex-row items-center rounded-md px-2"
              hoverStyle={{ backgroundColor: mixHex(colors.card, colors.foreground, 0.08) }}
              style={{
                height: 28,
                backgroundColor:
                  option.value === props.value
                    ? mixHex(colors.card, colors.foreground, 0.08)
                    : "transparent",
                cursor: "pointer",
              }}
            >
              <Text style={{ color: colors.foreground, fontSize: 13 }}>{option.label}</Text>
            </View>
          ))}
        </View>
      ) : null}
    </View>
  );
}

/** `mixHex` from Atlas's chrome: one colour over another at a share. */
function mixHex(base: string, over: string, share: number): string {
  const parse = (hex: string) => [
    parseInt(hex.slice(1, 3), 16),
    parseInt(hex.slice(3, 5), 16),
    parseInt(hex.slice(5, 7), 16),
  ];
  const [br, bg, bb] = parse(base);
  const [or, og, ob] = parse(over);
  const mix = (a: number, b: number) => Math.round(a + (b - a) * share);
  return `rgb(${mix(br, or)}, ${mix(bg, og)}, ${mix(bb, ob)})`;
}
