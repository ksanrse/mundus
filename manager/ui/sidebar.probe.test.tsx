import { open, test } from "nsh/test";

test("corner update notice follows the state signal", async () => {
  const app = await open("./sidebar.probe.tsx");
  await app.setViewport(1024, 700);
  await app.waitFor("Доступна версия 0.10.27");
  await app.press("probe-downloading");
  await app.waitFor("Скачиваем обновление… 42%");
  await app.press("probe-downloaded");
  await app.waitFor("Версия 0.10.27 готова");
  await app.waitFor("Перезапустить");
});
