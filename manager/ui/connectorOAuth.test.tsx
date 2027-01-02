import { expect, open, test } from "nsh/test";

test("Connector Store opens Huawei Health with Obsidian layout and no CLI export command", async () => {
  const app = await open("./App.tsx");
  await app.setViewport(1024, 700);
  await app.press("Источники");
  await app.press("Перейти в магазин коннекторов");
  await app.waitFor("Магазин коннекторов");
  await app.press("Huawei Health");
  await app.waitFor("Аккаунт Huawei Health");
  await app.waitFor("Выбрать JSON-файл");
  expect(app.shows("cli.mjs")).toBe(false);
  expect(app.shows("JSON-экспорт")).toBe(false);
  await app.press("label:Назад");
  await app.waitFor("Магазин коннекторов");
});

test("Huawei Health OAuth page runs login, sync progress, report, reset, and file import", async () => {
  const app = await open("./connectorOAuth.probe.tsx");
  await app.setViewport(900, 720);

  await app.waitFor("Аккаунт Huawei Health");
  await app.waitFor("Выбрать JSON-файл");

  // Login transitions the row pill to green connected state and unlocks sync CTA.
  await app.press("Войти в аккаунт");
  await app.waitFor("Подключён");
  await app.waitFor("Синхронизировать данные");

  // Starting sync switches to ConnectHero + progress view.
  await app.press("Синхронизировать данные");
  await app.waitFor("Активность, тренировки, пульс, сон, SpO2, стресс · legacy-7");

  // Completing sync animates ConnectHero and reveals the numerical report.
  await app.press("probe-sync-done");
  await app.waitFor("Потоков синхронизировано");
  await app.waitFor("Замеров записано");
  await app.waitFor("Время синхронизации");

  // Reset returns to the account + dropzone view, where JSON picker dispatches importFile.
  await app.press("Назад");
  await app.waitFor("Выбрать JSON-файл");
  await app.press("Выбрать JSON-файл");
  await app.waitFor("text:cmd:connector.oauth.importFile:motion path detail data.json");

  await app.press("probe-file-done");
  await app.waitFor("Создано / обновлено / пропущено");
  await app.waitFor("12 / 2 / 1");
});
