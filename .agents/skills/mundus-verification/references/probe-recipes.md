# Рецепты проб и инспекции окна

Всё ниже проверено на Windows в этом репозитории. Скрипты временные: клади их в
`.tmp/`, он в `.gitignore`.

## Чтение состояния HWND из PowerShell

```powershell
Add-Type -Namespace W -Name U -MemberDefinition @'
[DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc cb, IntPtr p);
[DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
[DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
[DllImport("user32.dll")] public static extern bool IsIconic(IntPtr h);
[DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
[DllImport("dwmapi.dll")] public static extern int DwmGetWindowAttribute(IntPtr h, int attr, out int v, int size);
public delegate bool EnumProc(IntPtr h, IntPtr p);
public struct RECT { public int Left, Top, Right, Bottom; }
'@
```

Перебор `EnumWindows` с фильтром по `pid` даёт список окон процесса с заголовком,
классом, видимостью и прямоугольником.

## Что флаги означают для отрисовки

- `IsWindowVisible = false`: окно создано, но ещё не показано. Воркер кадров
  gpui-fast такие окна пропускает.
- `DWMWA_CLOAKED != 0`: окно cloaked (другой виртуальный десктоп, UWP и т.п.).
  Тоже пропускается воркером кадров.
- Прямоугольник за пределами виртуального экрана: окно существует, но пользователь
  его не видит. Для оффскрин-проб это нормально.

Диагностика «окно чёрное и не перерисовывается»: если `visible=true`,
`cloaked=0`, а кадры в boot-трейсе кончились, проблема не в видимости окна, а в
том, что платформа не будит воркер кадров. Именно так выглядел баг с залипшим
запросом кадра в `gpui-fast-windows` 0.1.23.

## Чтение boot-трейса

`MUNDUS_STARTUP_TRACE=1` печатает строки `boot: <этап> (<мс>)` и `boot: frame N`.
Если после `frame 2` кадров больше нет, окно не рисуется, даже если нотификации
состояния идут. Счётчик кадров в `manager/src/main.rs` (`arm_frame_trace`)
останавливается на 34 кадре.

## Частые ловушки проб

- Проба без `MUNDUS_WINDOW_TITLE` завершается с кодом 0 и без окна: сработал
  `reveal_existing` на уже запущенном экземпляре.
- `taskkill /IM manager.exe` убивает и пользовательский экземпляр. Только `/PID`.
- PowerShell в Git Bash показывает русские строки как кракозябры: читай вывод
  через `powershell -NoProfile -Command ... | Out-String` или пиши вывод в файл
  и читай его как UTF-8.
