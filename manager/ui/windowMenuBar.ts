import { Application, currentWindow, Menu } from "nsh/desktop";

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
        { label: "Скрыть Mundus", shortcut: "mod+h", onSelect: () => Application.quit() },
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
