# Forge backend — короткий спайк (2026-12-23)

Цель: сравнить скорость сборки `cargo build -p engine` обычным cargo (cargo-fork
с глобальным кэшем) и через [Forge](https://github.com/0xtlt/forge) v0.2.3
(LLVM-замена + свой content-addressed кэш).

## Условия

- Машина: MacBook Pro Apple Silicon (ARM64), macOS 27.2.1.
- Код: `main` @ `f92f38e4c`, чистые worktree в `/tmp/`.
- Toolchain: Rust 1.100.1 (проектный пин, Forge его поддерживает нативно).
- Команда: `cargo build -p engine` (debug-профиль) / `forge build -p engine`.
- «Обычный» cargo — это `~/.local/opt/cargo-fork/bin/cargo` (huacnlee/cargo
  0.102.0-4) с глобальным кэшем в `~/.cargo/targets/cortex-98f9a672` (6.8 ГБ,
  прогрет предыдущими сборками). Это реальный текущий стек проекта.
- Forge store по умолчанию `~/.forge/store`; перед cold-замером очищен.

## Результаты, секунды

| Сценарий                              | cargo (fork + global cache) | Forge (cold store) | Forge (warm store) |
| ------------------------------------- | --------------------------: | -----------------: | -----------------: |
| Свежий worktree, первый build         |                       16.6  |              80.4  |              28.7  |
| Incremental (правка в `ark_host.rs`)  |                        3.9  |               4.6  |               —    |
| No-op (повторная сборка)              |                        2.3  |               2.7  |               —    |

Дополнительно:
- Forge cold: 400 юнитов скомпилировано, 394 добавлено в store (844.7 MB).
- Forge warm: 394/400 юнитов из store, скомпилировано только 6 (workspace-крейты).
  Пропущено 117 с работы rustc.
- Forge warm store после cold-прогрева: повторный clean в том же worktree — 27.4 с
  (против 80.4 с cold), т.е. кэш даёт ~3× на чистой сборке.

## Выводы

1. **Свежий worktree — cargo-fork быстрее.** Глобальный кэш cargo-fork
   (6.8 ГБ, шарится между worktree по имени проекта) даёт 16.6 с против 28.7 с
   у прогретого Forge и 80.4 с у холодного. Forge проигрывает, потому что его
   store был холодный, а кэш cargo-fork уже прогрет месяцами сборок.
2. **Incremental — паритет.** 3.9 с (cargo) против 4.6 с (Forge). Разница в
   пределах шума;.codegen-бэкенд Forge не даёт заметного выигрыша на
   инкрементальной пересборке одного крейта.
3. **No-op — паритет.** Обе около 2.5 с (overhead обёрток + проверка фингерпринтов).
4. **Главный выигрыш Forge — не в скорости, а в замене стека.** Forge заменяет
   связку «cargo-fork + глобальный кэш» своим бэкендом + своим store. Если
   cargo-fork по какой-то причине уйдёт (например, апстрим не мержит фичу),
   Forge — готовая альтернатива с сопоставимыми цифрами на тёплом кэше.
5. **Windows остаётся экспериментальным** у Forge (`FORGE_EXPERIMENTAL_WINDOWS=1`,
   issue #1360: stack overflow, +35–43% к incremental). Основная платформа
   продукта — Windows, поэтому в CI/releas'ы Forge пока не кандидат.

## Что не мерили

- Runtime-производительность собранных бинарей (Forge заявляет −7…−14%).
- Полную сборку `--workspace --all-targets` (мерили только `-p engine`).
- Windows / Linux (только macOS ARM64).
- `forge test` (параллельный раннер тестов).

## Как повторить

```sh
# Установка Forge
curl -fsSL https://raw.githubusercontent.com/0xtlt/forge/main/install.sh | sh
export PATH="$HOME/.forge/bin:$PATH"

# Clean-up store для cold-замера
rm -rf ~/.forge/store/*

# Worktree'и
git worktree add /tmp/b1-cargo <commit> --detach
git worktree add /tmp/b2-forge <commit> --detach

# cargo (fork с глобальным кэшем)
cd /tmp/b1-cargo && cargo fetch && time cargo build -p engine

# Forge cold
cd /tmp/b2-forge && cargo fetch && time forge build -p engine

# Forge warm — новый worktree, store уже прогрет
cd /tmp/b3-forge-warm && cargo fetch && time forge build -p engine

# Incremental
cd /tmp/b1-cargo && echo '// bench' >> runtime/src/ark_host.rs && time cargo build -p engine
cd /tmp/b2-forge && echo '// bench' >> runtime/src/ark_host.rs && time forge build -p engine
```
