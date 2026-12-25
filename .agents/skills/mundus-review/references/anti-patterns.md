# Антипаттерны и известный долг для ревью

## Антипаттерны из ohmyrust и BeautifulRust

Источники: https://github.com/agnogad/ohmyrust (24 статические правила аудита,
например `PROD_UNWRAP`, `MUTEX_ACROSS_AWAIT`, `BROAD_ALLOW_SUPPRESSION`,
`TRIVIAL_WAIVER_REASON`, `WEAK_SAFETY_COMMENT`) и
https://github.com/morganlinton/BeautifulRust (skill `rust-review` и graders в
`skills/rust-best-practices/evals/`).

На что смотреть в диффе:

- `.unwrap()`/`.expect()` вне тестов: у нас `unwrap_used = "deny"`, так что такое
  не должно компилироваться без точечного allow с причиной.
- Удержание `std::sync::MutexGuard` через `.await` и блокирующие вызовы
  (`std::fs`, `std::thread::sleep`) внутри `async fn`.
- Широкие подавления `#[allow]` без причины или с тривиальной причиной
  («temporary», «noise»). Причина должна объяснять, почему код legitimately
  нарушает правило.
- `unsafe` без комментария `// SAFETY:` с инвариантом, а не с пересказом кода.
- Bool-параметры функции: читаются плохо на вызове, вместо них enum или два метода.
- Незаметно теряющие касты (`as` вместо `TryFrom`) в таймстампах и размерах.
- `dbg!` и print-отладка, уехавшие в production-путь.
- Клонирование для борьбы с borrow checker вместо перестройки владения.

## Известный долг репозитория

Ревью должно замечать его и не увеличивать:

- `GRANDFATHERED` в `scripts/check-source-size.mjs`: `runtime/src/main.rs`,
  `runtime/src/usage_tracker/mod.rs`, `runtime/src/engine_control.rs`. Новые
  файлы туда не добавляются, список только сокращается.
- Страница Devices ходит в операцию `get_sync_snapshot`, которую Engine отвергает
  как unknown variant. Валидная операция `devices.snapshot`. Дефект известен,
  отдельного PR ещё нет.
- Таблицы `integration_credential_envelopes` и `authorized_nodes` в схеме Mundus Core
  без кода, который их заполняет: задел под сквозное шифрование credentials.
- Вендорный патч `vendor/gpui-fast-windows` с `[patch.crates-io]` в
  `manager/Cargo.toml`: временная мера до апстрим-релиза с фиксом кадра.
- Открытые PR на момент написания: репейнт окна и кнопка «Скачать» на странице
  «Сервер». Сверяйся с актуальным списком перед ревью.
