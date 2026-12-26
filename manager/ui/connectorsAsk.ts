/**
 * The connectors runtime section's asking machinery: `connectors.list`,
 * `connectors.install`, `connectors.run` — the fixed contract the
 * orchestrator published for both workers. The bridge worker owns the
 * dispatch and lands answers in `state.connectorOp` like `nodeOp`
 * ({command, id?, ok, data|error}); until that lands, the calls go nowhere
 * and the section says so honestly (timeouts), exactly like the node ops did
 * before PR #370.
 *
 * Same discipline as `nodesAsk.ts`: one ask in flight (single answer slot,
 * no nonce), arrivals detected against the slot's content at issue time,
 * honest timeout/stale labels. An install ok enqueues its `thenRun` (the
 * «Установить и запустить» chain) and a list refresh.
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
  forId?: string;
  thenRun?: { id: string; input?: Record<string, unknown> };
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

const keyOf = (command: string, forId?: string) => `${command}${forId ? ` ${forId}` : ""}`;
const askKey = (ask: ConnectorAsk) => keyOf(ask.command, ask.forId ?? ask.id);

/** The answer filed for one ask, if any. */
export function connectorAnswerFor(command: string, forId?: string): ConnectorAnswer | undefined {
  return answers()[keyOf(command, forId)];
}

/** The ask in flight — the probe answers through it. */
export function activeConnectorAsk(): ConnectorAsk | null {
  return active();
}

/** Wire the dispatch. Idempotent per mount. */
export function initConnectors(sendFn: (ask: ConnectorAsk) => void) {
  send = sendFn;
}

/** Drop everything in flight; filed answers stay as the cache. */
export function disposeConnectors() {
  if (askTimer !== null) {
    clearTimeout(askTimer);
    askTimer = null;
  }
  active.set(null);
  queue.set([]);
}

/** Ask the node's installed-connector list (on mount, after installs). */
export function askConnectorList() {
  enqueue({ command: "connectors.list" });
}

/** «Установить и запустить»: install from the server-local dist path, then
 * run with the sample input once the install answers ok. */
export function installAndRun(id: string, path: string, input: Record<string, unknown>) {
  enqueue({
    command: "connectors.install",
    path,
    forId: id,
    thenRun: { id, input },
  });
}

/** Run an already-installed connector with the sample input. */
export function runConnector(id: string, input: Record<string, unknown>) {
  enqueue({ command: "connectors.run", id, input, forId: id });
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
  if (ask.command === "connectors.run" && slot.id && ask.id) return slot.id === ask.id;
  return true;
}

function enqueueFollowUps(ask: ConnectorAsk) {
  const next: ConnectorAsk[] = [];
  if (ask.command === "connectors.install") {
    if (ask.thenRun) {
      next.push({
        command: "connectors.run",
        id: ask.thenRun.id,
        input: ask.thenRun.input,
        forId: ask.thenRun.id,
      });
    }
    next.push({ command: "connectors.list" });
  }
  for (const followUp of next) {
    if (queue().some((queued) => askKey(queued) === askKey(followUp))) continue;
    queue.set([...queue(), followUp]);
  }
}

function file(key: string, slot: ConnectorOpAnswer) {
  answers.set({
    ...answers(),
    [key]: slot.ok
      ? { state: "ok", data: slot.data }
      : { state: "error", message: slot.error ?? "unknown control error" },
  });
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
  if (slot && slotMatches(slot, current)) {
    if (JSON.stringify(slot) !== activeBaseline) {
      file(key, slot);
    } else {
      answers.set({
        ...answers(),
        [key]: slot.ok
          ? { state: "stale", data: slot.data }
          : { state: "stale", message: slot.error ?? "unknown control error" },
      });
    }
  } else {
    answers.set({ ...answers(), [key]: { state: "timeout" } });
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
