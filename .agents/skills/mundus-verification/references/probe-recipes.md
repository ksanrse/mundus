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

## Что означают флаги

- `IsWindowVisible = false`: окно создано, но не показано (так выглядит и закрытый
  крестиком Manager).
- `DWMWA_CLOAKED != 0`: окно cloaked (другой виртуальный десктоп и т.п.).

## Частые ловушки проб

- `taskkill /IM Mundus.exe` убивает и пользовательский экземпляр. Только `/PID`.
- У Manager один экземпляр на app id: проба при запущенном Mundus покажет его окно.
- PowerShell в Git Bash показывает русские строки как кракозябры: читай вывод
  через `powershell -NoProfile -Command ... | Out-String` или пиши вывод в файл
  и читай его как UTF-8.
