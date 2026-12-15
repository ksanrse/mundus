import { open, test } from "nsh/test";

test("the connector store renders and the connect dialog opens", async () => {
  const app = await open("./connectors.probe.tsx");
  await app.setViewport(1024, 700);
  await app.waitFor("Внешние сервисы");
  await app.waitFor("Hevy");
  await app.screenshot("connectors-store.png");
  await app.press("Подключить");
  await app.waitFor("Сохранить ключ");
  await app.screenshot("connector-dialog.png");
});
