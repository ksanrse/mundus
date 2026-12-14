import { open, test } from "nsh/test";

test("the report dialog opens on press and follows the answer", async () => {
  const app = await open("./report.probe.tsx");
  await app.setViewport(1024, 700);
  await app.waitFor("Сообщить об ошибке или предложить идею");
  await app.press("Сообщить об ошибке или предложить идею");
  await app.waitFor("Отправить");
  await app.screenshot("report-dialog.png");
  await app.press("Идея");
  await app.waitFor("Коротко: чего не хватает");
  await app.type("Заголовок", "Не открывается окно");
  await app.press("Отправить");
  await app.waitFor("Отчёт отправлен");
  await app.screenshot("report-done.png");
});
