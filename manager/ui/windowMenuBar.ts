import { Application, currentWindow, Menu } from "nsh/desktop";

/**
 * Строка меню macOS. «Скрыть» и «Закрыть» выходят из Manager, а не прячут его:
 * Engine живёт отдельно, и пустой значок в Dock не нужен.
 */
export function installMenu(): void {
  Menu.setApplicationMenu([
    {
      label: "Mundus",
      submenu: [
        { label: "Скрыть Mundus", shortcut: "mod+h", onSelect: () => Application.quit() },
        { type: "separator" },
        { role: "quit", label: "Завершить Mundus", shortcut: "mod+q" },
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

/** Команды окна из бургера (там, где строки меню нет). */
export function windowCommand(name: string): boolean {
  switch (name) {
    case "window.minimize":
      currentWindow().minimize();
      return true;
    case "window.close":
    case "app.quit":
      Application.quit();
      return true;
    default:
      return false;
  }
}
