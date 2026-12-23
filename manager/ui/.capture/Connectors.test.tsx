import { open, test } from "nsh/test";

test("sources lists enabled connectors and leads to the store", async () => {
  const app = await open("./connectors.probe.tsx");
  await app.setViewport(1024, 700);
  await app.waitFor("Внешние сервисы");
  await app.waitFor("Hevy");
  await app.screenshot("sources-connectors.png");

  await app.press("Перейти в магазин коннекторов");
  await app.waitFor("Магазин коннекторов");
  // The store's frame: the column has slid away, and the window's chrome
  // stays — the burger never leaves, and the way back stands beside it.
  await app.waitFor("Меню");
  await app.waitFor("Назад");
  // The tiles: one connector, filling the row, with its «Подключено» chip.
  await app.waitFor("Hevy");
  await app.waitFor("Подключено");
  await app.wait(400);
  await app.screenshot("connectors-store.png");

  await app.press("Hevy");
  await app.waitFor("Подключить Hevy");
  await app.waitFor("Где взять API-ключ");
  // A stored key shows masked and read-only; the pencil unlocks the field.
  await app.waitFor("••••••••");
  await app.press("Изменить ключ");
  await app.type("API-ключ", "demo-key");
  await app.press("Проверить");
  await app.waitFor("Сохранить ключ");
  await app.press("Сохранить ключ");
  await app.waitFor("Готово");
  await app.screenshot("connector-dialog.png");
  await app.press("Готово");
  await app.waitFor("Магазин коннекторов");

  await app.press("Назад");
  await app.waitFor("Внешние сервисы");
  await app.wait(400);
  await app.screenshot("sources-back.png");
});
