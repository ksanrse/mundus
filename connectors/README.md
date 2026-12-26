# Connectors

Внешние источники данных Mundus живут здесь, по одному каталогу на коннектор.
У коннектора два манифеста с разными ролями:

- `connectors/registry.json` — каталог магазина: карточка для страницы
  «Источники» (`id`, `name`, `description`, `icon`, `connection[]` со способами
  подключения: `api` с `keyFile`/`keyEnv`, файловые типы с командой `run`);
- `connectors/<id>/connector.json` — пакетный манифест, источник истины для
  runtime-установщика. Его форма — в точности Rust `ConnectorManifest`
  (runtime/crates/mundus-connectors/src/manifest.rs) без `entrySha256`:
  `{id, name, version (semver), entry, permissions[]}`. `entrySha256`
  вычисляется сборкой и в исходник не записывается. `permissions[]` перечисляет
  ровно те SDK-операции, которые вызывает entry.

CLI-обёртки вроде `scripts/hevy-import.mjs` тонкие и импортируют код из
каталога коннектора; Node-путь импорта остаётся прежним.

## In-node entry (entry.js)

Каждый коннектор дополнительно несёт `entry.js` — вариант для выполнения
внутри QuickJS-VM узла (runtime/crates/mundus-connectors). Контракт
(сверен с conn-runtime PR #392 и relay-контрактом удалённого запуска):

- один самодостаточный файл без Node API (нет `require`/`process`/`fetch`/
  `TextEncoder`; в VM нет и модульной системы — поэтому хеш id и ядро
  сходимости инлайнятся в файл и pinned тестами векторами);
- локальный запуск: глобальная `main(input)` получает `{fileName, text}`
  — сырой текст файла (CSV для Hevy, JSON экспорта для Huawei Health).
  Поля `id` в контракте НЕТ: entry его не читает. Парсинг минимальный,
  in-entry (CSV split с учётом кавычек / `JSON.parse`); полный пайплайн
  канонизации (единицы, именованные месяцы, repair причуд файла) остаётся
  Node CLI-путём — расхождения задокументированы в шапке каждого
  `entry.js`. `fileName` — только метаданные (`content.<connector>.fileName`);
- удалённый запуск (активация) не передаёт input: `main(undefined)` — или
  любой input без строкового `text` — возвращает `{status:"ready",
  connector, version}` без импорта и без вызовов SDK; активация — проверка
  здоровья, а не импорт;
- чтение только через SDK-глобал `mundus` (`mundus.objects.list`), запись
  через `mundus.objects.upsert({id, typeId, title?, props, content?})` —
  форма PR #392: хост владеет конвертом (typeVersion, createdAt/updatedAt)
  и валидирует `props` против закрытой схемы `core.workout`
  (core/crates/domain/src/type/definitions/workout.json); каждый вызов
  проверяется против `permissions[]` манифеста;
- сходимость как в `connectors/lib/converge.mjs`: повторный импорт той же
  выгрузки ничего не пишет (skip), изменённые данные обновляются под теми же
  id, чужие объекты — conflict и не трогаются. id выводятся ТОЛЬКО из
  идентичности записи компактным in-file хешем (53 бита): Hevy — момент
  старта тренировки (нормализованный ISO), Huawei — `startTimeMs` +
  `sportType`; редактируемые метаданные (название, заметки) в идентичность
  НЕ входят, поэтому переэкспорт с правками обновляет тот же объект, а не
  дублирует. id ОТЛИЧАЮТСЯ от sha256-id Node-пути — пути не смешивать для
  одного файла (каждый сходится внутри себя);
- результат импорта `main` — JSON-объект `{ok, connector, error, problems,
  counts, items}`; проблемы данных сообщаются, а не бросаются.

Живой API в in-node entry недоступен (в VM нет сети и ключа): live-импорт Hevy
остаётся Node CLI-путём (`just hevy-import --live`, `HEVY_API_KEY`), а
Huawei Health остаётся файловым источником (экспорт JSON), как и указано в
каталоге магазина. Известные расхождения in-node entry задокументированы в
шапке каждого `entry.js`.

## Каталог сейчас

- `hevy` — журнал тренировок Hevy: CSV-экспорт и live API по ключу
  (`connectors/hevy/`, docs/hevy.md);
- `huawei-health` — тренировки из JSON-экспорта Huawei Health, только файловый
  импорт, без живого подключения (connectors/huawei-health/, docs/huawei-health.md).

Общий код коннекторов живёт в `connectors/lib/`: `engine-rpc.mjs` (доступ к
Engine через lock-файл) и `converge.mjs` (сходимый импорт create/skip/update/
conflict с `expectedSnapshot`).

## Сборка (независимая, без нативной пересборки)

```bash
node scripts/build-connectors.mjs              # весь каталог
node scripts/build-connectors.mjs --connector hevy --skip-tests
node --test scripts/build-connectors.test.mjs  # тесты сборщика
```

Сборщик (`scripts/build-connectors.mjs`) принадлежит conn-pack-воркеру и по
зафиксированному контракту читает `connectors/<id>/connector.json`, подставляет
`entrySha256` собранного entry и пишет `dist/<id>/connector.json` в точной
Rust-форме рядом с payload и `integrity.json`. Он использует только node и bun
из toolchain.json — никакого Rust, никакой нативной пересборки и никакого
менеджера пакетов. Для каждого коннектора из
`registry.json` он:

1. проверяет манифест (форма записи; `api`-подключение обязано назвать
   `keyFile`/`keyEnv` — литеральный ключ в каталоге запрещён структурно, плюс
   линт на похожие на секреты строки в исходниках);
2. проверяет синтаксис каждого `.mjs`/`.js` через `node --check`;
3. транспилирует `.ts`-исходники в `.js` через `bun build` (только если они
   появились; текущие коннекторы — чистый `.mjs`);
4. гоняет тесты коннектора через `node --test`;
5. пишет `connectors/dist/<id>/`: payload (runtime-модули, без тестов),
   `manifest.json` и `integrity.json` — sha256 каждого файла payload плюс digest
   по всем хешам; и `catalog.json` в корне dist — артефакт каталога с блоком
   integrity на каждый коннектор.

`connectors/dist/` в .gitignore: коммитятся исходники, dist генерируется
сборкой. Модель целостности: install-путь runtime-воркера перед установкой
сверяет sha256 установленных файлов с `integrity.json` (и digest каталога) —
что именно установлено, доказывается хешами, а не доверием к источнику.

Тест сборщика (`scripts/build-connectors.test.mjs`) пока не вписан в justfile —
его владеет другой воркер; запускается напрямую командой выше.
