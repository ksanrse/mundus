/**
 * The connectors runtime section's asking machinery: `connectors.list`,
 * `connectors.install`, `connectors.run` — the fixed contract the
 * orchestrator published for both workers. The bridge worker owns the
 * dispatch and lands answers in `state.connectorOp` like `nodeOp`
 * ({command, id?, node?, ok, data|error}); until that lands, the calls go
 * nowhere and the section says so honestly (timeouts), exactly like the node
 * ops did before PR #370.
 *
 * A run targets the LOCAL node (`{id, input?}` — the contract-v2
 * `{fileName, text}` raw file content, parsed in-entry; no `id` field) or a
 * paired REMOTE node (`{id, node, version, input?}` — node set + version
 * required, relayed to `POST /v1/node/connectors/run` per PR #387 extended by
 * contract v2). A remote run WITHOUT input is an availability check (the entry
 * answers a ready/status response — never an import); WITH input it is a real
 * import on the target, the `{fileName, text}` relayed verbatim, data text
 * only, 1 MiB at most. DEPENDENCY, flagged in the PR: the manager/src envelope
 * relaying a remote `input` (conn-bridge2, in parallel) is not on this branch
 * yet — the base bridge refuses remote input client-side, and the UI sends the
 * contract shape regardless. The answer envelope may echo the node; the
 * machinery matches it when present and keys the filed answer by command +
 * connector + node either way.
 *
 * Same discipline as `nodesAsk.ts`: one ask in flight (single answer slot,
 * no nonce), arrivals detected against the slot's content at issue time,
 * honest timeout/stale labels. An install ok enqueues a list refresh.
 *
 * CONTRACT v3 (streaming import, owner command): the additive ops
 * `connectors.import.begin/chunk/finish/cancel/status` ride the same
 * machinery — the streaming controller (`connectorStream.ts`) drives them
 * one ask at a time through `askAndWait`, which resolves with the filed
 * answer via the listener registry below. DEPENDENCY, flagged in the PR:
 * the manager/src bridge ops for import.* (conn-bridge2, parallel slice)
 * are not on this branch yet; the UI sends the fixed wire shapes regardless.
 */
import { signal } from "nsh";
import type { ConnectorOpAnswer, ManagerState } from "./state";

/** One connectors ask. `forId` keys the stored answer (which connector the
 * press was about) — the answer slot itself carries only command and id. */
export type ConnectorAsk = {
  command: string;
  id?: string;
  path?: string;
  input?: Record<string, unknown>;
  /** The target node device id — a remote run or import op. */
  node?: string;
  /** The exact package version a remote run activates. */
  version?: string;
  /** The streaming import session (contract v3 ops). */
  importId?: string;
  /** The chunk sequence number (contract v3 `connectors.import.chunk`). */
  seq?: number;
  /** The whole file size in bytes (contract v3 `connectors.import.begin`). */
  totalBytes?: number;
  /** The file name (contract v3 `connectors.import.begin`). */
  fileName?: string;
  /** One chunk's text (contract v3 `connectors.import.chunk`). */
  text?: string;
  forId?: string;
};

export type ConnectorAnswer =
  | { state: "loading" }
  | { state: "ok"; data: unknown }
  | { state: "error"; message: string }
  | { state: "timeout" }
  | { state: "stale"; data?: unknown; message?: string };

const ASK_TIMEOUT_MS = 20_000;

const answers = signal<Record<string, ConnectorAnswer>>({});
const queue = signal<ConnectorAsk[]>([]);
const active = signal<ConnectorAsk | null>(null);

let send: ((ask: ConnectorAsk) => void) | null = null;
let lastState: ManagerState | null = null;
let activeBaseline = "";
let askTimer: ReturnType<typeof setTimeout> | null = null;

const keyOf = (command: string, forId?: string, node?: string) =>
  `${command}${forId ? ` ${forId}` : ""}${node ? `@${node}` : ""}`;
const askKey = (ask: ConnectorAsk) => keyOf(ask.command, ask.forId ?? ask.id, ask.node);

/** The answer filed for one ask, if any. */
export function connectorAnswerFor(
  command: string,
  forId?: string,
  node?: string,
): ConnectorAnswer | undefined {
  return answers()[keyOf(command, forId, node)];
}

/** The ask in flight — the probe answers through it. */
export function activeConnectorAsk(): ConnectorAsk | null {
  return active();
}

/** Answer listeners, keyed like the filed answers: the streaming controller
 * awaits each op's answer through `askAndWait` without polling. */
type AnswerListener = (answer: ConnectorAnswer) => void;
const listeners = new Map<string, Set<AnswerListener>>();

/** Subscribe to the terminal answer filed under `key`; returns the
 * unsubscribe. Listeners hear ok, error, timeout and stale — never the
 * intermediate «loading». */
export function subscribeAnswer(key: string, listener: AnswerListener): () => void {
  let set = listeners.get(key);
  if (!set) listeners.set(key, (set = new Set()));
  set.add(listener);
  return () => {
    set.delete(listener);
  };
}

function notify(key: string, answer: ConnectorAnswer) {
  const set = listeners.get(key);
  if (!set) return;
  for (const listener of [...set]) listener(answer);
}

/** Filing recency per answer key — the result row uses it to show the
 * newest of a one-shot run answer and a streaming finish answer. */
const recency = new Map<string, number>();
let recencySeq = 0;

function markFiled(key: string) {
  recency.set(key, ++recencySeq);
}

/** How recently the answer under this key was filed (0 = never). */
export function answerRecency(command: string, forId?: string, node?: string): number {
  return recency.get(keyOf(command, forId, node)) ?? 0;
}

/** Enqueue one ask and resolve with its filed terminal answer — the
 * streaming controller's building block (begin/chunk/finish/cancel/status). */
export function askAndWait(ask: ConnectorAsk): Promise<ConnectorAnswer> {
  return new Promise((resolve) => {
    const key = askKey(ask);
    const unsubscribe = subscribeAnswer(key, (answer) => {
      unsubscribe();
      resolve(answer);
    });
    enqueue(ask);
  });
}

/** Wire the dispatch. Idempotent per mount. */
export function initConnectors(sendFn: (ask: ConnectorAsk) => void) {
  send = sendFn;
}

/** Drop everything in flight; filed answers stay as the cache. A pending
 * `askAndWait` resolves with an honest error instead of hanging. */
export function disposeConnectors() {
  if (askTimer !== null) {
    clearTimeout(askTimer);
    askTimer = null;
  }
  const current = active();
  if (current) notify(askKey(current), { state: "error", message: "раздел закрыт" });
  active.set(null);
  queue.set([]);
}

/** Ask the node's installed-connector list (on mount, after installs). */
export function askConnectorList() {
  enqueue({ command: "connectors.list" });
}

/** Install (or update) from a server-local dist path; a list refresh follows
 * an ok, so the row's run controls appear once the list answers. */
export function installConnector(id: string, path: string) {
  enqueue({ command: "connectors.install", path, forId: id });
}

/** Run an installed connector: on the local node with the raw `{fileName,
 * text}` input (the entry parses in-entry), or on a paired remote by exact
 * id+version — without input as an availability check, with the file's
 * `{fileName, text}` verbatim as a real import on the target (1 MiB limit,
 * refused in the rows before sending). */
export function runConnector(
  id: string,
  input?: Record<string, unknown>,
  target?: { node?: string; version?: string },
) {
  enqueue({
    command: "connectors.run",
    id,
    input,
    node: target?.node,
    version: target?.version,
    forId: id,
  });
}

function enqueue(ask: ConnectorAsk) {
  answers.set({ ...answers(), [askKey(ask)]: { state: "loading" } });
  queue.set([...queue(), ask]);
  pump();
}

/** The section's effect feeds every state push here (untracked). */
export function syncConnectors(state: ManagerState) {
  lastState = state;
  fileArrival(state);
}

function fileArrival(state: ManagerState) {
  const current = active();
  if (!current) return;
  const slot = state.connectorOp;
  if (!slot || !slotMatches(slot, current)) return;
  if (JSON.stringify(slot) === activeBaseline) return;
  file(askKey(current), slot);
  if (slot.ok) enqueueFollowUps(current);
  resolveActive();
}

function slotMatches(slot: ConnectorOpAnswer, ask: ConnectorAsk): boolean {
  if (slot.command !== ask.command) return false;
  // A run answer names its connector; an install answer names the installed
  // id, which is not the ask's key — match installs by command alone.
  if (ask.command === "connectors.run" && slot.id && ask.id && slot.id !== ask.id) {
    return false;
  }
  // A remote answer may echo the node or the import session; when it does,
  // it must be the asked one. One ask is in flight at a time, so an answer
  // without the echo still files against the only ask it can belong to.
  if (ask.node && slot.node && slot.node !== ask.node) return false;
  if (ask.importId && slot.importId && slot.importId !== ask.importId) return false;
  return true;
}

function enqueueFollowUps(ask: ConnectorAsk) {
  if (ask.command !== "connectors.install") return;
  const followUp: ConnectorAsk = { command: "connectors.list" };
  if (queue().some((queued) => askKey(queued) === askKey(followUp))) return;
  queue.set([...queue(), followUp]);
}

function file(key: string, slot: ConnectorOpAnswer) {
  const answer: ConnectorAnswer = slot.ok
    ? { state: "ok", data: slot.data }
    : { state: "error", message: slot.error ?? "unknown control error" };
  answers.set({ ...answers(), [key]: answer });
  markFiled(key);
  notify(key, answer);
}

function resolveActive() {
  if (askTimer !== null) {
    clearTimeout(askTimer);
    askTimer = null;
  }
  active.set(null);
  pump();
}

/** The deadline: a late answer still files; an unmoved slot reads «stale»;
 * a slot that never held this ask is an honest «no answer». */
function onAskTimeout() {
  askTimer = null;
  const current = active();
  if (!current) return;
  const key = askKey(current);
  const slot = lastState?.connectorOp;
  if (slot && slotMatches(slot, current) && JSON.stringify(slot) !== activeBaseline) {
    file(key, slot);
  } else {
    const answer: ConnectorAnswer =
      slot && slotMatches(slot, current)
        ? slot.ok
          ? { state: "stale", data: slot.data }
          : { state: "stale", message: slot.error ?? "unknown control error" }
        : { state: "timeout" };
    answers.set({ ...answers(), [key]: answer });
    markFiled(key);
    notify(key, answer);
  }
  active.set(null);
  pump();
}

function pump() {
  if (active() !== null) return;
  const pending = queue();
  if (!pending.length) return;
  const ask = pending[0];
  queue.set(pending.slice(1));
  active.set(ask);
  activeBaseline = JSON.stringify(lastState?.connectorOp ?? null);
  answers.set({ ...answers(), [askKey(ask)]: { state: "loading" } });
  send?.(ask);
  askTimer = setTimeout(onAskTimeout, ASK_TIMEOUT_MS);
}
