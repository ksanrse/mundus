import { open, test } from "nsh/test";

test("sources lists enabled connectors and leads to the store", async () => {
  const app = await open("./connectors.probe.tsx");
  await app.setViewport(1024, 700);
  await app.waitFor("Внешние сервисы");
  await app.waitFor("Hevy");
  await app.screenshot("sources-connectors.png");
  await app.press("Перейти в магазин коннекторов");
  await app.waitFor("Магазин коннекторов");
  await app.waitFor("Все коннекторы");
  await app.screenshot("connectors-store.png");
  await app.press("Подключено");
  await app.waitFor("Сохранить ключ");
  await app.screenshot("connector-dialog.png");
});
