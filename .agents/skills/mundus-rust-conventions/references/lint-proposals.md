# Кандидаты в `[workspace.lints]` из ohmyrust и BeautifulRust

Это предложение, а не действующая политика. Действующая политика живёт в
`[workspace.lints]` корневого `Cargo.toml` и в `clippy.toml`. Любой пункт ниже
применяется отдельным PR с прогоном полного гейта и оценкой шума.

Источники:
- ohmyrust, `skills/ohmyrust/assets/lints.toml` и `skills/ohmyrust/assets/clippy.toml`:
  https://github.com/agnogad/ohmyrust
- BeautifulRust, `lints/lints.toml` и `lints/clippy.toml`:
  https://github.com/morganlinton/BeautifulRust

## Кандидаты

| Линт | Уровень | Источник | Зачем нам |
| --- | --- | --- | --- |
| `await_holding_lock` | deny | ohmyrust | Engine асинхронный на tokio; удержание `std::sync::MutexGuard` через `.await` это классический агентский баг |
| `undocumented_unsafe_blocks` | warn | оба | Каждый `unsafe` с комментарием `// SAFETY:` |
| `allow_attributes_without_reason` | deny | ohmyrust | Закрепляет линтом правило AGENTS.md «allow только с причиной» |
| `dbg_macro` | deny | оба | Отладочный мусор не должен уезжать в main |
| `cast_possible_truncation`, `cast_sign_loss` | warn | оба | Таймстампы и размеры в Engine полны преобразований |
| `fn_params_excessive_bools` + `max-fn-params-bools = 0` в `clippy.toml` | warn | BeautifulRust | Bool-параметр нечитаем на вызове; вместо него enum или два метода |
| `missing_debug_implementations` | warn | оба | Публичные типы с Debug проще логировать |
| `redundant_clone`, `clone_on_ref_ptr` | warn | BeautifulRust | Видимые дешёвые клоны вместо скрытых |
| `expect_used` | warn | BeautifulRust | У нас `unwrap_used` уже deny, а `expect` пока не ограничен; перед применением прогнать и оценить шум |

## Уже покрыто, не дублировать

- `unwrap_used = "deny"`, `unreachable = "deny"`, `unused_must_use = "deny"`,
  `panic`/`todo`/`unimplemented` как `warn` уже стоят в `[workspace.lints]`.
- «allow только с причиной» уже правило AGENTS.md; линт выше просто закрепляет его.
- BeautifulRust предлагает `#[expect(..., reason = "...")]` вместо `#[allow]`
  (нужен rust 1.81+). Тулчейн репозитория новее, так что переход возможен,
  но это отдельное решение, а не часть этого списка.
