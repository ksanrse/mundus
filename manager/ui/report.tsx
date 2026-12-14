import { signal, Text, View } from "nsh";
import { Input } from "nsh/base";
import { PillButton, TextInput } from "./nsh-ui";
import type { ApplicationTheme } from "./nsh-ui";
import { Cancel, Confirm, Modal, note } from "./modal";
import type { Command } from "./commands";
import type { ReportResult } from "./state";

export type ReportKind = "bug" | "feature";

type ReportWindow = "1h" | "3h" | "24h";

/** How much log the report carries. The Engine reads the window itself, so the
 * page only names one of these. */
const WINDOWS: { value: ReportWindow; label: string }[] = [
  { value: "1h", label: "1 час" },
  { value: "3h", label: "3 часа" },
  { value: "24h", label: "24 часа" },
];

/** The report being written. The window has one such dialog, so its fields
 * live beside it, like the other modals of the shell. */
const kind = signal<ReportKind | null>(null);
const headline = signal("");
const body = signal("");
const logWindow = signal<ReportWindow>("3h");

/** Whether the dialog is up. nsh re-runs only the JSX that reads a signal
 * where it stands, so the App renders `{reportOpen() ? <ReportDialog/> : null}`
 * at its own root — a conditional inside the dialog's component body never
 * re-runs and the dialog would never appear. */
export const reportOpen = signal(false);

/** The last answer to a report, mirrored from the state event: nsh re-runs only
 * the JSX that reads a signal where it stands, so the dialog reads this here
 * instead of through a prop, which is read once at mount. */
export const reportResult = signal<ReportResult | null>(null);

/** Opens the dialog empty: nothing of the previous report survives it. */
export function openReport(next: ReportKind) {
  kind.set(next);
  headline.set("");
  body.set("");
  logWindow.set("3h");
  reportOpen.set(true);
}

/** The dialog's title from the signals it reads — called inside the JSX, so it
 * re-runs when they change. */
function dialogTitle(): string {
  const result = reportResult();
  if (result?.state === "done") return "Отчёт отправлен";
  if (result?.state === "failed") return "Отчёт не отправился";
  return kind() === "feature" ? "Предложить идею" : "Сообщить об ошибке";
}

/**
 * «Сообщить об ошибке» / «Предложить идею» — one entry point, the kind is picked
 * inside the dialog, as in Atlas. The page sends text only — the Engine
 * attaches the logs, the version and the system — and the answer comes back as
 * `state.report`: the ticket it filed, or why it could not.
 *
 * nsh tracks what the JSX reads, not what the body computes: every signal here
 * is read inside the JSX or in a function the JSX calls, so the dialog opens
 * when `kind` is set and follows the answer when it lands.
 */
export function ReportDialog(props: { colors: ApplicationTheme; onCommand: Command }) {
  // Mounted only while `reportOpen()` is true — the App owns that conditional.
  const close = () => {
    reportOpen.set(false);
    kind.set(null);
    props.onCommand("report.dismiss");
  };
  const send = () => {
    const current = kind();
    if (!current || reportResult()?.state === "sending" || !headline().trim()) return;
    props.onCommand("report.submit", {
      kind: current,
      title: headline(),
      description: body(),
      window: logWindow(),
    });
  };
  return (
    <Modal
      title={dialogTitle()}
      colors={props.colors}
      onDismiss={close}
      footer={dialogFooter(props.colors, close, send)}
    >
      {dialogBody(props.colors)}
    </Modal>
  );
}

/** The footer's buttons, from the answer's state — called inside the JSX. */
function dialogFooter(
  colors: ApplicationTheme,
  close: () => void,
  send: () => void,
): any {
  const result = reportResult();
  const sending = result?.state === "sending";
  const done = result?.state === "done";
  const failed = result?.state === "failed";
  if (sending) {
    return <PillButton colors={colors} label="Отправляем…" disabled onPress={send} />;
  }
  if (done) {
    return <Confirm colors={colors} label="Готово" onPress={close} />;
  }
  if (failed) {
    return (
      <>
        <Cancel colors={colors} onPress={close} />
        <Confirm colors={colors} label="Повторить" onPress={send} />
      </>
    );
  }
  return (
    <>
      <Cancel colors={colors} onPress={close} />
      <PillButton
        colors={colors}
        tone="accent"
        label="Отправить"
        disabled={!headline().trim()}
        onPress={send}
      />
    </>
  );
}

/** The dialog's body: kind, words, log window — every read inside the JSX call. */
function dialogBody(colors: ApplicationTheme): any {
  const result = reportResult();
  const done = result?.state === "done" ? result : null;
  const failed = result?.state === "failed" ? result : null;
  const sending = result?.state === "sending";
  return (
    <>
      {done ? (
        <>
          {note(colors, `Заведён тикет ${done.identifier}.`)}
          <Text class="text-[12px] leading-[18px]" style={{ color: colors.accent }}>
            {done.url}
          </Text>
        </>
      ) : failed ? (
        note(colors, failed.error)
      ) : sending ? (
        note(colors, "Движок собирает логи и отправляет отчёт…")
      ) : (
        <>
          <View class="flex-row" style={{ gap: 8 }}>
            <PillButton
              colors={colors}
              label="Ошибка"
              tone={kind() === "bug" ? "accent" : "neutral"}
              onPress={() => kind.set("bug")}
            />
            <PillButton
              colors={colors}
              label="Идея"
              tone={kind() === "feature" ? "accent" : "neutral"}
              onPress={() => kind.set("feature")}
            />
          </View>
          <TextInput
            colors={colors}
            value={headline()}
            placeholder={kind() === "bug" ? "Коротко: что случилось" : "Коротко: чего не хватает"}
            accessibilityLabel="Заголовок"
            onChange={(value) => headline.set(value)}
          />
          <Input
            value={body()}
            multiline
            maxLength={2000}
            placeholder="Что вы делали, что ожидали и что получилось"
            accessibilityLabel="Описание"
            onChange={(event: { value: string }) => body.set(event.value)}
            class="h-20 rounded-[10px] px-2.5 py-2 text-[13px]"
            style={{
              backgroundColor: colors.input ?? colors.raised,
              color: colors.foreground,
            }}
          />
          <View class="flex-row items-center" style={{ gap: 8 }}>
            <Text class="text-[12px]" style={{ color: colors.muted }}>
              Логи за
            </Text>
            {WINDOWS.map((option) => (
              <PillButton
                key={option.value}
                colors={colors}
                label={option.label}
                tone={logWindow() === option.value ? "accent" : "neutral"}
                onPress={() => logWindow.set(option.value)}
              />
            ))}
          </View>
          {note(
            colors,
            "Движок приложит логи за это время, версию и систему. Ни имени, ни путей в отчёте нет.",
          )}
        </>
      )}
    </>
  );
}
