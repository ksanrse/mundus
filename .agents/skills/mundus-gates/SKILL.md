---
name: mundus-gates
description: "Загружай, когда нужно прогнать проверки, перед push или непонятно, какой гейт покрывает изменение. Карта гейтов Mundus: just check, check-affected, check-fast, quick-check, check-manager, nsh, хуки hk и их правила."
---

# Гейты Mundus

CI на GitHub — источник истины. Локальный гейт не копия CI: часть проверок идёт
только локально, и обход хуков её никто не поймает. Полный список команд живёт в
`scripts/check-plan-commands.mjs`, правила в разделе «Проверки» корневого `AGENTS.md`.
Этот скилл не дублирует тот текст, а говорит, какой командой пользоваться.

## Какой командой пользоваться

| Задача | Команда |
| --- | --- |
| Полный гейт перед push | `just check` |
| Только изменённые файлы | `just check-affected` |
| Быстрые проверки без компиляции | `just check-fast` |
| Узкий цикл правка → проверка | `node scripts/quick-check.mjs` |
| Один крейт | `cargo check -p <crate> --all-targets` и `cargo nextest run -p <crate>` |
| Manager | `just check-manager` |
| Страницы Manager | `nsh check .` и `nsh test <file> --target windows` в `manager/ui` |

Для крейта `engine` в узком цикле добавляй
`--features package-worker-fixture,markdown-bridge-fixture`.

## Правила, которые ломают чаще всего

- Rust-тесты только через `cargo nextest`, процесс на тест. Обычный `cargo test`
  даёт ложное падение: часть тестов рассчитывает на изоляцию процессов nextest.
- `manager/` это отдельный Cargo workspace со своим `Cargo.lock`. Корневые
  `cargo`-команды его не затрагивают, для него своя команда `just check-manager`.
- Хуки ставит `hk` (`just hooks`): pre-commit гоняет быстрые проверки, pre-push
  полный гейт. Не обходи их через `--no-verify`.
- Результат гейта кешируется по хэшу дерева. После прогона не правь файлы до push,
  иначе закоммитишь непроверенное дерево.
- Локальных проверок, которых нет в CI: `check-brand`, `check-source-size`,
  `check-test-skips`, `check-layout`, `check-format`, `check-core-pin`, `test-static`.

## Чего гейт не делает

Гейт не поднимает окна и не доказывает поведение приложения. Для UI и для
поведения Engine есть отдельные скиллы: `mundus-ui` и `mundus-verification`.
Зелёный гейт не заменяет доказательство на реальном артефакте.
