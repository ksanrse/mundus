# Connectors

Внешние источники данных Mundus живут здесь, по одному каталогу на коннектор.
Каталог коннектора содержит его код; манифест коннектора — его запись в
`registry.json`:

- `id`, `name`, `description`, `icon` — карточка в магазине коннекторов (страница «Источники»);
- `connection[]` — способы подключения. `type: "api"` — ключ в поле и сохранение
  локально (`keyFile` в data dir, `keyEnv` для CLI); `type: "csv"` и другие
  файловые/offline-типы — импорт командой (`run`). Веб-скрапинг-connector
  объявляет `type: "scrape"` и описывает, что парсит.

`registry.json` перечисляет каталоги коннекторов; страница «Источники» читает
манифесты оттуда. Отдельного файла манифеста в каталоге коннектора нет — сборка
материализует запись в `manifest.json` внутри собранного payload. CLI-обёртки
вроде `scripts/hevy-import.mjs` тонкие и импортируют код из каталога коннектора.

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

Сборщик использует только node и bun из toolchain.json — никакого Rust, никакой
нативной пересборки и никакого менеджера пакетов. Для каждого коннектора из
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
