import { open, test } from "nsh/test";

/**
 * The update offer lives at the bottom of the sidebar, not in a banner over
 * the page: the demo state carries a version nobody answered yet, so the blue
 * «Обновление» row is there — and it is the Engine's offer, not a page's, so
 * it stays while the user walks the sidebar.
 */
test("the sidebar update offer follows the window, not the page", async () => {
  const app = await open("./App.tsx");
  await app.waitFor("Обновление");
  await app.press("Настройки");
  await app.waitFor("Ночные сборки");
  await app.waitFor("Обновление");
});

/// The channel is a setting, and the switch shows the one the Engine holds:
/// stable unless nightly was chosen.
test("the settings page switches the update channel", async () => {
  const app = await open("./App.tsx");
  await app.press("Настройки");
  await app.waitFor("Ночные сборки");
  const switchNode = app.accessibility("Ночные сборки");
  if (switchNode?.checked !== "false") {
    throw new Error(`nightly is on for a stable channel: ${switchNode?.checked}`);
  }
  await app.press("Ночные сборки");
  if (app.accessibility("Ночные сборки")?.checked !== "true") {
    throw new Error("the switch did not move to nightly");
  }
});
