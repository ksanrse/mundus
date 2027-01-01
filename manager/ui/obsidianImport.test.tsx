import { expect, open, test } from "nsh/test";

test("Sources page and Connector Store navigate to Obsidian and back in the same shell", async () => {
  const app = await open("./App.tsx");
  await app.setViewport(1024, 700);
  await app.press("Источники");
  expect(app.shows("На этом компьютере")).toBe(false);
  await app.press("Перейти в магазин коннекторов");
  await app.waitFor("Магазин коннекторов");
  await app.press("Obsidian");
  await app.waitFor("Выбрать папку");
  await app.press("label:Назад");
  await app.waitFor("Магазин коннекторов");
});

test("Obsidian wizard walks through vault, journal, periodic placement and report", async () => {
  const app = await open("./obsidianImport.probe.tsx");
  await app.setViewport(900, 720);

  // Step 1: discovered vaults above pick-folder card, green selected state, manual Continue
  await app.waitFor("DemoVault");
  await app.waitFor("Выбрать папку");
  await app.press("Выбрать");
  await app.waitFor("Выбрано");
  await app.press("Продолжить");

  // Step 2: journal detection, maybe-journal section, periodic notes
  await app.waitFor("Дневник");
  expect(app.shows("Заметки")).toBe(false);
  await app.waitFor("Не распознано как дневник, но похоже (2)");
  await app.waitFor("Месячные заметки (1)");

  // Enable periodic monthly notes as journal and pick start-of-month placement.
  await app.press("Считать дневником: Месячные заметки");
  await app.waitFor("В начало месяца");
  await app.waitFor("В конец месяца");
  await app.press("В начало месяца");

  // Step 3: import execution & complete numerical report (AVIF step skipped).
  await app.press("Импортировать");
  await app.waitFor("Создано / обновлено / без изменений");
  await app.waitFor("4 / 0 / 0");
  await app.waitFor("text:run:journal=1;monthly=start");
  await app.waitFor("Неразрешённые ссылки (оставлены текстом без скобок): 1");
  await app.press("Показать");
  await app.waitFor("Заметки/Идеи.md → [[Отсутствующая]]");
  expect(app.shows("Заметки/Идеи.md → [[Отсутствующая]]")).toBe(true);
});
