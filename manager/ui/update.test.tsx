import { expect, open, test } from "nsh/test";
import { demoState } from "@/state";
import { groupSmallParts } from "@/pages/storageBackups";
import {
  channelFromStored,
  effectiveUpdates,
  handleDevUpdateCommand,
  isDevBuild,
  lastCheckedLabel,
  resetDevUpdateSim,
  updateNoticeVisible,
} from "@/updateModel";

test("dev builds stay idle until checked, then offer synthetic 99.0.0 per channel", async () => {
  resetDevUpdateSim();
  const devStable = {
    ...demoState,
    engine: { ...demoState.engine, version: "0.1.0" },
    settings: { ...demoState.settings, updateChannel: "stable" },
  };
  expect(isDevBuild(devStable)).toBe(true);
  expect(isDevBuild(demoState)).toBe(false);
  expect(effectiveUpdates(devStable).state).toBe("up_to_date");
  expect(updateNoticeVisible(effectiveUpdates(devStable))).toBe(false);

  expect(handleDevUpdateCommand("updates.check", devStable)).toBe(true);
  expect(effectiveUpdates(devStable).state).toBe("checking");
  await new Promise((resolve) => setTimeout(resolve, 420));
  expect(effectiveUpdates(devStable).state).toBe("available");
  expect(effectiveUpdates(devStable).newVersion).toBe("99.0.0-dev");
  expect(updateNoticeVisible(effectiveUpdates(devStable))).toBe(true);

  const devNightly = {
    ...devStable,
    settings: { ...devStable.settings, updateChannel: "nightly" },
  };
  resetDevUpdateSim();
  handleDevUpdateCommand("updates.check", devNightly);
  await new Promise((resolve) => setTimeout(resolve, 420));
  expect(effectiveUpdates(devNightly).newVersion).toBe("99.0.0-nightly");
  resetDevUpdateSim();
});

test("update model formats relative Russian check times and sanitises channels", () => {
  const now = 1_700_000_000_000;
  expect(lastCheckedLabel(null, now)).toBe("Проверка ещё не выполнялась.");
  expect(lastCheckedLabel(now - 20_000, now)).toBe("Проверено только что.");
  expect(lastCheckedLabel(now - 60_000, now)).toBe("Проверено 1 минуту назад.");
  expect(lastCheckedLabel(now - 3 * 60_000, now)).toBe("Проверено 3 минуты назад.");
  expect(lastCheckedLabel(now - 5 * 60_000, now)).toBe("Проверено 5 минут назад.");
  expect(lastCheckedLabel(now - 2 * 3_600_000, now)).toBe("Проверено 2 часа назад.");
  expect(channelFromStored("nightly")).toBe("nightly");
  expect(channelFromStored("stable")).toBe("stable");
  expect(channelFromStored("unknown")).toBe("stable");
});

/**
 * The update offer lives in Atlas's bottom-right corner capsule (`UpdateNotice`),
 * not in the sidebar: it follows the window across pages and can be dismissed.
 */
test("the corner update notice follows the window across pages", async () => {
  const app = await open("./App.tsx");
  await app.setViewport(1024, 700);
  await app.waitFor("Доступна версия 0.10.27");
  await app.press("Общие");
  await app.waitFor("Канал обновлений");
  await app.waitFor("Доступна версия 0.10.27.");
});

/// The channel is chosen from the Stable / Nightly dropdown inside the Updates
/// card, matching Atlas's Settings layout.
test("the settings page switches the update channel via dropdown", async () => {
  const app = await open("./App.tsx");
  await app.press("Общие");
  await app.waitFor("Канал обновлений");
  await app.waitFor("Stable");
  await app.press("Канал обновлений");
  await app.waitFor("Nightly");
  await app.press("Nightly");
  await app.waitFor("Nightly");
});

/// Settings switches use Atlas's pill toggle and stay interactive.
test("the settings page toggles switches", async () => {
  const app = await open("./App.tsx");
  await app.press("Общие");
  await app.waitFor("Способности");
  await app.waitFor("Сбор активности выключен");
  await app.press("role:switch");
  await app.waitFor("Время работы в приложениях — хранится только на этом устройстве");
});

/// The top titlebar carries back/forward history navigation.
test("the titlebar navigates back and forward through visited pages", async () => {
  const app = await open("./App.tsx");
  await app.press("Общие");
  await app.waitFor("Канал обновлений");
  await app.press("label:Назад");
  await app.waitFor("Движок");
  await app.press("label:Вперёд");
  await app.waitFor("Канал обновлений");
});

/// Visiting Activity must not trap navigation to other sidebar pages.
test("navigating from Activity to other pages keeps working", async () => {
  const app = await open("./App.tsx");
  await app.setViewport(1024, 700);
  await app.press("Активность");
  await app.waitFor("Приложения");
  await app.press("Общие");
  await app.waitFor("Канал обновлений");
  await app.press("Сервер");
  await app.waitFor("Движок");
});

/// Pressing the corner notice's close button dismisses it immediately.
test("pressing close dismisses the corner update notice", async () => {
  const app = await open("./App.tsx");
  await app.setViewport(1024, 700);
  await app.waitFor("Доступна версия 0.10.27");
  await app.press("label:Скрыть уведомление");
  expect(app.shows("Доступна версия 0.10.27")).toBe(false);
});

/// Tiny storage segments fold into one expandable «Другое» bucket.
test("the settings page selects an app icon variant", async () => {
  const app = await open("./App.tsx");
  await app.setViewport(1024, 700);
  await app.press("Общие");
  await app.waitFor("Иконка приложения");
  await app.waitFor("Динамическая");
  await app.press("label:Светлая");
  await app.press("label:Тёмная");
  await app.press("label:Цветная");
  await app.press("label:Mundus");
});

test("storage folds small segments into Другое", () => {
  const grouped = groupSmallParts([
    { id: "database", label: "База данных", description: "", bytes: 57_000_000, size: "57 МБ" },
    { id: "backups", label: "Резервные копии", description: "", bytes: 17_000_000, size: "17 МБ" },
    { id: "logs", label: "Журналы", description: "", bytes: 8_400_000, size: "8.4 МБ" },
    {
      id: "apps",
      label: "Индекс приложений",
      description: "",
      bytes: 209_000,
      size: "209 КБ",
      cleanable: true,
    },
    {
      id: "files",
      label: "Индекс файлов",
      description: "",
      bytes: 50_000,
      size: "50 КБ",
      cleanable: true,
    },
  ]);
  expect(grouped.map((p) => p.id)).toEqual(["database", "backups", "logs", "other"]);
  expect(grouped[3].label).toBe("Другое");
  expect(grouped[3].detail?.length).toBe(2);
});

/// Every sidebar entry must switch the visible page, and navigating back works.
test("clicking every sidebar entry switches pages", async () => {
  const app = await open("./App.tsx");
  await app.setViewport(1024, 700);
  await app.press("Общие");
  await app.waitFor("Канал обновлений");
  await app.press("Девайсы");
  await app.waitFor("Связанные устройства");
  await app.press("Источники");
  await app.waitFor("Внешние сервисы");
  await app.press("Хранилище");
  await app.waitFor("База данных");
  await app.press("Активность");
  await app.waitFor("Приложения");
  await app.press("Сервер");
  await app.waitFor("Движок");
});
