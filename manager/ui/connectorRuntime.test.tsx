import { expect, open, test } from "nsh/test";

/**
 * The connectors runtime section headless, against the probe that simulates
 * the bridge and the system's file picker: the onCommand records the asks
 * (with a sequence number, so a repeat press is distinguishable), the probe
 * answers them into `state.connectorOp` the way the fixed contract lands
 * them, and the fake picker stages real file content. No native dialog and
 * no Rust bridge is involved — exactly the dependency the PR documents.
 */

const NOTE =
  "Запуск выполняется на выбранном узле: на ЭТОМ компьютере — с реальным файлом экспорта, на сопряжённом узле — по id и точной версии из его собственного хранилища; код, пути и файлы на удалённый узел не передаются.";
const REMOTE_NOTE =
  "Пакет берётся из собственного хранилища узла, версия должна совпасть точно; код, пути и файлы не передаются. Ввод файла удалённый запуск в этот срез не входит.";
const COUNTS = "Импортировано: 3 · Обновлено: 1 · Пропущено: 2";
const COUNTS_2 = "Импортировано: 5 · Обновлено: 0 · Пропущено: 1";

test("the section asks the installed list on mount and shows the node picker", async () => {
  const app = await open("./connectorRuntime.probe.tsx");
  await app.setViewport(1024, 700);
  await app.waitFor("text:probe-cmd: #1 connectors.list");
  await app.press("probe-ok");
  await app.waitFor("Установлен · v1.2.0");
  await app.waitFor("Установлен · v0.4.0 · только экспорт — живого API нет");
  await app.waitFor("Узел запуска");
  await app.waitFor("Этот ПК");
  await app.waitFor("Мастерская");
  await app.waitFor("Pixel 9");
});

test("a local CSV import carries the picked file's real content and shows the real counts; repeat import works", async () => {
  const app = await open("./connectorRuntime.probe.tsx");
  await app.setViewport(1024, 700);
  await app.waitFor("text:probe-cmd: #1 connectors.list");
  await app.press("probe-ok");
  await app.press("probe-file-csv");
  await app.press("Выбрать CSV");
  await app.waitFor("Файл: workouts.csv");
  await app.press("Импортировать >> nth=0");
  // The exact command line proves the input is the fixed raw contract —
  // {fileName, text, id?} with the file name as the deterministic seed —
  // and no sample flag anywhere.
  await app.waitFor(
    "text:probe-cmd: #2 connectors.run hevy input:fileName+id+text seed=workouts.csv",
  );
  await app.press("probe-ok");
  await app.waitFor(COUNTS);
  // Repeat import with the same file: a new ask goes out and its answer lands.
  await app.press("Импортировать >> nth=0");
  await app.waitFor(
    "text:probe-cmd: #3 connectors.run hevy input:fileName+id+text seed=workouts.csv",
  );
  await app.press("probe-ok-2");
  await app.waitFor(COUNTS_2);
});

test("an import with no file picked is refused, and nothing is sent", async () => {
  const app = await open("./connectorRuntime.probe.tsx");
  await app.setViewport(1024, 700);
  await app.waitFor("text:probe-cmd: #1 connectors.list");
  await app.press("probe-ok");
  await expect(app.press("Импортировать >> nth=0")).rejects.toMatchObject({
    code: "ERR_NSH_TEST_DISABLED",
  });
  await app.waitFor("text:probe-cmd: #1 connectors.list");
});

test("a bad export file goes out as raw text and the entry's parse failure shows honestly; a real file imports", async () => {
  const app = await open("./connectorRuntime.probe.tsx");
  await app.setViewport(1024, 700);
  await app.waitFor("text:probe-cmd: #1 connectors.list");
  await app.press("probe-ok");
  await app.press("probe-file-bad-json");
  await app.press("Выбрать JSON");
  // Raw content only — the UI never pre-parses (the entry does), so the
  // file is accepted and sent as text…
  await app.waitFor("Файл: broken.json");
  await app.press("Импортировать >> nth=1");
  await app.waitFor(
    "text:probe-cmd: #2 connectors.run huawei-health input:fileName+id+text seed=broken.json",
  );
  // …and the entry's parse failure comes back in the run answer, shown in
  // the entry's own words.
  await app.press("probe-entry-error");
  await app.waitFor("text:the local node answered HTTP 500: entry: input.text is not valid JSON");
  await app.press("probe-file-json");
  await app.press("Выбрать JSON");
  await app.waitFor("Файл: motion path detail data.json");
  await app.press("Импортировать >> nth=1");
  await app.waitFor(
    "text:probe-cmd: #3 connectors.run huawei-health input:fileName+id+text seed=motion path detail data.json",
  );
  await app.press("probe-ok");
  await app.waitFor(COUNTS);
});

test("a remote activation relays node + exact version only — no input, no path — and shows the answer", async () => {
  const app = await open("./connectorRuntime.probe.tsx");
  await app.setViewport(1024, 700);
  await app.waitFor("text:probe-cmd: #1 connectors.list");
  await app.press("probe-ok");
  await app.press("Мастерская >> nth=0");
  await app.waitFor("Запуск на узле «Мастерская»");
  await app.waitFor(REMOTE_NOTE);
  await app.press("Активировать");
  // The exact line proves the relay carries node and version and nothing
  // else — no input keys, no path.
  await app.waitFor("text:probe-cmd: #2 connectors.run hevy node=desktop version=1.2.0");
  await app.press("probe-ok");
  await app.waitFor(COUNTS);
  // The version is confirmable: edit it and activate again.
  await app.clear("Версия Hevy");
  await app.type("Версия Hevy", "2.0.0");
  await app.press("Активировать");
  await app.waitFor("text:probe-cmd: #3 connectors.run hevy node=desktop version=2.0.0");
  // A remote activation answers a ready/status response, not an import.
  await app.press("probe-ready");
  await app.waitFor("Статус: ready · hevy v2.0.0");
});

test("a remote refusal shows the node's own error words", async () => {
  const app = await open("./connectorRuntime.probe.tsx");
  await app.setViewport(1024, 700);
  await app.waitFor("text:probe-cmd: #1 connectors.list");
  await app.press("probe-ok");
  await app.press("Мастерская >> nth=0");
  await app.press("Активировать");
  await app.waitFor("text:probe-cmd: #2 connectors.run hevy node=desktop version=1.2.0");
  await app.press("probe-error");
  await app.waitFor("text:stranger: node refused the operation");
});

test("a connector not installed locally installs from the labeled dist path, then imports", async () => {
  const app = await open("./connectorRuntime.probe.tsx");
  await app.setViewport(1024, 700);
  await app.waitFor("text:probe-cmd: #1 connectors.list");
  await app.press("probe-list-empty");
  await app.waitFor("Не установлен");
  await app.waitFor("Путь dist");
  await app.press("Установить >> nth=0");
  await app.waitFor("text:probe-cmd: #2 connectors.install connectors/dist/hevy");
  await app.press("probe-ok");
  // The install ok enqueues a list refresh; answering it shows the run rows.
  await app.waitFor("text:probe-cmd: #3 connectors.list");
  await app.press("probe-ok");
  await app.waitFor("Установлен · v1.2.0");
  await app.waitFor("Выбрать CSV");
});

test("the labels say where execution happens, Hevy's key state is honest, Huawei is export-only", async () => {
  const app = await open("./connectorRuntime.probe.tsx");
  await app.setViewport(1024, 700);
  await app.waitFor("text:probe-cmd: #1 connectors.list");
  await app.press("probe-ok");
  await app.waitFor(NOTE);
  // The demo state carries a stored Hevy key; clearing it must say so.
  await app.waitFor("сохранён — живая проверка доступна в диалоге подключения");
  await app.press("probe-key-off");
  await app.waitFor("не задан — живая проверка невозможна; импорт файла ключа не требует");
  await app.press("probe-key-on");
  await app.waitFor("сохранён — живая проверка доступна в диалоге подключения");
  await app.waitFor("Установлен · v0.4.0 · только экспорт — живого API нет");
});

test("the connectors page carries the runtime section", async () => {
  const app = await open("./App.tsx");
  await app.setViewport(1024, 700);
  await app.press("Источники");
  await app.waitFor("Перейти в магазин коннекторов");
  await app.press("Перейти в магазин коннекторов");
  await app.waitFor("Магазин коннекторов");
  await app.waitFor("Рантайм коннекторов");
  await app.waitFor("Узел запуска");
  await app.waitFor("Этот ПК");
  await app.waitFor("Установить");
});
