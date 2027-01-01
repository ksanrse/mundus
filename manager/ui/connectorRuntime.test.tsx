import { expect, open, test } from "nsh/test";

/**
 * The connectors runtime section headless, against the probe that simulates
 * the bridge and the system's file picker: the onCommand records the asks
 * (with a sequence number, so a repeat press is distinguishable), the probe
 * answers them into `state.connectorOp` the way the fixed contract lands
 * them, and the fake picker stages real file content. No native dialog and
 * no Rust bridge is involved — exactly the dependency the PR documents.
 *
 * Contract v2 pins: the run input is `{fileName, text}` ONLY (no `id`); a
 * no-input remote run is an availability check, never an import; a with-input
 * remote run relays the file's text verbatim (1 MiB limit, refused in the
 * rows); the dist-path install rows are dev-repository-only.
 */

const NOTE =
  "Запуск выполняется на выбранном узле: на ЭТОМ компьютере — с реальным файлом экспорта; на сопряжённом узле — проверка доступности без ввода или импорт с текстом файла (лимит 1 МБ); код и пути по P2P не передаются никогда.";
const REMOTE_NOTE =
  "Пакет берётся из собственного хранилища узла, версия должна совпасть точно; по P2P передаётся только текст данных (лимит 1 МБ), никогда код или пути.";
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

test("a local CSV import carries the raw {fileName, text} input — no id — and shows the real counts; repeat import works", async () => {
  const app = await open("./connectorRuntime.probe.tsx");
  await app.setViewport(1024, 700);
  await app.waitFor("text:probe-cmd: #1 connectors.list");
  await app.press("probe-ok");
  await app.press("probe-file-csv");
  await app.press("Выбрать CSV");
  await app.waitFor("Файл: workouts.csv");
  await app.press("Импортировать >> nth=0");
  // The exact command line proves the input is exactly {fileName, text} —
  // the id field is gone, and no sample flag exists anywhere.
  await app.waitFor("text:probe-cmd: #2 connectors.run hevy input:fileName+text");
  await app.press("probe-ok");
  await app.waitFor(COUNTS);
  // Repeat import with the same file: a new ask goes out and its answer lands.
  await app.press("Импортировать >> nth=0");
  await app.waitFor("text:probe-cmd: #3 connectors.run hevy input:fileName+text");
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
  await app.waitFor("text:probe-cmd: #2 connectors.run huawei-health input:fileName+text");
  // …and the entry's parse failure comes back in the run answer, shown in
  // the entry's own words.
  await app.press("probe-entry-error");
  await app.waitFor("text:the local node answered HTTP 500: entry: input.text is not valid JSON");
  await app.press("probe-file-json");
  await app.press("Выбрать JSON");
  await app.waitFor("Файл: motion path detail data.json");
  await app.press("Импортировать >> nth=1");
  await app.waitFor("text:probe-cmd: #3 connectors.run huawei-health input:fileName+text");
  await app.press("probe-ok");
  await app.waitFor(COUNTS);
});

test("a remote no-input run is an availability check, never an import; a with-input run is a real import on the target", async () => {
  const app = await open("./connectorRuntime.probe.tsx");
  await app.setViewport(1024, 700);
  await app.waitFor("text:probe-cmd: #1 connectors.list");
  await app.press("probe-ok");
  await app.press("Мастерская >> nth=0");
  await app.waitFor("Запуск на узле «Мастерская»");
  await app.waitFor(REMOTE_NOTE);
  // The no-input run is labeled as an availability check, not an import.
  await app.waitFor("Проверка доступности");
  await app.waitFor("без ввода: проверка доступности и прав на узле — НЕ импорт");
  await app.press("Проверить доступность");
  // The exact line proves the check carries node and version and NO input.
  await app.waitFor("text:probe-cmd: #2 connectors.run hevy node=desktop version=1.2.0");
  await app.press("probe-ready");
  // …and its answer renders as a status line, never as import counts.
  await app.waitFor("Статус: ready · hevy v1.2.0");
  // The version is confirmable: edit it and check again.
  await app.clear("Версия Hevy");
  await app.type("Версия Hevy", "2.0.0");
  await app.press("Проверить доступность");
  await app.waitFor("text:probe-cmd: #3 connectors.run hevy node=desktop version=2.0.0");
  await app.press("probe-ready");
  await app.waitFor("Статус: ready · hevy v2.0.0");
  // A with-input run is a real import on the target: the file's raw text
  // goes verbatim alongside node and version.
  await app.press("probe-file-csv");
  await app.press("Выбрать CSV");
  await app.waitFor("Файл: workouts.csv");
  await app.press("Импортировать на узел");
  await app.waitFor(
    "text:probe-cmd: #4 connectors.run hevy node=desktop version=2.0.0 input:fileName+text",
  );
  await app.press("probe-ok");
  await app.waitFor(COUNTS);
});

test("a remote file over the 1 MiB relay limit is refused with a clear error and nothing is sent", async () => {
  const app = await open("./connectorRuntime.probe.tsx");
  await app.setViewport(1024, 700);
  await app.waitFor("text:probe-cmd: #1 connectors.list");
  await app.press("probe-ok");
  await app.press("Мастерская >> nth=0");
  await app.press("probe-file-large");
  await app.press("Выбрать CSV");
  await app.waitFor("Файл: huge.csv");
  await app.press("Импортировать на узел");
  await app.waitFor("Файл «huge.csv» слишком большой для удалённого запуска: лимит 1 МБ");
  await app.waitFor("text:probe-cmd: #1 connectors.list");
});

test("a remote refusal shows the node's own error words", async () => {
  const app = await open("./connectorRuntime.probe.tsx");
  await app.setViewport(1024, 700);
  await app.waitFor("text:probe-cmd: #1 connectors.list");
  await app.press("probe-ok");
  await app.press("Мастерская >> nth=0");
  await app.press("Проверить доступность");
  await app.waitFor("text:probe-cmd: #2 connectors.run hevy node=desktop version=1.2.0");
  await app.press("probe-error");
  await app.waitFor("text:stranger: node refused the operation");
});

test("a connector not installed locally installs from the dev-repo path, honestly labeled, then imports", async () => {
  const app = await open("./connectorRuntime.probe.tsx");
  await app.setViewport(1024, 700);
  await app.waitFor("text:probe-cmd: #1 connectors.list");
  await app.press("probe-list-empty");
  await app.waitFor("Не установлен");
  // The dist-path rows are labeled dev-repository-only, not the primary path.
  await app.waitFor("Путь dist (dev-репозиторий)");
  await app.waitFor("Установка из dev-репозитория");
  await app.waitFor(
    "только для dev-сборок из репозитория: scripts/build-connectors.mjs собирает connectors/dist/<id>; в собранном приложении коннекторы предустановлены бандлом",
  );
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

test("the connector store opens cleanly and navigates into Hevy without modal duplication", async () => {
  const app = await open("./App.tsx");
  await app.setViewport(1024, 700);
  await app.press("Источники");
  await app.waitFor("Перейти в магазин коннекторов");
  await app.press("Перейти в магазин коннекторов");
  await app.waitFor("Магазин коннекторов");
  await app.waitFor("Obsidian");
  await app.waitFor("Hevy");
  expect(app.shows("Рантайм коннекторов")).toBe(false);
  await app.press("Hevy");
  await app.waitFor("API-ключ");
  await app.press("label:Назад");
  await app.waitFor("Магазин коннекторов");
});
