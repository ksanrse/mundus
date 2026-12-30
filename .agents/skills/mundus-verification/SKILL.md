---
name: mundus-verification
description: "Загружай, когда нужно доказать поведение Engine или Manager на реальном артефакте, не поднимая окна и не отбирая фокус. Headless-пробы, трейсы, логи и инспекция окна снаружи."
---

# Проверка поведения без чужого рабочего стола

Принцип: доказывай на реальном артефакте, а не на прокси. «Скомпилировалось» и
«гейт зелёный» не доказывают, что окно рисуется и кнопка работает.

## Headless-проба Manager

Окно не открывается вовсе:

```sh
cd manager/ui
MUNDUS_DATA_DIR='<временная папка>' MUNDUS_SKIP_ENGINE_BOOT=1 \
nsh test --headless App.tsx < steps.js
```

- `MUNDUS_DATA_DIR` обязателен: без него мост отладочной сборки не стартует.
- `MUNDUS_SKIP_ENGINE_BOOT=1` оставляет жизнь Engine тому, кто его поднял.

Engine для пробы поднимается отдельно:

```sh
MUNDUS_DATA_DIR='<та же папка>' MUNDUS_SKIP_SYNC=1 MUNDUS_FILE_INDEX=0 \
MUNDUS_TEST_MODE=1 MUNDUS_USAGE_TRACKER=0 \
./target/debug/mundus-engine.exe --start
```

Порты, `pid` и `auth_token` живут в `<data-dir>/engine.lock.json`.

## Инспекция окна снаружи (Windows)

Состояние HWND читается из PowerShell через `user32`/`dwmapi`: `IsWindowVisible`,
`IsIconic`, `DwmGetWindowAttribute` с `DWMWA_CLOAKED` (14), `GetWindowRect`, поиск
окна по `pid` через `EnumWindows` + `GetWindowThreadProcessId`. Готовый скрипт — в
`references/probe-recipes.md`.

## Логи

- Engine: `%APPDATA%\Mundus\logs\mundus-engine.<YYYY-MM-DD>` (JSON, по дням),
  panics в `crashes\`. `MUNDUS_DATA_DIR` меняет папку.
- Manager: лог-файла нет, только stderr. Вывод autostart уходит в
  `manager-engine-start.log` рядом с логами Engine.

## Дисциплина процессов

- Убивай только свои пробные процессы и только по `pid`, никогда по имени образа:
  `taskkill /IM Mundus.exe` убьёт и пользовательский экземпляр.
- Не поднимай окна и не отбирай фокус. Если проба требует видимого окна, это
  отдельное согласование с человеком.
