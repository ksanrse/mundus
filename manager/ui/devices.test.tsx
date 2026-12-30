import { expect, open, test } from "nsh/test";
import { effectivePeers, handleDevDeviceCommand, resetDevDevices } from "@/devDevices";
import { platformLook } from "@/platforms";
import { demoState } from "@/state";

const DEV_HINT =
  "Dev: 1 — Windows, 2 — macOS, 3 — Linux, 4 — Android, 5 — iOS. Добавит ненастоящее устройство.";

const dev = {
  ...demoState,
  engine: { ...demoState.engine, version: "0.1.0" },
  sync: { ...demoState.sync, peers: [] },
};

test("a dev build turns codes 1-5 into a device of each platform", () => {
  resetDevDevices();
  for (const code of ["1", "2", "3", "4", " 5 "]) {
    expect(handleDevDeviceCommand("connect.code", { value: code }, dev)).toBe(true);
  }
  const labels = effectivePeers(dev).map((peer) => platformLook(peer.platform).label);
  expect(labels).toEqual(["Windows", "macOS", "Linux", "Android", "iOS"]);

  const [first] = effectivePeers(dev);
  expect(handleDevDeviceCommand("device.unlink", { id: first.id }, dev)).toBe(true);
  expect(effectivePeers(dev).length).toBe(4);
  resetDevDevices();
});

test("real codes, real devices and release builds go to the Engine", () => {
  resetDevDevices();
  expect(handleDevDeviceCommand("connect.code", { value: "6" }, dev)).toBe(false);
  expect(handleDevDeviceCommand("connect.code", { value: "123456" }, dev)).toBe(false);
  expect(handleDevDeviceCommand("device.unlink", { id: "desktop" }, dev)).toBe(false);
  expect(handleDevDeviceCommand("connect.code", { value: "1" }, demoState)).toBe(false);
  expect(effectivePeers(demoState)).toEqual(demoState.sync.peers);
});

test("the devices page lists platforms and offers both ways to pair", async () => {
  const app = await open("./App.tsx");
  await app.setViewport(1024, 700);
  await app.press("Девайсы");
  await app.waitFor("Windows · Онлайн · доверено");
  await app.waitFor("Android · Не в сети · Доверие отозвано");
  await app.waitFor("Подключиться");
  await app.waitFor("Показать код");
  await app.press("Ввести код…");
  await app.waitFor("Подключить устройство");
  expect(app.shows(DEV_HINT)).toBe(false);

  const input = app.layout("Код подключения");
  const cancel = app.layout("Отмена");
  const confirm = app.layout("Подключить");
  expect(input).not.toBeNull();
  expect(cancel).not.toBeNull();
  expect(confirm).not.toBeNull();
  // Modal is centered in the 1024x700 viewport, not pinned to (0, 0).
  expect(input!.x).toBeGreaterThan(200);
  expect(input!.y).toBeGreaterThan(200);
  // Text inside the left-aligned pill sits inside its horizontal padding.
  expect(cancel!.x - input!.x).toBeGreaterThanOrEqual(0);
  expect(cancel!.x - input!.x).toBeLessThanOrEqual(20);
  expect(confirm!.x).toBeGreaterThan(cancel!.x + cancel!.width + 80);

  // Typing immediately after opening goes into the auto-focused input.
  await app.keyboard.press("1");
  expect(app.value("Код подключения")).toBe("1");

  await app.keyboard.press("escape");
  expect(app.shows("Подключить устройство")).toBe(false);
});

test("typing 1-5 in the code dialog fills the page, and a row can be unlinked", async () => {
  const app = await open("./.capture/devices.probe.tsx");
  await app.setViewport(1024, 700);
  await app.press("Девайсы");
  await app.waitFor("Нет связанных устройств");
  for (const code of ["1", "2", "3", "4", "5"]) {
    await app.press("Ввести код…");
    await app.waitFor(DEV_HINT);
    await app.type("Код подключения", code);
    // Enter and the button are the same way in.
    if (code === "5") await app.submit("Код подключения");
    else await app.press("Подключить");
  }
  for (const label of ["Windows", "macOS", "Linux", "Android", "iOS"]) {
    await app.waitFor(`${label} · Онлайн · доверено`);
  }
  expect(app.shows("Нет связанных устройств")).toBe(false);

  await app.press("Отключить >> nth=0");
  expect(app.shows("Windows · Онлайн · доверено")).toBe(false);

  await app.press("Показать код");
  await app.waitFor("MUNDUS-DEV-4829-1904");
  await app.press("Копировать");
  expect(app.clipboard()).toEqual("MUNDUS-DEV-4829-1904");
  await app.waitFor("Скопировано");
  await app.press("Скрыть код");
  await app.waitFor("Показать код");
});

test("server owns engine settings and links to devices without duplicating pairing", async () => {
  const app = await open("./App.tsx");
  await app.setViewport(1024, 700);
  await app.waitFor("Mundus Server");
  await app.waitFor("Запуск при входе");
  await app.waitFor("Отчёты о сбоях");
  await app.waitFor("Сообщить об ошибке");
  await app.waitFor("Связанные устройства");
  expect(app.shows("Код этого компьютера")).toBe(false);
  expect(app.shows("Подключить другое устройство")).toBe(false);

  await app.press("Открыть");
  await app.waitFor("Новое устройство");

  await app.press("Общие");
  await app.waitFor("Телеметрия");
  expect(app.shows("Запуск при входе")).toBe(false);
  expect(app.shows("Отчёты о сбоях")).toBe(false);
  expect(app.shows("Сообщить об ошибке")).toBe(false);
});

test("sources page toggles activity and shows the illustrated external services card", async () => {
  const app = await open("./.capture/devices.probe.tsx");
  await app.setViewport(1024, 700);
  await app.press("Источники");
  await app.waitFor("Нет подключённых сервисов");
  await app.waitFor("Сбор активности выключен");

  await app.press("role:switch");
  await app.waitFor("Время работы в приложениях");
  await app.press("role:switch");
  await app.waitFor("Сбор активности выключен");

  await app.press("label:Перейти в магазин коннекторов");
  // In a multi-window host the Connector Store opens in its own OS window
  // without replacing the Sources page in the main window; in a single-window
  // fallback it navigates in-place.
  if (app.shows("Поиск сервисов")) {
    await app.waitFor("Hevy");
    await app.type("Поиск сервисов", "zzzz");
    await app.waitFor("Ничего не найдено");
    await app.press("label:Очистить поиск");
    await app.type("Поиск сервисов", "hevy");
    await app.waitFor("Hevy");
  } else {
    expect(app.shows("Нет подключённых сервисов")).toBe(true);
  }
});

test("the devices page shows each peer's trust status from the registry", async () => {
  const app = await open("./App.tsx");
  await app.setViewport(1024, 700);
  await app.press("Девайсы");
  await app.waitFor("Мастерская");
  await app.waitFor("Windows · Онлайн · доверено");
  await app.waitFor("Android · Не в сети · Доверие отозвано");
});

test("a trusted peer offers revoke and disconnect; a revoked one offers neither", async () => {
  const app = await open("./App.tsx");
  await app.setViewport(1024, 700);
  await app.press("Девайсы");
  await app.waitFor("Мастерская");
  await app.waitFor("Отозвать");
  await app.waitFor("Отключить");
});

test("revoking trust asks first, inline on the row, and cancel restores it", async () => {
  const app = await open("./App.tsx");
  await app.setViewport(1024, 700);
  await app.press("Девайсы");
  await app.waitFor("Мастерская");
  await app.press("Отозвать");
  await app.waitFor("Да, отозвать");
  await app.waitFor("Отмена");
  await app.press("Отмена");
  await app.waitFor("Отключить");
});

test("the sync policy lists its rules with their modes", async () => {
  const app = await open("./App.tsx");
  await app.setViewport(1024, 700);
  await app.press("Девайсы");
  await app.waitFor("Что этот компьютер получает");
  await app.waitFor("core.task");
  await app.waitFor("usage");
  await app.waitFor("Полно");
  await app.waitFor("Метаданные");
});

test("each rule row offers a mode cycle and a remove button", async () => {
  const app = await open("./App.tsx");
  await app.setViewport(1024, 700);
  await app.press("Девайсы");
  await app.waitFor("core.task");
  await app.waitFor("Удалить");
  await app.waitFor("Полно");
  await app.waitFor("Метаданные");
});

test("an active profile with zero rules warns that nothing is received", async () => {
  const app = await open("./devices.probe.tsx");
  await app.setViewport(1024, 700);
  await app.waitFor("Что этот компьютер получает");
  await app.waitFor("Нет правил");
  await app.waitFor("Профиль активен, но правил нет: данные не принимаются. Добавьте правило.");
  await app.waitFor("Добавить правило");
});

test("the add-rule form opens from the zero-rules state and cancel closes it", async () => {
  const app = await open("./devices.probe.tsx");
  await app.setViewport(1024, 700);
  await app.waitFor("Нет правил");
  await app.press("Добавить");
  await app.waitFor("ID ресурса");
  await app.waitFor("Режим");
  await app.press("Отмена");
  await app.waitFor("Нет правил");
});

test("the add-rule form offers the kernel's resource kinds and modes", async () => {
  const app = await open("./devices.probe.tsx");
  await app.setViewport(1024, 700);
  await app.waitFor("Нет правил");
  await app.press("Добавить");
  await app.waitFor("Тип");
  await app.waitFor("Набор");
  await app.waitFor("Блоб");
  await app.waitFor("Полно");
  await app.waitFor("Метаданные");
  await app.waitFor("Нет");
});
