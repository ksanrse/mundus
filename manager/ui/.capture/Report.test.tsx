import { open, test } from "nsh/test";

test("the atlas report dialog opens, submits and shows the ticket", async () => {
  const app = await open("./report.probe.tsx");
  await app.setViewport(1024, 700);
  await app.waitFor("Сообщить об ошибке");
  await app.press("Сообщить об ошибке");
  await app.waitFor("Отправить");
  await app.screenshot("report-dialog.png");
  await app.type("Описание", "Окно не открывается после обновления");
  await app.press("Журнал за период");
  await app.waitFor("24 часа");
  await app.screenshot("report-select.png");
  await app.press("24 часа");
  await app.press("Отправить");
  await app.waitFor("Готово: тикет MND-1.");
  await app.screenshot("report-done.png");
});
