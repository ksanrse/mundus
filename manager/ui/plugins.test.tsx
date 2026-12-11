import { open, test } from "nsh/test";
import { statusLine } from "./pages/plugin-rows";
import { hasNewer } from "./pages/plugins";
import { demoState } from "./state";

/**
 * «Обновить»: the page that offers an update, and what it says while one runs.
 * A test opens the app without a host — the pages then read the demo state, so
 * what an update answers is checked where the row decides it (`statusLine`,
 * `hasNewer`) rather than by opening a page with another state.
 */
test("an installed plugin with a newer release offers «Обновить»", async () => {
  const app = await open("./App.tsx");
  await app.press("Плагины");
  // The pill is the promise: it exists only because the registry named a
  // version the install does not have.
  await app.waitFor("Обновить");
  await app.press("Диктовка");
  await app.waitFor("Запускать при входе");
  await app.waitFor("Показывать иконку в строке меню");
  await app.waitFor("Показывать иконку в Dock");
  await app.waitFor("Модели распознавания (общий пул Mundus + Hex)");
  await app.waitFor("Выбрана");
  await app.waitFor("Скачать и выбрать");
  await app.press("Все модели");
  await app.waitFor("GGUF");
  await app.waitFor("Silero VAD (системная)");
  await app.press("Удалить");
  await app.waitFor("Удалить модель?");
  await app.press("Отмена");
});

test("the press waits on the Engine instead of offering itself again", async () => {
  const app = await open("./App.tsx");
  // A window wide enough for a row's subtitle: the default viewport clips it, and
  // that line is where the row says what it is doing.
  await app.setViewport(1024, 700);
  await app.press("Плагины");
  await app.press("Обновить");
  // An install downloads for minutes: the row has to say so, and the button
  // must not take a second press while the first is still running.
  await app.waitFor("Обновление…");
  if (app.enabled("Обновление…")) {
    throw new Error("a press that is already downloading can be pressed again");
  }
  await app.waitFor("Версия 0.5.2 · запущен · обновление…");
});

test("a failed install says why on the row it was pressed on", () => {
  const plugin = demoState.plugins.installed[0];
  const line = statusLine(plugin, "0.5.3", {
    state: "failed",
    error: "Engine не отвечает",
  });
  // The Engine's own words stay on the page: the Manager's log is not where a
  // user looks for a press that did not land.
  if (!line.includes("Engine не отвечает")) {
    throw new Error(`a refused install reads as «${line}»`);
  }
  if (!line.includes("Версия")) {
    throw new Error(`the row dropped the version it still runs: «${line}»`);
  }
});

test("a finished install has nothing left to offer", () => {
  const plugin = demoState.plugins.installed[0];
  // The reload after a successful install is what makes this state: the install
  // is on the release the registry names, so the row offers no press and says
  // the version it now runs.
  if (hasNewer("0.5.3", "0.5.3")) {
    throw new Error("a plugin is offered its own version as an update");
  }
  if (statusLine(plugin, undefined, undefined).includes("обновление")) {
    throw new Error("an answered install still reads as one in flight");
  }
  if (hasNewer(plugin.version, undefined) || hasNewer(plugin.version, "")) {
    throw new Error("an unanswered registry check counts as an update");
  }
  if (!hasNewer(plugin.version, "0.5.3")) {
    throw new Error("a newer release is not offered as an update");
  }
});
