# AGENTS.md — cortex

Cortex — это Mundus Engine (`runtime/`), встроенное ядро данных Mundus Core (`core/`),
Manager (`manager/`) и упаковка/релизы (`desktop/`). Atlas получает данные через API Engine.
Продуктовые границы описаны в `docs/product.md`. Основная платформа — Windows.
macOS собирается и проверяется в CI, Linux годится для разработки Engine (docs/linux-dev.md).

## Карта

- `runtime/` — крейт `engine` (бинарь `mundus-engine`): Engine API
  (`/v1/rpc`, WebSocket), учёт активности, апдейтер, трей.
  Подкрейты: `runtime/crates/{engine-base,engine-indexes,
  pe-version-info}`. Mundus Core работает внутри процесса: `runtime/src/mundus_core_host.rs`.
- `core/crates/kernel/` — Rust + SQLite, контракт и инварианты в
  `core/crates/kernel/AGENTS.md` и `docs/{kernel,sync,write-boundary}.md`.
- `manager/` — Manager: крейт `manager` на GPUI-хосте NSH (`nsh-platform-gpui`),
  страницы — TSX в `manager/ui/`; `nsh build` собирает их в
  `manager/ui/bundle.js`, который лежит в репозитории и вшивается в exe
  (`include_str!`), поэтому свежий клон собирается без `nsh`. Отдельный Cargo
  workspace со своим `Cargo.lock`, корневой `cargo`-команды его не затрагивают.
- `desktop/` — скрипты установщика (NSIS), релизный BOM и публикация;
  headless-сервер на трёх платформах: Linux (`desktop/install-linux.sh`,
  `desktop/server/mundus-server.service`,
  `desktop/scripts/build-server-tarball.mjs`, контракт — `docs/linux-server.md`),
  macOS (`desktop/install-macos-server.sh`, контракт — `docs/macos-server.md`),
  Windows (`desktop/install-windows-server.ps1`,
  `desktop/scripts/build-server-zip-windows.mjs`, контракт — `docs/windows-server.md`).
- `scripts/` — локальный гейт (`check-*.mjs`), `dev.mjs`; `docs/` — решения и
  замеры (`docs/experiments/` — журнал измерений, не правила).

- Dev loop: `./dev-watch.sh engine` / `./dev-watch.sh manager` (stops the installed Engine first; crates come from crates.io — no local checkout to point at); whole stack: `pwsh ../dev-stack.ps1`.
- Logs: Engine `%APPDATA%\Mundus\logs\mundus-engine.<YYYY-MM-DD>` (JSON, daily; `MUNDUS_DATA_DIR` overrides; panics in `crashes\`); Manager has no log file (stderr only; dev stack tees to `../.dev-logs/manager.log`; Engine autostart output goes to `%APPDATA%\Mundus\logs\manager-engine-start.log`).

## Границы

- Приложения не ходят в ОС и в базу сами: микрофон, хоткеи, вставка текста,
  ключи API и запись в SQLite принадлежат Engine (или автономному
  `mundus-server` на своём каталоге данных — никогда обоим на один каталог;
  `docs/exocortex.md`, `docs/write-boundary.md`). Новая
  возможность для приложения — это новая операция Engine, а не обход.

## Запуск

`just` — единственная точка входа. Менеджера пакетов нет: `.mjs`-скрипты
запускает `node`, форматирует `bun fmt`. Для работы нужны `just`, `node`,
`bun` (версия из `toolchain.json`) и `cargo`.

```text
just                             # список команд
just check                       # полный гейт
just dev                         # собрать Engine и запустить Manager на нём
node scripts/dev.mjs --engine-only    # только Engine
node scripts/dev.mjs --data-dir DIR   # общий MUNDUS_DATA_DIR (по умолчанию <tmp>/mundus-dev)
```

Для правок интерфейса запускай `just demo`: Manager и демо-Engine на своей папке
данных (`%TEMP%\mundus-demo\<n>`), профиль установленного приложения
(`%APPDATA%\Mundus`, `%LOCALAPPDATA%\Mundus`) не открывается, а несколько копий
живут рядом — `node scripts/demo.mjs --instance 2`, `--reset`, `--no-seed`,
`--help`. Страницы демо всегда живые: `nsh dev --server-only` отдаёт их по
WebSocket (порт 8790), и сохранённый TSX перерисовывается сразу — та же схема, что
в демо-цикле Atlas. Без тулчейна демо остаётся на вшитом бандле, а он пересобирается
перед сборкой: Manager вшивает `manager/ui/bundle.js` в exe через `include_str!`,
и именно устаревший вшитый бандл выглядит как «у меня ничего не изменилось».
`just dev` вшитый бандл тоже пересобирает, но dev-сервер не поднимает — он нужен
для работы против настоящего Engine на настоящих данных.

Проверяя интерфейс, не трогай рабочий стол: окна не поднимай, фокус не отбирай,
курсор не двигай — человек может быть в игре или в чужой работе. Тесты гоняй
только headless: `nsh test` без флага `--target` окно не открывает, а любой
`--target` поднимает видимое окно на этой машине и требует отдельного
согласования с человеком. Смотреть страницу — headless-прогоном `nsh test`,
пробой с `MUNDUS_MANAGER_OFFSCREEN=1` или `PrintWindow` с содержимого окна;
снимать экран (`CopyFromScreen`) и брать фокус нельзя. Запускать `just demo` /
`just dev` (они открывают окно) — только когда человек за машиной не занят.

Manager запускает Engine сам, но уже живой Engine в той же папке данных
переиспользуется как есть, поэтому после правок в `runtime/` останови старый
(его `pid` лежит в `<data-dir>/engine.lock.json`). Watch-цикл без Manager:
`./dev-watch.sh engine` (пересборка+запуск Engine на сохранении) и
`./dev-watch.sh manager` (Manager на крейтах из crates.io); `--dry-run`
печатает команду. Версии Rust, Node, `just` и `bun`
берутся из `toolchain.json`; `rust-toolchain.toml` из него генерируется
(`node scripts/check-toolchain.mjs --write`).

## Путь в `main`

- Обычные правки идут прямо в `main` после локальной проверки задетого.
- Крупные и рискованные (синхронизация, хранение данных, обновление, выпуск) —
  через PR с зелёным CI.
- Красный `main` чинится сразу: следующей правкой или откатом.
- `--no-verify`, `HK=0` и force-push запрещены.
- `gh pr merge --auto` не использовать: обязательных проверок на GitHub нет,
  он сливает сразу, не дожидаясь CI.

## Проверки

CI на GitHub запускается на каждый PR и на push в `main` и является
источником истины. Локальный гейт — не копия CI: часть проверок (см. ниже)
идёт только локально.

- `.github/workflows/ci.yml`: job `lint` (Ubuntu: rustfmt обоих workspace,
  actionlint, `cargo deny check bans`, `check-dep-pins`, версии тулчейна;
  advisories не блокируют) и job `check` на Windows и macOS (clippy с
  `-D warnings`, сборка, тесты Engine через nextest, clippy/тесты/сборка
  Manager, нативные хелперы macOS). `installer-smoke.yml` собирает и реально
  запускает установщик (на PR — при правках установщика, и перед ночным
  релизом); `nightly-release.yml` публикует релиз в 21:00 UTC.
- Только локально (в CI их нет, обход хуков никто не поймает): `check-brand`,
  `check-source-size`, `check-test-skips`, `check-layout`, `check-format`,
  `check-core-pin`, `test-static`, сборка рантайма (`runtime-staging`).
  Не обходи хуки.
- Workflows можно и нужно править, когда они расходятся с реальностью;
  `actionlint` в CI проверяет синтаксис, actions закреплены по SHA.
- `just check` — полный локальный гейт (список в
  `scripts/check-plan-commands.mjs`); `just check-affected` — только по
  изменённым файлам (планировщик при сомнении выбирает полный прогон).
  Результат кешируется по хэшу дерева: после прогона не правь файлы до push.
- Хуки ставит `hk` (`just hooks`): pre-commit гоняет только быстрые проверки,
  pre-push — только то, что задето пушем (тесты изменённых крейтов и тех, кто
  от них зависит; `Cargo.lock`, конфигурация сборки и workflow — полный гейт).
  Так же отбирает тесты CI на PR; на push в `main` — весь набор Rust, а класс
  изменений считается от последнего зелёного CI (`scripts/check-plan-base.mjs`).
  Файл хуков — `hk.pkl`. Не обходи их через `--no-verify`.
- Rust-тесты идут через `cargo nextest` (нужна версия из
  `.config/nextest.toml`), по процессу на тест, утечка дочернего процесса — это
  падение. Тесты не должны писать в пользовательский `%TEMP%`: раннер
  выдаёт каждому прогону свой временный каталог.
- Узкий цикл правка → проверка: `node scripts/quick-check.mjs` (крейты по
  `git status`; `--check-only`, `--files …`, фильтр nextest позиционно) или
  `cargo check -p <crate> --all-targets` и `cargo nextest run -p <crate>`. Manager: `just check-manager`. Перед push проверь задетое: `just check-affected`.
- Линкер и флаги кодогенерации держи в `.cargo/config.toml`, не в
  `RUSTFLAGS`: тогда кеш сборки общий у всех рабочих копий.

## Правила кода

- Мёртвый код удаляй сразу, вместе с тестами, которые только его и проверяют.
  Не прячь его через `#[allow(dead_code)]`, `-A` в командной строке или
  «пока не подключено»: история остаётся в git. Исключений в clippy нет — чини
  код. Единственный источник политики линтов: `[workspace.lints]` в корневом
  `Cargo.toml` (`unwrap_used` и `unreachable` — deny; `panic`, `todo`,
  `unimplemented` — warn) плюс `cargo clippy -- -D warnings`. Точечный
  `#[allow(clippy::…)]` на элементе допустим только с причиной рядом.
  В `manager/` таблицы `[lints]` нет, там действует один `-D warnings`.
- Размер файла: больше 300 строк — предупреждение, больше 500 — ошибка
  (`scripts/check-source-size.mjs`). Список `GRANDFATHERED` только сокращается.
- Заголовки коммитов и PR — на английском в формате Conventional Commits
  (`feat(scope): description`, breaking — `feat!:`). CI проверяет PR title;
  правила — `docs/conventional-commits.md`.
- Нельзя `#[ignore]` без причины и тест, который «проходит» ранним `return`
  при провалившейся подготовке (`scripts/check-test-skips.mjs`).
- Имя продукта — Mundus. Упоминания `kosmos`/`kepler` допустимы только с
  пометкой `MIGRATION(KOS-267)` или в `scripts/brand-allowlist.json`
  (`just check-fast`, `docs/brand-legacy-identifiers.md`).
- Зависимости: общие версии заданы один раз в `[workspace.dependencies]`;
  точные и pre-release пины записаны в `ALLOWED` в
  `scripts/check-dep-pins.mjs`; новые дубликаты версий ловит `deny.toml`
  (убрал дубликат — удали его `skip` в том же PR). `Cargo.lock` коммитится,
  CI собирает с `--locked`. Версии `gpui`/`gpui-component`/`gpui-base` в
  Manager должны совпадать с Atlas: две версии gpui в
  одной сборке — ошибка типов, поднимай их вместе.
- Схема данных Mundus Core меняется добавлением по умолчанию; разовая перезапись
  объектов разрешается только по явному согласованию для конкретной задачи, в
  транзакции и с бэкапом `ark.db` (`core/crates/kernel/AGENTS.md`);
  любая запись в синхронизируемые данные обновляет версию синхронизации
  (`core/crates/kernel/AGENTS.md`).

## Релиз

Релиз выпускается только с согласия владельца.
Версия и BOM выводятся из коммита, руками их не пишут; `main` релизит ночной
workflow. Не меняй версию, не создавай теги и не публикуй релизы без прямой
просьбы. Подробности — в `README.md` и `desktop/DEV.md`.
