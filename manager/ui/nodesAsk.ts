/**
 * The Nodes sections' asking machinery: one relayed `node.*` ask in flight at
 * a time, answers matched to asks, honest timeouts.
 *
 * Why one at a time: the bridge lands every answer in a single slot
 * (`state.nodeStatus` for `node.status`, `state.nodeOp` for the management
 * commands of PR #370), so two asks in flight would overwrite each other's
 * answers before the page read them. The slots also carry no request nonce,
 * so an answer is told apart from the slot's previous content by comparing
 * what the slot held when the ask went out (the baseline) with what it holds
 * now — a `node.status` answer always differs (it carries a fresh
 * `request_id`); an identical management answer is indistinguishable from
 * no answer, and the deadline path labels what it shows honestly («stale»)
 * instead of pretending it is fresh.
 *
 * Everything here is driven from the page's effect through `syncNodes`,
 * untracked, so the machinery's own signals never re-subscribe the effect.
 */
import { signal } from "nsh";
import type { ManagerState, NodeOpAnswer, NodeStatusAnswer } from "./state";

/** One relayed ask: the bridge command and the node it addresses. */
export type NodeAsk = { command: string; node: string };

/** What the page shows for one ask. `stale` means the deadline passed and
 * the slot still held the pre-ask content for this exact ask: the data is
 * the last genuine answer, labeled as not fresh. */
export type NodeAnswer =
  | { state: "loading" }
  | { state: "ok"; data: unknown }
  | { state: "error"; message: string }
  | { state: "timeout" }
  | { state: "stale"; data?: unknown; message?: string };

/** A relayed answer crosses two machines; the kernel bounds its own wait at
 * 10s and the manager's client at 30s, so 20s catches every genuine answer
 * while keeping a command the bridge does not dispatch yet (PR #370 in
 * flight) from hanging the queue forever. */
const ASK_TIMEOUT_MS = 20_000;
/** The auto-refresh interval the brief asks for. A tick that finds the queue
 * busy is skipped rather than piled on. */
const AUTO_REFRESH_MS = 30_000;

const answers = signal<Record<string, NodeAnswer>>({});
const queue = signal<NodeAsk[]>([]);
const active = signal<NodeAsk | null>(null);
const diagTarget = signal("");

let send: ((command: string, node: string) => void) | null = null;
let lastState: ManagerState | null = null;
let signature = "";
let activeBaseline = "";
let askTimer: ReturnType<typeof setTimeout> | null = null;
let autoTimer: ReturnType<typeof setTimeout> | null = null;

const keyOf = (command: string, node: string) => `${command} ${node}`;

/** The answer the page last filed for one ask, if any. */
export function answerFor(command: string, node: string): NodeAnswer | undefined {
  return answers()[keyOf(command, node)];
}

/** The ask waiting for an answer right now — the probe answers through it. */
export function activeAsk(): NodeAsk | null {
  return active();
}

/** Whether a refresh cycle is still running (an auto tick skips then). */
export function nodesBusy(): boolean {
  return active() !== null || queue().length > 0;
}

/** The paired remotes the local node knows, from the Engine's sync snapshot —
 * the only in-scope source that enumerates them (see the module doc of
 * `pages/nodes.tsx` for why `node.peers` cannot). */
export function remotesOf(state: ManagerState) {
  const local = state.registry?.localDeviceId ?? "";
  return (state.sync?.peers ?? []).filter((peer) => peer.id && peer.id !== local);
}

/** The node the diagnostics section reads: the picked one, else the first
 * paired remote. */
export function effectiveDiagTarget(state: ManagerState): string {
  const picked = diagTarget();
  const remotes = remotesOf(state);
  if (picked && remotes.some((peer) => peer.id === picked)) return picked;
  return remotes[0]?.id ?? "";
}

/** Wire the dispatch the asks go out through. Idempotent: called on every
 * mount of the sections. */
export function initNodes(sendFn: (command: string, node: string) => void) {
  send = sendFn;
  if (autoTimer === null) scheduleAuto();
}

/** Drop everything in flight; filed answers stay as the cache. */
export function disposeNodes() {
  if (askTimer !== null) {
    clearTimeout(askTimer);
    askTimer = null;
  }
  if (autoTimer !== null) {
    clearTimeout(autoTimer);
    autoTimer = null;
  }
  active.set(null);
  queue.set([]);
}

/** Pick the node the diagnostics section reads; re-asks around it. */
export function setDiagTarget(node: string) {
  if (diagTarget() === node) return;
  diagTarget.set(node);
  if (lastState) refreshNodes(lastState);
}

/** Re-ask everything: the manual button and the auto tick both land here. */
export function refreshNodes(state: ManagerState) {
  lastState = state;
  signature = signatureOf(state);
  const current = active();
  const asks = buildAsks(state).filter(
    (ask) => !current || keyOf(ask.command, ask.node) !== keyOf(current.command, current.node),
  );
  queue.set(asks);
  const next = { ...answers() };
  for (const ask of asks) next[keyOf(ask.command, ask.node)] = { state: "loading" };
  answers.set(next);
  pump();
}

/**
 * The page's effect feeds every state push here (untracked): file whatever
 * answer arrived for the ask in flight, and re-ask when the set of paired
 * remotes or the diagnostics target changed.
 */
export function syncNodes(state: ManagerState) {
  lastState = state;
  fileArrival(state);
  if (signatureOf(state) !== signature) refreshNodes(state);
}

function scheduleAuto() {
  autoTimer = setTimeout(() => {
    autoTimer = null;
    if (lastState && !nodesBusy()) refreshNodes(lastState);
    scheduleAuto();
  }, AUTO_REFRESH_MS);
}

function signatureOf(state: ManagerState): string {
  return `${remotesOf(state)
    .map((peer) => peer.id)
    .join(",")}|${effectiveDiagTarget(state)}`;
}

function buildAsks(state: ManagerState): NodeAsk[] {
  const asks: NodeAsk[] = [];
  for (const peer of remotesOf(state)) {
    asks.push({ command: "node.status", node: peer.id });
    asks.push({ command: "node.peers", node: peer.id });
  }
  const target = effectiveDiagTarget(state);
  if (target) {
    asks.push({ command: "node.diag.summary", node: target });
    asks.push({ command: "node.diag.storage", node: target });
  }
  return asks;
}

/** The slot one command's answers land in. */
function slotOf(state: ManagerState, command: string): NodeStatusAnswer | NodeOpAnswer | undefined {
  return command === "node.status" ? state.nodeStatus : state.nodeOp;
}

function slotMatches(slot: NodeStatusAnswer | NodeOpAnswer, ask: NodeAsk): boolean {
  if (slot.node !== ask.node) return false;
  return ask.command === "node.status" || (slot as NodeOpAnswer).command === ask.command;
}

/** File the answer the in-flight ask was waiting for, when the slot moved
 * since the ask went out. */
function fileArrival(state: ManagerState) {
  const current = active();
  if (!current) return;
  const slot = slotOf(state, current.command);
  if (!slot || !slotMatches(slot, current)) return;
  if (JSON.stringify(slot) === activeBaseline) return;
  file(keyOf(current.command, current.node), slot);
  resolveActive();
}

function file(key: string, slot: NodeStatusAnswer | NodeOpAnswer) {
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

/** The deadline: a late answer still files; a slot that never moved shows
 * what it holds labeled as not fresh; a slot that never held this ask at all
 * is an honest «no answer». */
function onAskTimeout() {
  askTimer = null;
  const current = active();
  if (!current) return;
  const key = keyOf(current.command, current.node);
  const slot = lastState ? slotOf(lastState, current.command) : undefined;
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

/** Issue the next queued ask, capturing the slot's current content as the
 * baseline an arrival is detected against. */
function pump() {
  if (active() !== null) return;
  const pending = queue();
  if (!pending.length) return;
  const ask = pending[0];
  queue.set(pending.slice(1));
  active.set(ask);
  const slot = lastState ? slotOf(lastState, ask.command) : undefined;
  activeBaseline = JSON.stringify(slot ?? null);
  answers.set({ ...answers(), [keyOf(ask.command, ask.node)]: { state: "loading" } });
  send?.(ask.command, ask.node);
  askTimer = setTimeout(onAskTimeout, ASK_TIMEOUT_MS);
}

/**
 * The local node's control-API reachability, read off the `node.status`
 * answers for the paired remotes: the interpret() messages name the local
 * node when discovery or the loopback call failed, and name the peer when
 * the relay itself failed — so the answers double as the local probe.
 * `unknown` when there is nothing to probe with.
 */
export function localNodeReachability(state: ManagerState): "up" | "down" | "checking" | "unknown" {
  const remotes = remotesOf(state);
  if (!remotes.length) return "unknown";
  let sawAnswer = false;
  let sawLoading = false;
  for (const peer of remotes) {
    const answer = answerFor("node.status", peer.id);
    if (!answer) continue;
    if (answer.state === "loading") {
      sawLoading = true;
      continue;
    }
    if (answer.state === "timeout") continue;
    sawAnswer = true;
    const message = answer.state === "ok" ? "" : (answer.message ?? "");
    if (
      message.includes("the local node is not running") ||
      message.includes("no reply from the local node")
    ) {
      return "down";
    }
  }
  if (sawAnswer) return "up";
  return sawLoading ? "checking" : "unknown";
}
