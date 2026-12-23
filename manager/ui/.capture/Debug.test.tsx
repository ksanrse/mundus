import { open, test } from "nsh/test";

test("debug checkAnswer signal", async () => {
  const app = await open("./connectors.probe.tsx");
  await app.setViewport(1024, 700);
  await app.waitFor("Внешние сервисы");
  await app.press("Перейти в магазин коннекторов");
  await app.waitFor("Магазин коннекторов");
  await app.press("Hevy");
  await app.waitFor("Подключить Hevy");
  await app.type("API-ключ", "demo-key");
  await app.press("Проверить");
  await app.wait(400);
  const chk = app.texts().find((t) => t.includes("ok"));
  throw new Error("CHK=" + JSON.stringify(chk) + " ALL=" + JSON.stringify(app.texts()));
});
