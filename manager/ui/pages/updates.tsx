import { signal, Text, View } from "nsh";
import { PillButton } from "../nsh-ui";
import type { PageProps } from "../commands";
import type { ManagerState } from "../state";
import { Cancel, Confirm } from "../modal";

/** Версия, чьё сообщение о запуске человек закрыл на этот сеанс: сам вопрос
 * Engine не изменился, ответ — «позже». */
export const updatePromptClosed = signal("");

/**
 * «Доступна версия X» — сообщение о запуске: строка под заголовком окна, потому
 * что она нужна на любой странице, а не только на «Сервере». Два ответа и ни
 * одного третьего: «Обновить сейчас» скачивает и ставит одним нажатием,
 * «Пропустить» оставляет установку Engine на выход. Само не ставится ничего.
 *
 * Обычная функция, не компонент: хост сравнивает props ребёнка по идентичности,
 * а Engine правит один объект состояния на месте — граница компонента оставила
 * бы на экране прошлый ответ (так же, как в `updateAction`).
 */
export function UpdateBanner(props: PageProps) {
  const updates = props.state().updates;
  if (updates.state !== "available" || !updates.newVersion) return null;
  // `deferred` — это и есть «Пропустить»: Engine поставит версию при выходе,
  // переспрашивать про неё — ровно то, от чего человек отказался.
  if (updates.deferred || updatePromptClosed() === updates.newVersion) return null;
  const version = updates.newVersion;
  const close = () => updatePromptClosed.set(version);
  return (
    <View
      class="w-full flex-row items-center border-b px-4 py-2"
      style={{
        gap: 12,
        borderColor: props.colors.border,
        backgroundColor: props.colors.card,
      }}
    >
      <View class="flex-1 flex-col" style={{ gap: 1 }}>
        <Text style={{ fontSize: 13, fontWeight: "500", color: props.colors.foreground }}>
          {`Доступна версия ${version}`}
        </Text>
        <Text style={{ fontSize: 12, color: props.colors.muted }}>
          «Пропустить» поставит её, когда Mundus закроется
        </Text>
      </View>
      <Cancel
        colors={props.colors}
        label="Пропустить"
        onPress={() => {
          close();
          props.onCommand("updates.skip");
        }}
      />
      <Confirm
        colors={props.colors}
        label="Обновить сейчас"
        onPress={() => {
          close();
          props.onCommand("updates.installNow");
        }}
      />
      <View
        onPress={close}
        role="button"
        accessibilityLabel="Скрыть сообщение об обновлении"
        class="h-6 w-6 items-center justify-center rounded-md"
        hoverStyle={{ backgroundColor: props.colors.background }}
      >
        <Text style={{ fontSize: 13, color: props.colors.muted }}>✕</Text>
      </View>
    </View>
  );
}

/** The update card's one button: check, download, or install. Nothing is
 * downloaded without this press.
 *
 * A plain function, not a component: the host compares a child component's props
 * by identity, and the Engine patches one state object in place — a component
 * boundary here would keep the first button on screen after the state moved. */
export function updateAction(props: PageProps & { updates: ManagerState["updates"] }) {
  const { updates } = props;
  if (updates.percent > 0 && updates.percent < 100) {
    return (
      <Text
        style={{ fontSize: 12.5, color: props.colors.muted }}
      >{`${Math.round(updates.percent)}%`}</Text>
    );
  }
  // Ready to install with or without a version label: the Engine has the
  // package, and the subtitle says so. Green, because the one button the header
  // has is this one — `PillButton` carries no success tone of its own.
  if (updates.canInstall) {
    return (
      <View
        onPress={() => props.onCommand("updates.install")}
        role="button"
        accessibilityLabel="Установить"
        hoverStyle={{ opacity: 0.9 }}
        class="items-center justify-center rounded-full"
        style={{
          paddingLeft: 8,
          paddingRight: 8,
          paddingTop: 4,
          paddingBottom: 4,
          backgroundColor: props.colors.success,
        }}
      >
        <Text
          style={{
            fontSize: 13,
            lineHeight: 15,
            fontWeight: "500",
            color: props.colors.background,
          }}
        >
          Установить
        </Text>
      </View>
    );
  }
  if (updates.newVersion) {
    return (
      <PillButton
        colors={props.colors}
        tone="accent"
        label="Скачать"
        onPress={() => props.onCommand("updates.download")}
      />
    );
  }
  return (
    <PillButton
      colors={props.colors}
      label="Проверить"
      onPress={() => props.onCommand("updates.check")}
    />
  );
}

export function updateSubtitle(updates: ManagerState["updates"]): string {
  if (updates.percent > 0 && updates.percent < 100)
    return `Загружается · ${Math.round(updates.percent)}%`;
  if (updates.deferred)
    return updates.newVersion
      ? `Версия ${updates.newVersion} поставится при выходе`
      : "Обновление поставится при выходе";
  if (updates.canInstall)
    return updates.newVersion
      ? `Версия ${updates.newVersion} готова к установке`
      : "Обновление готово к установке";
  if (updates.newVersion) return `Доступна версия ${updates.newVersion}`;
  if (updates.state === "checking") return "Проверяем…";
  if (updates.state === "error") return "Не удалось проверить обновления";
  return "Установлена последняя версия";
}
