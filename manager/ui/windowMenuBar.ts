import { cleanup } from "nsh";
import { Application, currentWindow, Menu } from "nsh/desktop";

import { reservesCaptions } from "@/chrome";

/**
 * Строка меню macOS. «Скрыть» и «Закрыть» выходят из Manager, а не прячут его:
 * Engine живёт отдельно, и пустой значок в Dock не нужен.
 */
export function installMenu(): void {
  Menu.setApplicationMenu([
    // NSH считает первое подменю меню приложения, только если в нём есть
    // системный пункт (`about`, `hide`…): иначе ставит перед ним своё, английское.
    {
      label: "Mundus",
      submenu: [
        { role: "about", label: "О приложении Mundus" },
        { type: "separator" },
        {
          label: "Скрыть Mundus",
          shortcut: "mod+h",
          onSelect: () => Application.quit(),
        },
        { type: "separator" },
        { role: "quit", label: "Завершить Mundus", shortcut: "mod+q" },
      ],
    },
    // Без этого NSH добавит своё «Edit»; нужно полям кода и отчёта.
    {
      label: "Правка",
      submenu: [
        { role: "undo", label: "Отменить", shortcut: "mod+z" },
        { role: "redo", label: "Повторить", shortcut: "shift+mod+z" },
        { type: "separator" },
        { role: "cut", label: "Вырезать", shortcut: "mod+x" },
        { role: "copy", label: "Копировать", shortcut: "mod+c" },
        { role: "paste", label: "Вставить", shortcut: "mod+v" },
        { role: "selectAll", label: "Выбрать все", shortcut: "mod+a" },
      ],
    },
    {
      label: "Окно",
      submenu: [
        { role: "minimize", label: "Свернуть", shortcut: "mod+m" },
        { role: "close", label: "Закрыть", shortcut: "mod+w" },
      ],
    },
  ]);
}

/** Главное окно. Из обработчиков его не спросить: `currentWindow()` там бросает. */
let mainWindow: ReturnType<typeof currentWindow> | undefined;

/**
 * Windows: значка в меню-баре у Manager нет, трей принадлежит Engine, поэтому
 * «×» и Alt+F4 прячут окно, а повторный запуск (`singleInstance` в nsh.json)
 * его показывает. На macOS закрытие окна завершает Manager (`quitMode`).
 * Вызывать из тела компонента: окно берётся по месту в дереве.
 */
export function installWindowLifecycle(): void {
  const window = currentWindow();
  mainWindow = window;
  if (!reservesCaptions()) return;
  window.set({ closeOnPress: false });
  cleanup(window.on("closePress", () => window.hide()));
  cleanup(Application.on("reopen", () => window.focus()));
}

/** Команды окна из бургера (там, где строки меню нет). */
export function windowCommand(name: string): boolean {
  switch (name) {
    case "window.minimize":
      mainWindow?.minimize();
      return true;
    case "window.zoom": {
      const window = mainWindow;
      if (!window) return true;
      // The window's own state, not a flag of ours: a press while the system
      // restored it must maximize it again.
      window.setMode(window.state()?.mode === "maximized" ? "normal" : "maximized");
      return true;
    }
    case "window.close":
      if (reservesCaptions()) mainWindow?.hide();
      else Application.quit();
      return true;
    case "app.quit":
      Application.quit();
      return true;
    default:
      return false;
  }
}
