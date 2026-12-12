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

/** Opens the dialog empty: nothing of the previous report survives it. */
export function openReport(next: ReportKind) {
  kind.set(next);
  headline.set("");
  body.set("");
  logWindow.set("3h");
}

/**
 * «Сообщить об ошибке» / «Предложить идею». The page sends text only — the
 * Engine attaches the logs, the version and the system — and the answer comes
 * back as `state.report`: the ticket it filed, or why it could not.
 */
export function ReportDialog(props: {
  colors: ApplicationTheme;
  report: ReportResult | null;
  onCommand: Command;
}) {
  const kindNow = kind();
  if (!kindNow) return null;
  const sending = props.report?.state === "sending";
  const done = props.report?.state === "done" ? props.report : null;
  const failed = props.report?.state === "failed" ? props.report : null;
  const close = () => {
    kind.set(null);
    props.onCommand("report.dismiss");
  };
  const send = () => {
    if (sending || !headline().trim()) return;
    props.onCommand("report.submit", {
      kind: kindNow,
      title: headline(),
      description: body(),
      window: logWindow(),
    });
  };
  const title = done
    ? "Отчёт отправлен"
    : failed
      ? "Отчёт не отправился"
      : kindNow === "bug"
        ? "Сообщить об ошибке"
        : "Предложить идею";
  return (
    <Modal
      title={title}
      colors={props.colors}
      onDismiss={close}
      footer={
        sending ? (
          <PillButton colors={props.colors} label="Отправляем…" disabled onPress={send} />
        ) : done ? (
          <Confirm colors={props.colors} label="Готово" onPress={close} />
        ) : failed ? (
          <>
            <Cancel colors={props.colors} onPress={close} />
            <Confirm colors={props.colors} label="Повторить" onPress={send} />
          </>
        ) : (
          <>
            <Cancel colors={props.colors} onPress={close} />
            <PillButton
              colors={props.colors}
              tone="accent"
              label="Отправить"
              disabled={!headline().trim()}
              onPress={send}
            />
          </>
        )
      }
    >
      {done ? (
        <>
          {note(props.colors, `Заведён тикет ${done.identifier}.`)}
          <Text class="text-[12px] leading-[18px]" style={{ color: props.colors.accent }}>
            {done.url}
          </Text>
        </>
      ) : failed ? (
        note(props.colors, failed.error)
      ) : sending ? (
        note(props.colors, "Движок собирает логи и отправляет отчёт…")
      ) : (
        <>
          <TextInput
            colors={props.colors}
            value={headline()}
            placeholder={kindNow === "bug" ? "Коротко: что случилось" : "Коротко: чего не хватает"}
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
              backgroundColor: props.colors.input ?? props.colors.raised,
              color: props.colors.foreground,
            }}
          />
          <View class="flex-row items-center" style={{ gap: 8 }}>
            <Text class="text-[12px]" style={{ color: props.colors.muted }}>
              Логи за
            </Text>
            {WINDOWS.map((option) => (
              <PillButton
                key={option.value}
                colors={props.colors}
                label={option.label}
                tone={logWindow() === option.value ? "accent" : "neutral"}
                onPress={() => logWindow.set(option.value)}
              />
            ))}
          </View>
          {note(
            props.colors,
            "Движок приложит логи за это время, версию и систему. Ни имени, ни путей в отчёте нет.",
          )}
        </>
      )}
    </Modal>
  );
}
