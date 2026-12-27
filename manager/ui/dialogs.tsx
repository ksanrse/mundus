import { View, signal } from "nsh";
import { Input } from "nsh/base";
import type { ApplicationTheme } from "@/nsh-ui";
import { Cancel, Confirm, Modal, note } from "@/modal";
import type { CommandArgs } from "@/commands";

export const confirmStop = signal(false);
export const confirmInstall = signal(false);
export const restoreId = signal("");
export const connectOpen = signal(false);
const connectCode = signal("");

export function AppDialogs(props: {
  colors: ApplicationTheme;
  /** A dev build also takes 1–5 for a pretend device (`devDevices.ts`). */
  dev: boolean;
  onDispatch: (name: string, args?: CommandArgs) => void;
}) {
  const connect = (code: string) => {
    connectOpen.set(false);
    connectCode.set("");
    props.onDispatch("connect.code", { value: code });
  };
  return (
    <>
      {confirmStop() ? (
        <Modal
          title="Остановить Mundus?"
          colors={props.colors}
          onDismiss={() => confirmStop.set(false)}
          footer={
            <>
              <Cancel colors={props.colors} onPress={() => confirmStop.set(false)} />
              <Confirm
                colors={props.colors}
                tone="danger"
                label="Остановить"
                onPress={() => {
                  confirmStop.set(false);
                  props.onDispatch("server.stop");
                }}
              />
            </>
          }
        >
          {note(
            props.colors,
            "Atlas потеряет связь с этим компьютером до следующего запуска. Данные останутся на месте.",
          )}
        </Modal>
      ) : null}

      {confirmInstall() ? (
        <Modal
          title="Установить обновление?"
          colors={props.colors}
          onDismiss={() => confirmInstall.set(false)}
          footer={
            <>
              <Cancel colors={props.colors} onPress={() => confirmInstall.set(false)} />
              <Confirm
                colors={props.colors}
                label="Установить"
                onPress={() => {
                  confirmInstall.set(false);
                  props.onDispatch("updates.install");
                }}
              />
            </>
          }
        >
          {note(
            props.colors,
            "Mundus закроется, поставит новую версию и запустится снова. Это займёт около минуты.",
          )}
        </Modal>
      ) : null}

      {restoreId() ? (
        <Modal
          title="Восстановить копию?"
          colors={props.colors}
          onDismiss={() => restoreId.set("")}
          footer={
            <>
              <Cancel colors={props.colors} onPress={() => restoreId.set("")} />
              <Confirm
                colors={props.colors}
                tone="danger"
                label="Восстановить"
                onPress={() => {
                  const id = restoreId();
                  restoreId.set("");
                  props.onDispatch("backups.restore", { id });
                }}
              />
            </>
          }
        >
          {note(
            props.colors,
            `База заменится копией ${restoreId()}. Всё, что записано после неё, пропадёт.`,
          )}
        </Modal>
      ) : null}

      {connectOpen() ? (
        <Modal
          title="Подключить устройство"
          colors={props.colors}
          onDismiss={() => connectOpen.set(false)}
          footer={
            <>
              <Cancel colors={props.colors} onPress={() => connectOpen.set(false)} />
              <View class="flex-1" />
              <Confirm
                colors={props.colors}
                label="Подключить"
                onPress={() => connect(connectCode())}
              />
            </>
          }
        >
          {note(
            props.colors,
            "Откройте Mundus на другом устройстве, покажите там код и введите его здесь.",
          )}
          <Input
            autoFocus
            value={connectCode()}
            placeholder="Код подключения"
            accessibilityLabel="Код подключения"
            onChange={(event: { value: string }) => connectCode.set(event.value)}
            onSubmit={(event: { text: string }) => connect(event.text)}
            class="h-8 rounded-[10px] px-2.5 text-[13px]"
            style={{
              backgroundColor: props.colors.input ?? props.colors.raised,
              color: props.colors.foreground,
            }}
          />
          {props.dev
            ? note(
                props.colors,
                "Dev: 1 — Windows, 2 — macOS, 3 — Linux, 4 — Android, 5 — iOS. Добавит ненастоящее устройство.",
              )
            : null}
        </Modal>
      ) : null}
    </>
  );
}
