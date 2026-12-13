import { open, test } from "nsh/test";

test("sidebar update row follows the state signal", async () => {
  const app = await open("./sidebar.probe.tsx");
  await app.setViewport(1024, 700);
  await app.waitFor("Обновление");
  await app.press("probe-downloading");
  await app.waitFor("Загружается");
  await app.waitFor("42%");
  await app.press("probe-downloaded");
  await app.waitFor("Установить и перезапустить");
});
