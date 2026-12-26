// Huawei Health in-node entry — QuickJS VM, plain script, no Node APIs,
// self-contained (the installer copies only this file). Contract v4, variant Б
// two-phase import (docs/connectors.md). Phase 1 (stream windows): the scanner
// extracts one top-level element at a time, readEntry parses each activity and
// stages it via mundus.import.stage({seq, identityKey, payload}) (identityKey =
// startTimeMs+sportType), VM memory O(carry + one element); done returns
// {ok, counts} (zero on success; any problem/fatal is an error — the host
// discards the spool, publishes ZERO); re-sent seq no-op, post-done replays.
// Phase 2 (group windows): main({group:{identityKey,rows,done,groupIndex,
// groupCount}}) — the host groups staged records by identityKey (intra-file
// dedup via the claimed map); done builds the full draft, converges via
// objects.list by this workout's id, answers {ok, decision, upsert?, item?}.
// Legacy one-shot main({fileName,text}) UNCHANGED (whole-file JSON.parse,
// direct objects.upsert, full result). No input → ready answer. IDs:
// "huawei-health-workout-<digest53>" of startTimeMs+sportType only. Permissions:
// objects.list, objects.upsert (import.stage gated by objects.upsert).

var SOURCE = "huawei-health";
var TYPE_ID = "core.workout";
var ENTRY_VERSION = "0.3.0"; // must equal connector.json "version"
var SEPARATOR = "\u0000";
var PARSE_TAIL =
  "; the partTimeMap repair is Node-path only — import with connectors/huawei-health/cli.mjs";
var STREAM = null;
var GROUP = null;
var CLAIMED = {};

function digestOf(text) {
  var h1 = 0xdeadbeef;
  var h2 = 0x41c6ce57;
  for (var i = 0; i < text.length; i += 1) {
    var ch = text.charCodeAt(i);
    h1 = Math.imul(h1 ^ ch, 2654435761);
    h2 = Math.imul(h2 ^ ch, 1597334677);
  }
  h1 = Math.imul(h1 ^ (h1 >>> 16), 2246822507) ^ Math.imul(h2 ^ (h2 >>> 13), 3266489909);
  h2 = Math.imul(h2 ^ (h2 >>> 16), 2246822507) ^ Math.imul(h1 ^ (h1 >>> 13), 3266489909);
  return (h2 >>> 0).toString(16).padStart(8, "0") + (h1 >>> 0).toString(16).padStart(8, "0");
}
function stableStringify(v) {
  if (Array.isArray(v)) return "[" + v.map(stableStringify).join(",") + "]";
  if (v === null || typeof v !== "object") return JSON.stringify(v ?? null);
  var keys = Object.keys(v).sort();
  var parts = keys.map((k) => JSON.stringify(k) + ":" + stableStringify(v[k]));
  return "{" + parts.join(",") + "}";
}
var isPlainObject = (v) => typeof v === "object" && v !== null && !Array.isArray(v);
var round = (v, d) => Math.round(v * Math.pow(10, d)) / Math.pow(10, d);
var problem = (problems, message) => (problems.push(message), null);
var stop = (S, message) => ((S.fatal = message), false);
var isSpace = (ch) => ch === " " || ch === "\t" || ch === "\n" || ch === "\r";
// Sport codes mirror connectors/huawei-health/sport.mjs (code:activity:name).
var SPORT_CSV =
  "2:hike:Mountain hike;3:cycle:Cycle;4:run:Run;5:walk:Walk;101:run:Indoor run;102:swim:Pool swim;" +
  "103:cycle:Indoor cycle;104:swim:Open water swim;111:cross-trainer:Cross trainer;117:other:Other;" +
  "118:run:Cross-country run;145:crossfit:Crossfit;262:swim:Pool swim;282:hike:Hike";
var SPORT_TYPES = {};
SPORT_CSV.split(";").forEach((part) => {
  var p = part.split(":");
  SPORT_TYPES[+p[0]] = { activity: p[1], name: p[2] };
});
function sportTypeInfo(code) {
  var known = SPORT_TYPES[code];
  if (known !== undefined) return { activity: known.activity, name: known.name, known: true };
  return { activity: "other", name: "Other", known: false };
}
function parseExportRoot(text) {
  var source = text.charCodeAt(0) === 0xfeff ? text.slice(1) : text;
  var root;
  try {
    root = JSON.parse(source);
  } catch (error) {
    return { error: "export is not readable JSON in-node (" + error.message + ")" + PARSE_TAIL };
  }
  if (!Array.isArray(root)) return { error: "export root is not an array of entries" };
  return { root: root };
}
function summaryOf(entry, label, problems) {
  if (typeof entry.summaryData !== "string") return {};
  try {
    return JSON.parse(entry.summaryData);
  } catch (error) {
    return problem(problems, label + ": summaryData is not readable JSON");
  }
}
function numberField(merged, field, label, problems) {
  var value = merged[field];
  if (value === undefined || value === null) return { present: false, value: null };
  if (typeof value === "number" && isFinite(value) && value >= 0) return { present: true, value };
  problems.push(label + ": " + field + " is not a number >= 0");
  return { present: true, value: null, invalid: true };
}

function readActivity(entry, label, recordDay, problems) {
  if (!isPlainObject(entry)) return problem(problems, label + ": not an object");
  var summary = summaryOf(entry, label, problems);
  if (summary === null) return null;
  var merged = Object.assign({}, summary, entry);
  var tag = label + ": ";
  var sportType = merged.sportType;
  var sportBad = typeof sportType !== "number" || !isFinite(sportType);
  if (!sportBad) sportBad = Math.floor(sportType) !== sportType;
  if (sportBad) return problem(problems, tag + "sportType is not an integer");
  var startTime = merged.startTime;
  if (typeof startTime !== "number" || !isFinite(startTime)) {
    return problem(problems, tag + "startTime is not a number");
  }
  var start = new Date(startTime);
  var year = start.getUTCFullYear();
  if (isNaN(start.getTime()) || year < 2000 || year > 2100) {
    return problem(problems, tag + "startTime is not a plausible epoch milliseconds");
  }
  var totalTime = numberField(merged, "totalTime", label, problems);
  if (totalTime.invalid) return null;
  if (!totalTime.present) return problem(problems, tag + "totalTime is missing");
  var distance = numberField(merged, "totalDistance", label, problems);
  if (distance.invalid) return null;
  var calories = numberField(merged, "totalCalories", label, problems);
  if (calories.invalid) return null;
  var row = { label: label, sportType: sportType, startTimeMs: startTime, raw: entry };
  row.startedAt = start.toISOString();
  row.timeZone = typeof merged.timeZone === "string" ? merged.timeZone : null;
  row.durationMs = totalTime.value;
  row.durationSec = Math.round(totalTime.value / 1000);
  row.distanceM = distance.present ? round(distance.value, 2) : null;
  row.totalDistance = distance.present ? distance.value : null;
  row.calories = calories.present ? Math.round(calories.value / 1000) : null;
  row.totalCalories = calories.present ? calories.value : null;
  row.recordDay = typeof recordDay === "number" ? recordDay : null;
  return row;
}
function readEntry(entry, index, problems, rows) {
  var label = "entry " + (index + 1);
  if (isPlainObject(entry) && Array.isArray(entry.motionPathData)) {
    for (var j = 0; j < entry.motionPathData.length; j += 1) {
      var sub = label + " activity " + (j + 1);
      var row = readActivity(entry.motionPathData[j], sub, entry.recordDay, problems);
      if (row !== null) rows.push(row);
    }
    return;
  }
  var single = readActivity(entry, label, null, problems);
  if (single !== null) rows.push(single);
}
function readExport(text) {
  var parsed = parseExportRoot(text);
  if (parsed.error) return parsed;
  var rows = [];
  var problems = [];
  for (var i = 0; i < parsed.root.length; i += 1) readEntry(parsed.root[i], i, problems, rows);
  return { rows: rows, problems: problems };
}
// One activity row -> one draft; `claimed` persists across phase-2 groups.
function buildWorkoutDraft(row, fileName, claimed) {
  var identity = row.startTimeMs + SEPARATOR + row.sportType;
  if (claimed[identity] !== undefined) {
    var dup = row.label + ": duplicates " + claimed[identity] + " (same start and sport)";
    return { draft: null, problem: dup };
  }
  claimed[identity] = row.label;
  var sport = sportTypeInfo(row.sportType);
  var digest = digestOf(identity);
  var objectId = "huawei-health-workout-" + digest;
  var sourceId = SOURCE + ":" + digest;
  var sportContent = { code: row.sportType, name: sport.name, activity: sport.activity };
  sportContent.known = sport.known;
  var workoutContent = { startTimeMs: row.startTimeMs, timeZone: row.timeZone };
  workoutContent.startedAt = row.startedAt;
  workoutContent.durationMs = row.durationMs;
  workoutContent.totalDistance = row.totalDistance;
  workoutContent.totalCalories = row.totalCalories;
  var props = { activity: sport.activity, startedAt: row.startedAt, durationSec: row.durationSec };
  props.distanceM = row.distanceM;
  props.avgHeartRate = null;
  props.calories = row.calories;
  props.exercises = [];
  props.source = SOURCE;
  props.sourceId = sourceId;
  var health = { version: 1, fileName: fileName, sport: sportContent, workout: workoutContent };
  health.recordDay = row.recordDay;
  health.raw = row.raw;
  var title = sport.name + " " + row.startedAt.slice(0, 10);
  var draft = { objectId: objectId, sourceId: sourceId, title: title, props: props };
  draft.content = { huaweiHealth: health };
  return { draft: draft, problem: null };
}
function buildWorkoutDrafts(rows, fileName, claimed) {
  var problems = [];
  var drafts = [];
  claimed = claimed || {};
  for (var i = 0; i < rows.length; i += 1) {
    var built = buildWorkoutDraft(rows[i], fileName, claimed);
    if (built.draft === null) problems.push(built.problem);
    else drafts.push(built.draft);
  }
  return { drafts: drafts, problems: problems };
}
function classifyExisting(existing, draft) {
  if (existing === undefined || existing === null) return { action: "create", reason: "" };
  var props = existing.propsJson || {};
  var reason = "";
  if (existing.typeId !== TYPE_ID) reason = "id is already a " + existing.typeId + " object";
  else if (props.source !== SOURCE) reason = "id belongs to source " + String(props.source);
  else if (props.sourceId !== draft.sourceId) reason = "id was imported from another export";
  if (reason !== "") return { action: "conflict", reason: reason };
  var same =
    stableStringify(existing.propsJson) === stableStringify(draft.props) &&
    stableStringify(existing.contentJson) === stableStringify(draft.content);
  if (same) return { action: "skip", reason: "unchanged" };
  return { action: "update", reason: "" };
}
// Convergence core: list, classify, build the envelope (rename-preserving).
// No write here — legacy upserts, phase 2 returns the envelope.
function convergeDrafts(drafts) {
  var ids = drafts.map((draft) => draft.objectId);
  var listed = ids.length === 0 ? [] : mundus.objects.list({ ids: ids });
  var existing = {};
  var list = listed || [];
  for (var i = 0; i < list.length; i += 1) existing[list[i].id] = list[i];
  var decisions = [];
  for (i = 0; i < drafts.length; i += 1) {
    var draft = drafts[i];
    var stored = existing[draft.objectId];
    var dec = classifyExisting(stored, draft);
    var envelope = null;
    if (dec.action === "create" || dec.action === "update") {
      var renamed = stored && typeof stored.title === "string" && stored.title !== "";
      envelope = { id: draft.objectId, typeId: TYPE_ID, props: draft.props };
      envelope.content = draft.content;
      envelope.title = renamed ? stored.title : draft.title;
    }
    decisions.push({ draft: draft, action: dec.action, reason: dec.reason, envelope: envelope });
  }
  return decisions;
}
function runConvergence(drafts) {
  var decisions = convergeDrafts(drafts);
  var counts = { create: 0, update: 0, skip: 0, conflict: 0, failed: 0 };
  var items = [];
  for (var i = 0; i < decisions.length; i += 1) {
    var d = decisions[i];
    var action = d.action;
    var reason = d.reason;
    if (d.envelope !== null) {
      try {
        mundus.objects.upsert(d.envelope);
      } catch (error) {
        action = "failed";
        reason = String(error && error.message ? error.message : error);
      }
    }
    counts[action] += 1;
    items.push({ id: d.draft.objectId, title: d.draft.title, action: action, reason: reason });
  }
  return { counts: counts, items: items };
}
function ready() {
  return { status: "ready", connector: SOURCE, version: ENTRY_VERSION };
}
function fail(result, error, problems) {
  result.error = error;
  if (problems) result.problems = problems;
  return result;
}
function refuse(error, problems) {
  return fail({ ok: false, connector: SOURCE, error: "" }, error, problems);
}
function newResult() {
  return { ok: false, connector: SOURCE, error: "", problems: [], counts: null, items: [] };
}
function finishRows(result, fileName, fatal, problems, rows) {
  if (fatal !== null) return fail(result, fatal);
  if (problems.length > 0) {
    return fail(result, problems.length + " entr(y/ies) cannot be imported", problems);
  }
  if (rows.length === 0) return fail(result, "the file holds no activity");
  var built = buildWorkoutDrafts(rows, fileName);
  if (built.problems.length > 0) {
    return fail(result, built.problems.length + " activity cannot be imported", built.problems);
  }
  if (built.drafts.length === 0) return fail(result, "the file holds no activity");
  var converged = runConvergence(built.drafts);
  result.ok = true;
  result.counts = converged.counts;
  result.items = converged.items;
  return result;
}

function streamBegin(name) {
  var S = { fileName: name, carry: "", phase: "start", elemStart: -1, depth: 0, resume: 0 };
  S.index = 0;
  S.inString = false;
  S.escaped = false;
  S.problems = [];
  S.staged = 0;
  S.lastSeq = -1;
  S.fatal = null;
  S.result = null;
  return S;
}
function scanWindow(S, text) {
  var fresh = S.carry === "" && S.phase === "start" && S.index === 0 && S.resume === 0;
  S.carry += text;
  if (fresh && S.carry.charCodeAt(0) === 0xfeff) S.carry = S.carry.slice(1);
  for (;;) {
    if (S.fatal !== null || !scanStep(S)) break;
  }
  var cut = S.elemStart >= 0 ? S.elemStart : S.resume;
  S.carry = S.carry.slice(cut);
  S.resume -= cut;
  if (S.elemStart >= 0) S.elemStart -= cut;
}
// One scanner step (true = consumed); all state persists in S, so window
// splits of elements, strings and escape pairs still parse.
function scanStep(S) {
  var i = S.resume;
  if (S.phase === "start" || S.phase === "done") {
    while (i < S.carry.length && isSpace(S.carry.charAt(i))) i += 1;
    S.resume = i;
    if (i >= S.carry.length) return false;
    if (S.phase === "done") return stop(S, "unexpected text after the export array");
    if (S.carry.charAt(i) !== "[") return stop(S, "export root is not an array of entries");
    S.phase = "first";
    S.resume = i + 1;
    return true;
  }
  if (S.elemStart < 0) {
    while (i < S.carry.length && isSpace(S.carry.charAt(i))) i += 1;
    if (i >= S.carry.length) {
      S.resume = i;
      return false;
    }
    var head = S.carry.charAt(i);
    if (head === "]" || head === ",") {
      var okEnd = head === "]" && S.phase !== "element";
      var okSep = head === "," && S.phase === "comma";
      if (!okEnd && !okSep) return stop(S, "malformed separator in the export array");
      S.phase = okEnd ? "done" : "element";
      S.resume = i + 1;
      return true;
    }
    if (S.phase === "comma") return stop(S, "expected , or ] after an export entry");
    S.elemStart = i;
    S.depth = 0;
    S.inString = false;
    S.escaped = false;
  }
  var complete = -1;
  while (i < S.carry.length) {
    var ch = S.carry.charAt(i);
    if (S.inString) {
      if (S.escaped) S.escaped = false;
      else if (ch === "\\") S.escaped = true;
      else if (ch === '"') S.inString = false;
    } else if (ch === '"') S.inString = true;
    else if (S.depth === 0 && (ch === "," || ch === "]")) {
      complete = i;
      break;
    } else if (ch === "{" || ch === "[") S.depth += 1;
    else if (ch === "}" || ch === "]") {
      S.depth -= 1;
      if (S.depth < 0) return stop(S, "unbalanced brackets in the export JSON");
      if (S.depth === 0) {
        complete = i + 1;
        break;
      }
    }
    i += 1;
  }
  if (complete < 0) {
    S.resume = i;
    return false;
  }
  var entry;
  try {
    entry = JSON.parse(S.carry.slice(S.elemStart, complete));
  } catch (error) {
    var why = "export entry " + (S.index + 1) + " is not readable JSON in-node";
    return stop(S, why + ": " + error.message);
  }
  var portionRows = [];
  readEntry(entry, S.index, S.problems, portionRows);
  S.index += 1;
  for (var r = 0; r < portionRows.length; r += 1) stageRow(S, portionRows[r]);
  S.elemStart = -1;
  S.phase = "comma";
  S.resume = complete;
  return true;
}
function stageRow(S, row) {
  var key = row.startTimeMs + SEPARATOR + row.sportType;
  var record = { seq: S.staged, identityKey: key, payload: row };
  try {
    var receipt = mundus.import.stage(record);
    if (!receipt || receipt.ok !== true) return stop(S, "the import stage refused a row");
  } catch (error) {
    return stop(S, String(error && error.message ? error.message : error));
  }
  S.staged += 1;
}
function streamFeed(S, text, done) {
  if (S.fatal === null) scanWindow(S, text);
  if (!done) return { ok: true, stream: { entries: S.index, problems: S.problems.length } };
  if (S.fatal === null && S.phase === "start") S.fatal = "export root is not an array of entries";
  var open = S.elemStart >= 0 ? "export ends inside an entry" : "export array is not closed";
  if (S.fatal === null && S.phase !== "start" && S.phase !== "done") S.fatal = open;
  return streamFinish(S);
}
// Phase-1 done: parse verdict only (counts zero; any problem/fatal is an error,
// so the host discards the spool); final counts come from phase 2.
function streamFinish(S) {
  var result = newResult();
  if (S.fatal !== null) fail(result, S.fatal);
  else if (S.problems.length > 0) {
    fail(result, S.problems.length + " entr(y/ies) cannot be imported", S.problems);
  } else if (S.staged === 0) fail(result, "the file holds no activity");
  else {
    result.ok = true;
    result.counts = { create: 0, update: 0, skip: 0, conflict: 0, failed: 0 };
  }
  S.result = result;
  return result;
}
// Phase 2: one group window; rows accumulate across windows; done builds,
// converges, answers {ok, decision, upsert?, item?}.
function groupMain(group) {
  if (GROUP === null) GROUP = { identityKey: group.identityKey, rows: [] };
  else if (GROUP.identityKey !== group.identityKey) {
    return refuse("group window identityKey changed mid-group");
  }
  var rows = Array.isArray(group.rows) ? group.rows : [];
  for (var i = 0; i < rows.length; i += 1) GROUP.rows.push(rows[i]);
  if (group.done !== true) return { ok: true };
  var g = GROUP;
  GROUP = null;
  return finishGroup(g);
}
function finishGroup(g) {
  var S = STREAM;
  if (S === null) return refuse("no phase-1 stream session on this VM");
  if (g.rows.length === 0) return refuse("group window completed with no rows");
  var built = buildWorkoutDrafts(g.rows, S.fileName, CLAIMED);
  if (built.problems.length > 0) {
    return refuse(built.problems.length + " activity cannot be imported", built.problems);
  }
  if (built.drafts.length !== 1) return refuse("group window holds multiple distinct activities");
  var decisions;
  try {
    decisions = convergeDrafts(built.drafts);
  } catch (error) {
    return refuse(String(error && error.message ? error.message : error));
  }
  var d = decisions[0];
  var answer = { ok: true, connector: SOURCE, decision: d.action };
  answer.item = { id: d.draft.objectId, title: d.draft.title, action: d.action, reason: d.reason };
  if (d.envelope !== null) answer.upsert = d.envelope;
  return answer;
}
function streamMain(stream) {
  if (STREAM === null) {
    STREAM = streamBegin(typeof stream.fileName === "string" ? stream.fileName : null);
    var imp = typeof mundus !== "undefined" && mundus && mundus.import;
    var stage = imp && imp.stage;
    if (typeof stage !== "function") STREAM.fatal = "streaming import requires mundus.import.stage";
  }
  var S = STREAM;
  if (S.result !== null) return S.result;
  var seq = typeof stream.seq === "number" && isFinite(stream.seq) ? stream.seq : 0;
  if (seq <= S.lastSeq) return { ok: true, stream: { seq: S.lastSeq, entries: S.index } };
  if (typeof stream.text !== "string") {
    return { ok: false, connector: SOURCE, error: "stream window has no text" };
  }
  S.lastSeq = seq;
  if (S.fatal === null && (typeof mundus === "undefined" || !mundus || !mundus.objects)) {
    S.fatal = "the mundus SDK global is not installed";
  }
  return streamFeed(S, stream.text, stream.done === true);
}

function main(input) {
  var object = input !== null && typeof input === "object" && !Array.isArray(input) ? input : null;
  if (object === null) return ready();
  if (object.stream && typeof object.stream === "object") return streamMain(object.stream);
  if (object.group && typeof object.group === "object") return groupMain(object.group);
  if (typeof object.text !== "string") return ready();
  // Legacy local one-shot: whole-file JSON parse, direct upserts — unchanged.
  var result = newResult();
  if (typeof mundus === "undefined" || !mundus || !mundus.objects) {
    return fail(result, "the mundus SDK global is not installed");
  }
  var read = readExport(object.text);
  if (read.error) return fail(result, read.error);
  var fileName = typeof object.fileName === "string" ? object.fileName : null;
  return finishRows(result, fileName, null, read.problems, read.rows);
}
