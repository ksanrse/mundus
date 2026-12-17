---
name: mundus-verification
description: "Загружай, когда нужно доказать поведение Engine или Manager на реальном артефакте, не поднимая окна и не отбирая фокус. Оффскрин-пробы, трейсы, логи и инспекция окна снаружи."
---

# Проверка поведения без чужого рабочего стола

Принцип: доказывай на реальном артефакте, а не на прокси. «Скомпилировалось» и
«гейт зелёный» не доказывают, что окно рисуется и кнопка работает.

## Оффскрин-проба Manager

Окно паркуется за пределами desktop, трейсы печатаются в stderr:

```sh
MUNDUS_DATA_DIR='<временная папка>' \
MUNDUS_SKIP_ENGINE_BOOT=1 \
MUNDUS_STARTUP_TRACE=1 \
MUNDUS_MANAGER_OFFSCREEN=1 \
MUNDUS_WINDOW_TITLE='Probe <имя>' \
./manager/target/debug/manager.exe
```

- `MUNDUS_MANAGER_OFFSCREEN=1` паркует окно в точке `-20000,-20000`.
- `MUNDUS_WINDOW_TITLE` обязателен для пробы. Без него `reveal_existing` находит
  уже запущенный экземпляр, показывает его окно и завершает процесс с кодом 0,
  так что проба молча не происходит.
- `MUNDUS_STARTUP_TRACE=1` печатает boot-трейс и номера отрисованных кадров.
  По ним видно, рисуется окно вообще или застыло после старта.
- `MUNDUS_SKIP_ENGINE_BOOT=1` оставляет жизнь Engine тому, кто его поднял.

Engine для пробы поднимается отдельно:

```sh
MUNDUS_DATA_DIR='<та же папка>' MUNDUS_SKIP_SYNC=1 MUNDUS_FILE_INDEX=0 \
MUNDUS_TEST_MODE=1 MUNDUS_USAGE_TRACKER=0 \
./target/debug/mundus-engine.exe --start
```

Порты, `pid` и `auth_token` живут в `<data-dir>/engine.lock.json`.

## Инспекция окна снаружи

Состояние HWND читается из PowerShell через `user32`/`dwmapi`: `IsWindowVisible`,
`IsIconic`, `DwmGetWindowAttribute` с `DWMWA_CLOAKED` (14), `GetWindowRect`, поиск
окна по `pid` через `EnumWindows` + `GetWindowThreadProcessId`. Готовый скрипт и
объяснение, что означает каждый флаг для отрисовки, в `references/probe-recipes.md`.

## Логи

- Engine: `%APPDATA%\Mundus\logs\mundus-engine.<YYYY-MM-DD>` (JSON, по дням),
  panics в `crashes\`. `MUNDUS_DATA_DIR` меняет папку.
- Manager: лог-файла нет, только stderr. Вывод autostart уходит в
  `manager-engine-start.log` рядом с логами Engine.

## Дисциплина процессов

- Убивай только свои пробные процессы и только по `pid`, никогда по имени образа:
  `taskkill /IM manager.exe` убьёт и пользовательский экземпляр.
- Не поднимай окна и не отбирай фокус. Если проба требует видимого окна, это
  отдельное согласование с человеком.
