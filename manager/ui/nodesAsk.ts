/**
 * The Nodes sections' asking machinery: one relayed `node.*` ask in flight at
 * a time, answers matched to asks, honest timeouts, control asks with
 * follow-up reads.
 *
 * One at a time because the bridge lands every answer in a single slot
 * (`state.nodeStatus` / `state.nodeOp`); the slots carry no nonce, so an
 * answer is told apart from the slot's previous content by the baseline
 * captured when the ask went out — an identical management answer reads as
 * no answer, and the deadline labels what it shows honestly («stale»).
 * Control asks jump the queue ahead of reads; an ok answer enqueues the read
 * that shows its effect (FOLLOW_UP); a refresh never drops a queued control.
 * Driven from the page's effect through `syncNodes`, untracked.
 */
import { signal } from "nsh";
import type { ManagerState, NodeOpAnswer, NodeStatusAnswer } from "./state";
import type { RemotePolicy } from "./commands";
import { effectiveTarget, remotesOf } from "./nodesFormat";

/** One relayed ask: the command, the node, and the operation's own fields
 * (the peer device for revoke/disable, the policy document for policy.set).
 * `quiet` follow-up reads keep the previous answer on screen until the new
 * one files, so a control's feedback row never unmounts mid-refresh. */
export type NodeAsk = {
  command: string;
  node: string;
  deviceId?: string;
  policy?: RemotePolicy;
  quiet?: boolean;
};

/** What the page shows for one ask; `stale` = the deadline passed and the
 * slot still held the pre-ask content (the last genuine answer, labeled). */
export type NodeAnswer =
  | { state: "loading" }
  | { state: "ok"; data: unknown }
  | { state: "error"; message: string }
  | { state: "timeout" }
  | { state: "stale"; data?: unknown; message?: string };

/** 20s catches every genuine relayed answer (kernel wait 10s, client 30s). */
const ASK_TIMEOUT_MS = 20_000;
/** The auto-refresh interval; a busy tick is skipped. */
const AUTO_REFRESH_MS = 30_000;

/** User-press commands: a refresh never drops them from the queue. */
const CONTROL_COMMANDS = new Set([
  "node.sync.pause",
  "node.sync.resume",
  "node.policy.set",
  "node.revoke",
  "node.device.disable",
]);

/** The read that shows a control's effect once its ok answer lands. */
const FOLLOW_UP: Record<string, string> = {
  "node.sync.pause": "node.status",
  "node.sync.resume": "node.status",
  "node.policy.set": "node.policy.get",
  "node.revoke": "node.peers",
  "node.device.disable": "node.peers",
};

const answers = signal<Record<string, NodeAnswer>>({});
const queue = signal<NodeAsk[]>([]);
const active = signal<NodeAsk | null>(null);
const diagTarget = signal("");

let send: ((ask: NodeAsk) => void) | null = null;
let lastState: ManagerState | null = null;
let signature = "";
let activeBaseline = "";
let askTimer: ReturnType<typeof setTimeout> | null = null;
let autoTimer: ReturnType<typeof setTimeout> | null = null;
/** Filing order per answer key, so the page can show the latest of several
 * control answers for one node. */
const filedSeq = new Map<string, number>();
let seqCounter = 0;

const keyOf = (command: string, node: string, deviceId?: string) =>
  `${command} ${node}${deviceId ? ` ${deviceId}` : ""}`;
const askKey = (ask: NodeAsk) => keyOf(ask.command, ask.node, ask.deviceId);

/** The answer filed for one ask, if any. */
export function answerFor(
  command: string,
  node: string,
  deviceId?: string,
): NodeAnswer | undefined {
  return answers()[keyOf(command, node, deviceId)];
}

/** The latest filed answer among `commands` for one node (reads `answers`
 * so JSX stays subscribed). */
export function latestAnswer(
  commands: string[],
  node: string,
  deviceId?: string,
): { command: string; answer: NodeAnswer } | undefined {
  const all = answers();
  let best: { command: string; answer: NodeAnswer } | undefined;
  let bestSeq = -1;
  for (const command of commands) {
    const key = keyOf(command, node, deviceId);
    const seq = filedSeq.get(key) ?? -1;
    if (seq > bestSeq && all[key]) {
      bestSeq = seq;
      best = { command, answer: all[key] };
    }
  }
  return best;
}

/** The ask in flight — the probe answers through it. */
export function activeAsk(): NodeAsk | null {
  return active();
}
/** The node the target sections read: the picked one, else the first remote. */
export function effectiveDiagTarget(state: ManagerState): string {
  return effectiveTarget(state, diagTarget());
}
/** Wire the dispatch the asks go out through. Idempotent per mount. */
export function initNodes(sendFn: (ask: NodeAsk) => void) {
  send = sendFn;
  if (autoTimer === null) scheduleAuto();
}
/** Drop everything in flight; filed answers stay cached. */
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

/** Pick the node the target sections read; re-asks around it. */
export function setDiagTarget(node: string) {
  if (diagTarget() === node) return;
  diagTarget.set(node);
  if (lastState) refreshNodes(lastState);
}

/** Enqueue a user-press control ask ahead of pending reads. */
export function enqueueControl(ask: NodeAsk) {
  answers.set({ ...answers(), [askKey(ask)]: { state: "loading" } });
  queue.set([ask, ...queue()]);
  pump();
}

/** Re-ask everything; queued control asks survive the rebuild. */
export function refreshNodes(state: ManagerState) {
  lastState = state;
  signature = signatureOf(state);
  const current = active();
  const kept = queue().filter((ask) => CONTROL_COMMANDS.has(ask.command));
  const reads = buildAsks(state).filter((ask) => {
    if (current && askKey(ask) === askKey(current)) return false;
    return !kept.some((keptAsk) => askKey(keptAsk) === askKey(ask));
  });
  queue.set([...kept, ...reads]);
  const next = { ...answers() };
  for (const ask of reads) next[askKey(ask)] = { state: "loading" };
  answers.set(next);
  pump();
}

/** The page's effect feeds every state push here (untracked). */
export function syncNodes(state: ManagerState) {
  lastState = state;
  fileArrival(state);
  if (signatureOf(state) !== signature) refreshNodes(state);
}

function scheduleAuto() {
  autoTimer = setTimeout(() => {
    autoTimer = null;
    const busy = active() !== null || queue().length > 0;
    if (lastState && !busy) refreshNodes(lastState);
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
    asks.push({ command: "node.policy.get", node: target });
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

/** File the arrived answer; an ok control answer enqueues its follow-up. */
function fileArrival(state: ManagerState) {
  const current = active();
  if (!current) return;
  const slot = slotOf(state, current.command);
  if (!slot || !slotMatches(slot, current)) return;
  if (JSON.stringify(slot) === activeBaseline) return;
  file(askKey(current), slot);
  if (slot.ok) enqueueFollowUp(current);
  resolveActive();
}

function enqueueFollowUp(ask: NodeAsk) {
  const command = FOLLOW_UP[ask.command];
  if (!command) return;
  const followUp: NodeAsk = { command, node: ask.node, quiet: true };
  const key = askKey(followUp);
  const current = active();
  if (current && askKey(current) === key) return;
  if (queue().some((queued) => askKey(queued) === key)) return;
  queue.set([followUp, ...queue()]);
}

function file(key: string, slot: NodeStatusAnswer | NodeOpAnswer) {
  filedSeq.set(key, ++seqCounter);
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

/** The deadline: late answers still file; unmoved slots read «stale». */
function onAskTimeout() {
  askTimer = null;
  const current = active();
  if (!current) return;
  const key = askKey(current);
  const slot = lastState ? slotOf(lastState, current.command) : undefined;
  filedSeq.set(key, ++seqCounter);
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

/** Issue the next queued ask, capturing the slot baseline. */
function pump() {
  if (active() !== null) return;
  const pending = queue();
  if (!pending.length) return;
  const ask = pending[0];
  queue.set(pending.slice(1));
  active.set(ask);
  const slot = lastState ? slotOf(lastState, ask.command) : undefined;
  activeBaseline = JSON.stringify(slot ?? null);
  if (!ask.quiet) answers.set({ ...answers(), [askKey(ask)]: { state: "loading" } });
  send?.(ask);
  askTimer = setTimeout(onAskTimeout, ASK_TIMEOUT_MS);
}
