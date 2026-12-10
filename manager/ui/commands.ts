import type { ManagerState, SettingValue } from "./state";

/**
 * A press, as the pages hand it to the app: the operation's name and the few
 * typed fields one carries. `nsh` seeds the page from these two globals when a
 * host embeds the bundle with a starting state (the screenshot tests do).
 */
declare global {
  // eslint-disable-next-line no-var
  var __MUNDUS_MANAGER_INITIAL__: ManagerState | undefined;
  // eslint-disable-next-line no-var
  var __MUNDUS_MANAGER_ROUTE__: string | undefined;
}

/** What a page may send with a command. Nothing untyped crosses this line. */
export type CommandArgs = {
  /** The row a command acts on: a device, a model, a backup. */
  id?: string;
  /** Human-readable name for confirmations (e.g. deleting a local model). */
  name?: string;
  /** A switch's new position, or the text a field holds. */
  value?: string | boolean;
  /** A route to open. */
  route?: string;
  /** Which of the two theme slots a pick belongs to. */
  mode?: "light" | "dark";
  /** A theme key. */
  key?: string;
  /** A plugin's settings, as its manifest names them (`plugins.settings.set`). */
  values?: Record<string, SettingValue>;
  /** The Engine's `appearance.set` patch, already named. */
  patch?: { dark_theme?: string; light_theme?: string; follow_apps?: boolean };
  /** Hex window pane to open (`settings` or `models`). */
  pane?: string;
  /** Which report the page is writing: a bug or an idea. */
  kind?: "bug" | "feature";
  /** The report's headline. */
  title?: string;
  /** The report's body. */
  description?: string;
  /** How much log the report carries: `1h`, `3h` or `24h`. */
  window?: "1h" | "3h" | "24h";
};

export type Command = (name: string, args?: CommandArgs) => void;

export type PageProps = {
  colors: import("./nsh-ui").ApplicationTheme;
  state: () => ManagerState;
  onCommand: Command;
};
