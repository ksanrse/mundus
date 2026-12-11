import { open, test } from "nsh/test";

/**
 * «Доступна версия X»: the launch row under the titlebar. The demo state carries
 * a version nobody answered yet, so the row is there — and it is the Engine's
 * offer, not a page's, so it stays while the user walks the sidebar.
 */
test("the launch update follows the window, not the page", async () => {
  const app = await open("./App.tsx");
  await app.waitFor("Обновить сейчас");
  await app.press("Настройки");
  await app.waitFor("Ночные сборки");
  await app.waitFor("Обновить сейчас");
});

/**
 * «Пропустить» is one of the two answers, and it is an answer: the row leaves and
 * the Engine installs that version when Mundus quits instead of now.
 */
test("skipping leaves the launch update to the quit", async () => {
  const app = await open("./App.tsx");
  await app.waitFor("Пропустить");
  await app.press("Пропустить");
  if (app.shows("Обновить сейчас")) {
    throw new Error("the launch update asked again after «Пропустить»");
  }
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
