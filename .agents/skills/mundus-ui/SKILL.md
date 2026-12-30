---
name: mundus-ui
description: "Загружай, когда меняешь страницы Manager в manager/ui или окно Manager. Сборка NSH, hot reload, демо-инстансы и железное правило не трогать чужой рабочий стол."
---

# Работа с UI Manager

## Сборка и hot reload

Manager — NSH-приложение с нативным рендером: TSX в `manager/ui`, Rust-модуль в
`manager/`. `just dev` и `just demo` запускают его через `nsh dev`; релизную сборку
делает `node desktop/scripts/nsh-cli.mjs package`. Версия CLI равна пину `nsh-core`
в `manager/Cargo.toml`.

## Демо-инстансы

`just demo` поднимает Manager и демо-Engine на своей папке данных
`%TEMP%\mundus-demo\<n>`. Профиль установленного приложения не открывается, несколько
копий живут рядом: `node scripts/demo.mjs --instance 2`, есть `--reset` и `--no-seed`.

## Железное правило: не трогай чужой рабочий стол

Окна не поднимай, фокус не отбирай, курсор не двигай, экран не снимаем
(`CopyFromScreen` нельзя): человек может быть в игре или в чужой работе.
Все тесты гоняй только headless (см. «Тесты UI»): флаг `--target` у `nsh test`
открывает настоящее видимое окно на этой машине и без явного согласования
человека запрещён. `just demo` и `just dev` открывают окно, поэтому запускай их
только когда человек за машиной не занят. Детали проб и инспекции окна снаружи
в скилле `mundus-verification`.

## После правок в runtime

Manager переиспользует уже живой Engine в той же папке данных как есть. После правок
в `runtime/` останови старый Engine: его `pid` лежит в `<data-dir>/engine.lock.json`.

## Тесты UI

- Прогон только headless: `nsh test --headless` из `manager/ui`. `--target` без
  `--headless` поднимает видимое окно — это отдельное согласование с человеком.
- `.capture/*.test.tsx` снимают PNG страниц и требуют реальной платформы.
- Manager не пишет лог-файл, только stderr. Engine пишет JSON-логи по дням
  в `%APPDATA%\Mundus\logs\`, panics в `crashes\`.
