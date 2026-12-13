import { open, test } from "nsh/test";

const pages: Array<{ route: string; label: string }> = [
  { route: "server", label: "Сервер" },
  { route: "sources", label: "Источники" },
  { route: "storage", label: "Хранилище" },
  { route: "activity", label: "Активность" },
  { route: "devices", label: "Девайсы" },
  { route: "settings", label: "Настройки" },
];

for (const page of pages) {
  test(`screenshot: ${page.route}`, async () => {
    const app = await open("../App.tsx");
    await app.setViewport(1024, 854);
    if (page.route !== "server") {
      await app.press(page.label);
    }
    await app.screenshot(`${page.route}.png`);
  });
}
