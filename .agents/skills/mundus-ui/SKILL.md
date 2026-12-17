---
name: mundus-ui
description: "Загружай, когда меняешь страницы Manager в manager/ui или окно Manager. Сборка бандла, hot reload, демо-инстансы и железное правило не трогать чужой рабочий стол."
---

# Работа с UI Manager

## Бандл вшит в бинарь

`manager/ui/bundle.js` лежит в репозитории и вшивается в exe через `include_str!`.
Устаревший вшитый бандл выглядит точно как «у меня ничего не изменилось». После правки
TSX пересобери его:

```sh
cd manager/ui
nsh build .
cp .nsh/out/bundle.js bundle.js
```

Без тулчейна демо остаётся на вшитом бандле. `just dev` бандл пересобирает, но
dev-сервер не поднимает.

## Hot reload

Внутри `just demo` страницы всегда живые: `nsh dev --server-only` отдаёт их по
WebSocket на порту 8790, и сохранённый TSX перерисовывается сразу.

## Демо-инстансы

`just demo` поднимает Manager и демо-Engine на своей папке данных
`%TEMP%\mundus-demo\<n>`. Профиль установленного приложения не открывается, несколько
копий живут рядом: `node scripts/demo.mjs --instance 2`, есть `--reset` и `--no-seed`.

## Железное правило: не трогай чужой рабочий стол

Окна не поднимай, фокус не отбирай, курсор не двигай, экран не снимаем
(`CopyFromScreen` нельзя): человек может быть в игре или в чужой работе.
Смотреть страницу можно только оффскрин-харнессом `nsh test <file> --target windows`
или `PrintWindow` с содержимого окна. `just demo` и `just dev` открывают окно, поэтому
запускай их только когда человек за машиной не занят. Детали проб и инспекции окна
снаружи в скилле `mundus-verification`.

## После правок в runtime

Manager переиспользует уже живой Engine в той же папке данных как есть. После правок
в `runtime/` останови старый Engine: его `pid` лежит в `<data-dir>/engine.lock.json`.

## Тесты UI

- `manager/ui/*.test.tsx` и `manager/ui/.capture/*.test.tsx`, запуск через
  `nsh test <file> --target windows` из `manager/ui`.
- `.capture/Screens.test.tsx` снимает все страницы, включая «Сервер».
- Manager не пишет лог-файл, только stderr. Engine пишет JSON-логи по дням
  в `%APPDATA%\Mundus\logs\`, panics в `crashes\`.
