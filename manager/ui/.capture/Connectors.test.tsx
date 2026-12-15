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
  // The tiles: the connectors, and the one asking for what is missing.
  await app.waitFor("Hevy");
  await app.waitFor("Чего-то не хватает?");
  await app.wait(400);
  await app.screenshot("connectors-store.png");

  await app.press("Hevy");
  await app.waitFor("Сохранить ключ");
  await app.screenshot("connector-dialog.png");
  await app.press("Отмена");
  await app.waitFor("Магазин коннекторов");

  await app.press("Назад");
  await app.waitFor("Внешние сервисы");
  await app.wait(400);
  await app.screenshot("sources-back.png");
});
