import { open, test } from "nsh/test";

test("the burger opens the window menu", async () => {
  const app = await open("./menu.probe.tsx");
  await app.setViewport(1024, 700);
  await app.waitFor("Меню");
  await app.press("Меню");
  await app.waitFor("Завершить Mundus");
  await app.screenshot("menu-open.png");
});
