import type { ActivityPeriod, ManagerState, SyncPolicyRule } from "./state";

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
  /** The row a command acts on: a device, a backup, an application. */
  id?: string;
  /** A switch's new position, a counter's new value, or the text a field holds. */
  value?: string | boolean | number;
  /** A route to open. */
  route?: string;
  /** Which of the two theme slots a pick belongs to. */
  mode?: "light" | "dark";
  /** A theme key. */
  key?: string;
  /** The Engine's `appearance.set` patch, already named. */
  patch?: { dark_theme?: string; light_theme?: string; follow_apps?: boolean };
  /** Which report the page is writing: a bug or an idea. */
  kind?: "bug" | "feature";
  /** The report's headline. */
  title?: string;
  /** The report's body. */
  description?: string;
  /** How much log the report carries: `1h`, `3h` or `24h`. */
  window?: "1h" | "3h" | "24h";
  /** The Activity period the page is asking for, and the local range it
   * worked out for it (`activity.load`). */
  period?: ActivityPeriod;
  fromMs?: number;
  toMs?: number;
  /** Which «Проверить» press an answer belongs to. */
  nonce?: number;
  /** An external link for `link.open` to hand to the OS. */
  url?: string;
  /** The sync policy fields for `sync.policy.set` — passed through to the
   * Engine with the kernel's own wire names. `expectedRevision` is `null`
   * (or absent) for a first save: the kernel treats `Some(0)` as a stale
   * expectation when no profile exists yet. */
  profileId?: string;
  name?: string;
  active?: boolean;
  expectedRevision?: number | null;
  rules?: SyncPolicyRule[];
};

export type Command = (name: string, args?: CommandArgs) => void;

export type PageProps = {
  colors: import("./nsh-ui").ApplicationTheme;
  state: () => ManagerState;
  onCommand: Command;
};
