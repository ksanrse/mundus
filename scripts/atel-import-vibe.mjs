#!/usr/bin/env node
// Import Vibe session journals into an atel project database (.atel/events.sqlite).
// Batch adapter: converts Vibe journal lines into atel's canonical event vocabulary
// (tool_call, tool_result, turn.started, ...) so atel's own views (actions, timeline,
// cost, report) work over harness='vibe'. Raw journals on disk stay authoritative;
// DB-bloating fields (model_input history, checkpoint skill catalogs) are dropped.
// Idempotent via atel's unique source identity. Redaction is ON by default.
// Requires `atel --project <dir> init --storage-only` first.
// Usage: node scripts/atel-import-vibe.mjs [--project DIR] [--sessions-dir DIR]
//   [--session ID] [--all] [--dry-run] [--no-redact] [--model M] [--provider P] [--tier T]

import { DatabaseSync } from "node:sqlite";
import { randomUUID } from "node:crypto";
import fs from "node:fs";
import path from "node:path";
import os from "node:os";
import { fileURLToPath } from "node:url";

const ADAPTER_VERSION = "atel-import-vibe/2";
const HARNESS = "vibe";
const MAX_PAYLOAD_BYTES = 256 * 1024;

const args = process.argv.slice(2);
const argValue = (name, fallback) => {
  const i = args.indexOf(`--${name}`);
  return i >= 0 && i + 1 < args.length ? args[i + 1] : fallback;
};
const hasFlag = (name) => args.includes(`--${name}`);

const repoRoot = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const projectDir = path.resolve(argValue("project", repoRoot));
const sessionsDir = argValue(
  "sessions-dir",
  path.join(os.homedir(), ".vibe", "logs", "session", "unified"),
);
const onlySession = argValue("session", null);
const importAll = hasFlag("all");
const dryRun = hasFlag("dry-run");
const redact = !hasFlag("no-redact");
// No structured model identity in Vibe journals; --model stamps it for atel cost.
const STAMP = {
  model: argValue("model", ""),
  provider: argValue("provider", ""),
  tier: argValue("tier", ""),
};

const dbPath = path.join(projectDir, ".atel", "events.sqlite");
if (!fs.existsSync(dbPath)) {
  console.error(`No atel database at ${dbPath}. Run: atel --project <dir> init --storage-only`);
  process.exit(1);
}

const SECRET_KEY = /token|secret|api_?key|password|authorization|credential/i;
const SECRET_VALUE =
  /(sk-[A-Za-z0-9_-]{16,}|gh[pousr]_[A-Za-z0-9]{20,}|xox[baprs]-[A-Za-z0-9-]{10,}|AKIA[0-9A-Z]{16}|[A-Za-z0-9+\/]{40,}={0,2})/g;

function redactValue(value, key = "") {
  if (typeof value === "string") {
    if (SECRET_KEY.test(key)) return "<redacted>";
    return value.replace(SECRET_VALUE, "<redacted>");
  }
  if (Array.isArray(value)) return value.map((v) => redactValue(v, key));
  if (value && typeof value === "object") {
    const out = {};
    for (const [k, v] of Object.entries(value)) out[k] = redactValue(v, k);
    return out;
  }
  return value;
}

const sameDir = (a, b) =>
  path.resolve(a).toLowerCase().replace(/\\/g, "/") ===
  path.resolve(b).toLowerCase().replace(/\\/g, "/");

function* journalLines(sessionPath) {
  const journalDir = path.join(sessionPath, "journal");
  if (!fs.existsSync(journalDir)) return;
  const files = fs
    .readdirSync(journalDir)
    .filter((f) => f.endsWith(".jsonl"))
    .sort((a, b) => parseInt(a, 10) - parseInt(b, 10));
  for (const file of files) {
    const base = path.basename(file, ".jsonl");
    const lines = fs.readFileSync(path.join(journalDir, file), "utf8").split("\n");
    for (let i = 0; i < lines.length; i++) {
      const line = lines[i].trim();
      if (line) yield { sourceEventId: `${base}:${i + 1}`, line };
    }
  }
}

const ev = (type, canonical, cols = {}) => ({
  type,
  turnId: "",
  toolCallId: "",
  toolName: "",
  canonical,
  ...cols,
});

// Map one Vibe journal payload to an atel-canonical event; intentMap
// correlates action results with their intents by action_id.
function mapPayload(p, intentMap) {
  const req = p.request && typeof p.request === "object" ? p.request : {};

  if (typeof p.method === "string") {
    if (p.method === "turn/start") {
      const turnId = String(p.client_command_id || "");
      return ev(
        "turn.started",
        {
          type: "turn.started",
          turnId,
          clientUserMessageId: p.params?.clientUserMessageId || "",
        },
        { turnId },
      );
    }
    return ev(p.method, { type: p.method, params: p.params ?? null });
  }

  if (typeof p.kind === "string" && p.action_id) {
    const actionId = String(p.action_id);
    if (p.kind === "tool") {
      const call = req.call && typeof req.call === "object" ? req.call : {};
      const turnId = String(req.turn_id || "");
      const toolCallId = String(req.call_id || "");
      const toolName = String(call.name || "");
      intentMap.set(actionId, {
        kind: "tool",
        toolCallId,
        toolName,
        turnId,
        input: call.arguments ?? null,
      });
      return ev(
        "tool_call",
        {
          type: "tool_call",
          toolCallId,
          toolName,
          input: call.arguments ?? null,
          turnId,
          actionId,
          requestType: String(req.type || ""),
        },
        { turnId, toolCallId, toolName },
      );
    }
    if (p.kind === "completion") {
      const turnId = String(req.turn_id || "");
      intentMap.set(actionId, { kind: "completion", turnId });
      return ev(
        "llm_call",
        {
          type: "llm_call",
          turnId,
          actionId,
          purpose: String(req.purpose || ""),
          iteration: req.iteration ?? null,
        },
        { turnId },
      );
    }
    if (p.kind === "hook") {
      intentMap.set(actionId, { kind: "hook" });
      const hook = String(req.hook || "");
      return ev(
        "hook_call",
        {
          type: "hook_call",
          hook,
          actionId,
          bindingIds: req.hook_binding_ids ?? [],
        },
        { toolName: hook },
      );
    }
    if (p.kind === "approval") {
      const detail = p.routing?.detail ?? {};
      const effect = detail.effect ?? {};
      const toolName = String(effect.display?.content || "");
      intentMap.set(actionId, { kind: "approval", toolName });
      return ev(
        "tool_approval_requested",
        {
          type: "tool_approval_requested",
          toolName,
          input: effect.input ?? detail.input ?? null,
          callbackId: String(p.callback_id || p.routing?.callbackId || ""),
          choices: detail.choices ?? [],
          actionId,
        },
        { toolName },
      );
    }
    // process, filesystem, and future kinds: slim generic intent.
    intentMap.set(actionId, { kind: p.kind });
    return ev(
      p.kind,
      { type: p.kind, actionId, requestType: String(req.type || "") },
      { turnId: String(req.turn_id || "") },
    );
  }

  if (p.action_id && p.result !== undefined) {
    const actionId = String(p.action_id);
    const intent = intentMap.get(actionId);
    const inner = p.result && typeof p.result === "object" ? p.result : {};
    const innerResult = inner.result && typeof inner.result === "object" ? inner.result : {};
    const state = String(p.state || "");

    if (intent?.kind === "tool") {
      const sc =
        innerResult.structured_content && typeof innerResult.structured_content === "object"
          ? innerResult.structured_content
          : null;
      const exitCode =
        typeof sc?.returncode === "number"
          ? sc.returncode
          : typeof innerResult.returncode === "number"
            ? innerResult.returncode
            : null;
      const isError =
        state !== "succeeded" ||
        (exitCode !== null && exitCode !== 0) ||
        innerResult.isError === true;
      const toolCallId = String(inner.call_id || intent.toolCallId || "");
      return ev(
        "tool_result",
        {
          type: "tool_result",
          toolCallId,
          toolName: intent.toolName,
          input: intent.input ?? null,
          result: innerResult,
          isError,
          exit_code: exitCode,
          turnId: intent.turnId,
          actionId,
          state,
          resultType: String(inner.type || ""),
        },
        { turnId: intent.turnId, toolCallId, toolName: intent.toolName },
      );
    }
    if (intent?.kind === "completion") {
      const usage =
        innerResult.usage && typeof innerResult.usage === "object" ? innerResult.usage : {};
      // atel cost knows exactly these three native keys; the rest goes aside
      // so it is not flagged unknown_native_usage.
      const known = {};
      const rest = {};
      for (const [k, v] of Object.entries(usage)) {
        if (["input_tokens", "cached_input_tokens", "output_tokens"].includes(k)) known[k] = v;
        else rest[k] = v;
      }
      return ev(
        "llm_result",
        {
          type: "llm_result",
          turnId: intent.turnId,
          actionId,
          responseId: actionId,
          state,
          finishReason: String(innerResult.finish_reason || ""),
          usage: known,
          vibe_usage: rest,
          ...(STAMP.model ? { model: STAMP.model } : {}),
          ...(STAMP.provider ? { provider: STAMP.provider } : {}),
          ...(STAMP.tier ? { service_tier: STAMP.tier } : {}),
        },
        { turnId: intent.turnId },
      );
    }
    if (intent?.kind === "hook") {
      const hook = String(innerResult.hook || "");
      return ev(
        "hook_result",
        {
          type: "hook_result",
          hook,
          outputType: String(innerResult.output?.type || ""),
          actionId,
          state,
        },
        { toolName: hook },
      );
    }
    if (intent?.kind === "approval") {
      return ev(
        "tool_approval_resolved",
        {
          type: "tool_approval_resolved",
          toolName: intent.toolName || "",
          actionId,
          state,
          decision: innerResult.decision ?? innerResult.output?.decision ?? null,
        },
        { toolName: intent.toolName || "" },
      );
    }
    return ev("action_result", {
      type: "action_result",
      actionId,
      state,
      resultType: String(inner.type || ""),
    });
  }

  // Projection deltas carry the conversation transcript; keep them whole.
  if (p.delta !== undefined) return ev("projection_delta", p);

  // Checkpoints embed the full skill catalog; keep counts only.
  if (p.checkpoint_capabilities !== undefined) {
    return ev("checkpoint", {
      type: "checkpoint",
      skillCount: Array.isArray(p.checkpoint_capabilities?.skills)
        ? p.checkpoint_capabilities.skills.length
        : 0,
      hookBindings: (p.checkpoint_capabilities?.hook_bindings ?? []).map((h) => h?.id ?? ""),
    });
  }

  if (p.response !== undefined) {
    return ev("command_response", {
      type: "command_response",
      clientCommandId: String(p.client_command_id || ""),
    });
  }

  // Unknown shape: store raw, type from the first key.
  return ev(Object.keys(p)[0] || "unknown", p);
}

function encodePayload(canonical) {
  let stored = JSON.stringify(redact ? redactValue(canonical) : canonical);
  if (stored.length > MAX_PAYLOAD_BYTES) {
    stored = JSON.stringify({
      type: canonical?.type || "unknown",
      truncated: true,
      originalBytes: stored.length,
      head: stored.slice(0, MAX_PAYLOAD_BYTES / 2),
    });
  }
  // atel scans payload into json.RawMessage: it must be a BLOB, not TEXT.
  return new TextEncoder().encode(stored);
}

function listSessions() {
  if (!fs.existsSync(sessionsDir)) {
    console.error(`Sessions dir not found: ${sessionsDir}`);
    process.exit(1);
  }
  const out = [];
  for (const entry of fs.readdirSync(sessionsDir, { withFileTypes: true })) {
    if (!entry.isDirectory()) continue;
    const metaPath = path.join(sessionsDir, entry.name, "meta.json");
    if (!fs.existsSync(metaPath)) continue;
    let meta;
    try {
      meta = JSON.parse(fs.readFileSync(metaPath, "utf8"));
    } catch {
      continue;
    }
    const workingDirectory = (meta.environment && meta.environment.working_directory) || "";
    if (onlySession && meta.session_id !== onlySession && entry.name !== onlySession) continue;
    if (!onlySession && !importAll && workingDirectory && !sameDir(workingDirectory, projectDir))
      continue;
    out.push({
      id: meta.session_id || entry.name,
      sourceSessionId: meta.session_id || entry.name,
      harnessVersion: String(meta.vibe_version || meta.version || ""),
      workingDirectory,
      startedAt: meta.start_time || "",
      endedAt: meta.end_time || "",
      path: path.join(sessionsDir, entry.name),
      title: meta.title || "",
    });
  }
  return out;
}

function main() {
  const sessions = listSessions();
  if (sessions.length === 0) {
    console.log("No matching Vibe sessions found.");
    return;
  }
  const db = new DatabaseSync(dbPath);
  const hasEvents = db
    .prepare("SELECT 1 FROM sqlite_master WHERE type='table' AND name='events'")
    .get();
  if (!hasEvents) {
    console.error(`No atel schema in ${dbPath}. Run: atel --project <dir> init --storage-only`);
    process.exit(1);
  }
  db.exec("INSERT OR IGNORE INTO project (singleton, id, created_at) VALUES (1, ?, ?)", [
    randomUUID().replace(/-/g, ""),
    new Date().toISOString(),
  ]);

  const insertSession = db.prepare(
    `INSERT OR IGNORE INTO sessions
     (id, harness, source_session_id, harness_version, adapter_version, working_directory, started_at, ended_at, exit_code)
     VALUES (?, ?, ?, ?, ?, ?, ?, ?, NULL)`,
  );
  const insertSource = db.prepare(
    "INSERT OR IGNORE INTO source_sessions (harness, source_session_id, session_id) VALUES (?, ?, ?)",
  );
  const insertEvent = db.prepare(
    `INSERT OR IGNORE INTO events
     (id, received_at, session_id, harness, source_session_id, harness_version, adapter_version,
      type, source_event_id, source_timestamp, agent_id, parent_agent_id, turn_id,
      tool_call_id, tool_name, working_directory, payload)
     VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)`,
  );

  let totalEvents = 0;
  let totalSkipped = 0;
  let totalDuplicates = 0;
  for (const session of sessions) {
    if (dryRun) {
      console.log(`[dry-run] ${session.id} ${session.title}`);
      continue;
    }
    let imported = 0;
    let skipped = 0;
    let duplicates = 0;
    const intentMap = new Map();
    db.exec("BEGIN");
    try {
      insertSession.run(
        session.id,
        HARNESS,
        session.sourceSessionId,
        session.harnessVersion,
        ADAPTER_VERSION,
        session.workingDirectory,
        session.startedAt,
        session.endedAt,
      );
      insertSource.run(HARNESS, session.sourceSessionId, session.id);
      for (const { sourceEventId, line } of journalLines(session.path)) {
        let parsed;
        try {
          parsed = JSON.parse(line);
        } catch {
          skipped++;
          continue;
        }
        const payload =
          parsed.payload && typeof parsed.payload === "object" ? parsed.payload : parsed;
        const mapped = mapPayload(payload, intentMap);
        const result = insertEvent.run(
          randomUUID(),
          new Date().toISOString(),
          session.id,
          HARNESS,
          session.sourceSessionId,
          session.harnessVersion,
          ADAPTER_VERSION,
          mapped.type,
          sourceEventId,
          "",
          "",
          "",
          mapped.turnId,
          mapped.toolCallId,
          mapped.toolName,
          session.workingDirectory,
          encodePayload(mapped.canonical),
        );
        if (result.changes > 0) imported++;
        else duplicates++;
      }
      db.exec("COMMIT");
    } catch (err) {
      db.exec("ROLLBACK");
      throw err;
    }
    totalEvents += imported;
    totalSkipped += skipped;
    totalDuplicates += duplicates;
    console.log(
      `${session.id}  events=${imported} duplicates=${duplicates} unparsed=${skipped}  ${session.title}`,
    );
  }
  db.close();
  if (!dryRun) {
    console.log(
      `Done. sessions=${sessions.length} events=${totalEvents} duplicates=${totalDuplicates} unparsed=${totalSkipped}`,
    );
    console.log(
      "Verify with: atel --project <dir> sessions | events | actions | timeline | report",
    );
  }
}

main();
