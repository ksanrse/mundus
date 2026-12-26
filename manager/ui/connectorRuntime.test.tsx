import { open, test } from "nsh/test";

/**
 * The connectors runtime section headless, against the probe that simulates
 * the bridge: the onCommand records the asks, the probe answers them into
 * `state.connectorOp` the way the fixed contract lands them. The bridge
 * commands are the bridge worker's slice — the probe stands in for that
 * dispatch, which is exactly the dependency the PR documents.
 */

test("the section asks the installed list on mount and shows versions", async () => {
  const app = await open("./connectorRuntime.probe.tsx");
  await app.setViewport(1024, 700);
  await app.waitFor("text:probe-cmd: connectors.list");
  await app.press("probe-ok");
  await app.waitFor("Установлен · v1.2.0");
  await app.waitFor("Запустить");
  await app.waitFor("Не установлен · только экспорт — живого API нет");
});

test("install-and-run chains install then run with the sample input", async () => {
  const app = await open("./connectorRuntime.probe.tsx");
  await app.setViewport(1024, 700);
  await app.waitFor("text:probe-cmd: connectors.list");
  await app.press("probe-list-empty");
  await app.waitFor("Не установлен · живая проверка требует API-ключ");
  await app.press("Установить и запустить >> nth=0");
  await app.waitFor("text:probe-cmd: connectors.install connectors/dist/hevy");
  await app.press("probe-ok");
  await app.waitFor("text:probe-cmd: connectors.run hevy");
  await app.press("probe-ok");
  await app.waitFor('Результат: {"imported":3}');
  await app.waitFor("text:probe-cmd: connectors.list");
});

test("an install refusal shows the node's own error words", async () => {
  const app = await open("./connectorRuntime.probe.tsx");
  await app.setViewport(1024, 700);
  await app.waitFor("text:probe-cmd: connectors.list");
  await app.press("probe-list-empty");
  await app.press("Установить и запустить >> nth=0");
  await app.waitFor("text:probe-cmd: connectors.install connectors/dist/hevy");
  await app.press("probe-error");
  await app.waitFor("connector package failed integrity check");
});

test("the labels say execution is local and Huawei is export-only", async () => {
  const app = await open("./connectorRuntime.probe.tsx");
  await app.setViewport(1024, 700);
  await app.waitFor(
    "Установка и запуск выполняются на ЛОКАЛЬНОМ узле этой машины — удалённый запуск по P2P в этот срез не входит. Dist собирается командой scripts/build-connectors.mjs.",
  );
  await app.waitFor("Не установлен · только экспорт — живого API нет");
});

test("the connectors page carries the runtime section", async () => {
  const app = await open("./App.tsx");
  await app.setViewport(1024, 700);
  await app.press("Источники");
  await app.waitFor("Перейти в магазин коннекторов");
  await app.press("Перейти в магазин коннекторов");
  await app.waitFor("Магазин коннекторов");
  await app.waitFor("Локальный рантайм коннекторов");
  await app.waitFor("Установить и запустить");
  await app.waitFor("Не установлен · только экспорт — живого API нет");
});
