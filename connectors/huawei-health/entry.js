// Huawei Health in-node entry — QuickJS VM (runtime/crates/mundus-connectors),
// plain script, no Node APIs, self-contained (the installer copies only this
// file). Contract v3 (docs/connectors.md): main({stream:{seq,text,done,
// fileName,totalBytes}}) once per window on ONE persisted VM (host:
// load_entry once + call_main per window); the scanner extracts one complete
// top-level array element at a time (nesting- and string-escape-aware), so
// the carry is bounded by the largest entry; done:true returns the one-shot
// result shape; a re-sent seq is a no-op; post-done calls replay the result.
// main({fileName,text}) one-shot is UNCHANGED; no input / no text → ready.
// IDs: "huawei-health-workout-<digest53>" of startTimeMs + sportType only —
// factual fields a re-export does not edit; ids DIFFER from the Node CLI
// sha256 ids — do not mix paths. WRITES:
// mundus.objects.upsert({id,typeId,title?,props,content?}), host-validated
// against the closed core.workout schema. Permissions: objects.list,
// objects.upsert. Limits (Node CLI keeps the full pipeline): no partTimeMap
// repair, no attribute-marker summary, raw-entry content, no live sync.

var SOURCE = "huawei-health";
var TYPE_ID = "core.workout";
var ENTRY_VERSION = "0.3.0"; // must equal connector.json "version"
var SEPARATOR = "\u0000";

// Persisted parse state for the streaming session on this VM (the host runs
// one VM per importId). One-shot runs never touch it.
var STREAM = null;

// Deterministic 53-bit string hash (cyrb53-style); only derives object ids.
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

function stableStringify(value) {
  if (Array.isArray(value)) return "[" + value.map(stableStringify).join(",") + "]";
  if (value === null || typeof value !== "object") return JSON.stringify(value ?? null);
  var keys = Object.keys(value).sort();
  var parts = keys.map((key) => JSON.stringify(key) + ":" + stableStringify(value[key]));
  return "{" + parts.join(",") + "}";
}

function isPlainObject(value) {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function round(value, digits) {
  var factor = Math.pow(10, digits);
  return Math.round(value * factor) / factor;
}

function problem(problems, message) {
  problems.push(message);
  return null;
}

function overlay(target, source) {
  var keys = Object.keys(source);
  for (var i = 0; i < keys.length; i += 1) target[keys[i]] = source[keys[i]];
  return target;
}

// Sets the session's fatal error and stops the scanner.
function stop(S, message) {
  S.fatal = message;
  return false;
}

// Sport codes mirror connectors/huawei-health/sport.mjs.
var SPORT_TYPES = {
  2: { activity: "hike", name: "Mountain hike" },
  3: { activity: "cycle", name: "Cycle" },
  4: { activity: "run", name: "Run" },
  5: { activity: "walk", name: "Walk" },
  101: { activity: "run", name: "Indoor run" },
  102: { activity: "swim", name: "Pool swim" },
  103: { activity: "cycle", name: "Indoor cycle" },
  104: { activity: "swim", name: "Open water swim" },
  111: { activity: "cross-trainer", name: "Cross trainer" },
  117: { activity: "other", name: "Other" },
  118: { activity: "run", name: "Cross-country run" },
  145: { activity: "crossfit", name: "Crossfit" },
  262: { activity: "swim", name: "Pool swim" },
  282: { activity: "hike", name: "Hike" },
};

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
    var head = "export is not readable JSON in-node (" + error.message + ")";
    var tail =
      "; the partTimeMap repair is Node-path only — import with connectors/huawei-health/cli.mjs";
    return { error: head + tail };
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
  var bad = typeof value !== "number" || !isFinite(value) || value < 0;
  if (!bad) return { present: true, value: value };
  problems.push(label + ": " + field + " is not a number >= 0");
  return { present: true, value: null, invalid: true };
}

// One activity entry as plain data; the entry wins over its summary on the
// fields both carry. A missing duration is refused rather than defaulted —
// a guessed duration would be invented data.
function readActivity(entry, label, recordDay, problems) {
  if (!isPlainObject(entry)) return problem(problems, label + ": not an object");
  var summary = summaryOf(entry, label, problems);
  if (summary === null) return null;
  var merged = overlay(overlay({}, summary), entry);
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
  // A seconds-vs-milliseconds confusion would land in 1970; refuse it.
  var implausible = isNaN(start.getTime()) || year < 2000 || year > 2100;
  if (implausible) {
    return problem(problems, tag + "startTime is not a plausible epoch milliseconds");
  }
  var totalTime = numberField(merged, "totalTime", label, problems);
  if (totalTime.invalid) return null;
  if (!totalTime.present) return problem(problems, tag + "totalTime is missing");
  var distance = numberField(merged, "totalDistance", label, problems);
  if (distance.invalid) return null;
  var calories = numberField(merged, "totalCalories", label, problems);
  if (calories.invalid) return null;
  var row = { label: label, sportType: sportType, startTimeMs: startTime };
  row.startedAt = start.toISOString();
  row.timeZone = typeof merged.timeZone === "string" ? merged.timeZone : null;
  row.durationMs = totalTime.value;
  row.durationSec = Math.round(totalTime.value / 1000);
  row.distanceM = distance.present ? round(distance.value, 2) : null;
  row.totalDistance = distance.present ? distance.value : null;
  row.calories = calories.present ? Math.round(calories.value / 1000) : null;
  row.totalCalories = calories.present ? calories.value : null;
  row.raw = entry;
  row.recordDay = typeof recordDay === "number" ? recordDay : null;
  return row;
}

// One root entry: a day-grouped wrapper (motionPathData) or a flat activity.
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
  if (parsed.error) return { error: parsed.error };
  var rows = [];
  var problems = [];
  for (var i = 0; i < parsed.root.length; i += 1) readEntry(parsed.root[i], i, problems, rows);
  return { rows: rows, problems: problems };
}

function buildWorkoutDrafts(rows, fileName) {
  var problems = [];
  var claimed = {};
  var drafts = [];
  for (var i = 0; i < rows.length; i += 1) {
    var row = rows[i];
    var identity = row.startTimeMs + SEPARATOR + row.sportType;
    if (claimed[identity] !== undefined) {
      problems.push(row.label + ": duplicates " + claimed[identity] + " (same start and sport)");
      continue;
    }
    claimed[identity] = row.label;
    var sport = sportTypeInfo(row.sportType);
    var digest = digestOf(identity);
    var objectId = "huawei-health-workout-" + digest;
    var sourceId = SOURCE + ":" + digest;
    // Content carries the raw entry — nothing the file said is dropped; the
    // canonical content shape is a Node-path product (documented limit).
    var sportContent = { code: row.sportType, name: sport.name, activity: sport.activity };
    sportContent.known = sport.known;
    var workoutContent = { startTimeMs: row.startTimeMs, timeZone: row.timeZone };
    workoutContent.startedAt = row.startedAt;
    workoutContent.durationMs = row.durationMs;
    workoutContent.totalDistance = row.totalDistance;
    workoutContent.totalCalories = row.totalCalories;
    var props = { activity: sport.activity, startedAt: row.startedAt };
    props.durationSec = row.durationSec;
    props.distanceM = row.distanceM;
    props.avgHeartRate = null;
    props.calories = row.calories;
    props.exercises = [];
    props.source = SOURCE;
    props.sourceId = sourceId;
    var health = { version: 1, fileName: fileName, sport: sportContent, workout: workoutContent };
    health.recordDay = row.recordDay;
    health.raw = row.raw;
    drafts.push({
      objectId: objectId,
      sourceId: sourceId,
      title: sport.name + " " + row.startedAt.slice(0, 10),
      props: props,
      content: { huaweiHealth: health },
    });
  }
  return { drafts: drafts, problems: problems };
}

function conflict(reason) {
  return { action: "conflict", reason: reason };
}

function classifyExisting(existing, draft) {
  if (existing === undefined || existing === null) return { action: "create", reason: "" };
  if (existing.typeId !== TYPE_ID)
    return conflict("id is already a " + existing.typeId + " object");
  var props = existing.propsJson || {};
  if (props.source !== SOURCE) return conflict("id belongs to source " + String(props.source));
  if (props.sourceId !== draft.sourceId) return conflict("id was imported from another export");
  var same =
    stableStringify(existing.propsJson) === stableStringify(draft.props) &&
    stableStringify(existing.contentJson) === stableStringify(draft.content);
  if (same) return { action: "skip", reason: "unchanged" };
  return { action: "update", reason: "" };
}

function runConvergence(drafts) {
  var ids = drafts.map((draft) => draft.objectId);
  var listed = ids.length === 0 ? [] : mundus.objects.list({ ids: ids });
  var existing = {};
  var list = listed || [];
  for (var i = 0; i < list.length; i += 1) existing[list[i].id] = list[i];
  var counts = { create: 0, update: 0, skip: 0, conflict: 0, failed: 0 };
  var items = [];
  for (i = 0; i < drafts.length; i += 1) {
    var draft = drafts[i];
    var stored = existing[draft.objectId];
    var decision = classifyExisting(stored, draft);
    var action = decision.action,
      reason = decision.reason;
    if (action === "create" || action === "update") {
      // The host owns the envelope (typeVersion, timestamps) and validates
      // props against the closed core.workout schema (PR #392).
      var renamed = stored && typeof stored.title === "string" && stored.title !== "";
      try {
        mundus.objects.upsert({
          id: draft.objectId,
          typeId: TYPE_ID,
          title: renamed ? stored.title : draft.title,
          props: draft.props,
          content: draft.content,
        });
      } catch (error) {
        action = "failed";
        reason = String(error && error.message ? error.message : error);
      }
    }
    counts[action] += 1;
    items.push({ id: draft.objectId, title: draft.title, action: action, reason: reason });
  }
  return { counts: counts, items: items };
}

function ready() {
  // Remote activation (no input) and any input without a string `text`:
  // a health/status answer, never an import, no SDK calls.
  return { status: "ready", connector: SOURCE, version: ENTRY_VERSION };
}

function fail(result, error, problems) {
  result.error = error;
  if (problems) result.problems = problems;
  return result;
}

function newResult() {
  return { ok: false, connector: SOURCE, error: "", problems: [], counts: null, items: [] };
}

// The shared finish, one-shot and streaming alike: a fatal parse error or
// any row problem refuses the import; otherwise the drafts converge.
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

function streamBegin(fileName) {
  var S = { fileName: fileName, carry: "", rows: [], problems: [], index: 0, resume: 0 };
  S.phase = "start";
  S.elemStart = -1;
  S.depth = 0;
  S.inString = false;
  S.escaped = false;
  S.lastSeq = -1;
  S.fatal = null;
  S.result = null;
  return S;
}

function isSpace(ch) {
  return ch === " " || ch === "\t" || ch === "\n" || ch === "\r";
}

// Append one window and run the scanner to the next data need; then drop
// everything before the unprocessed suffix, so the carry stays bounded by
// the largest single entry and per-window work is O(window + carry).
function scanWindow(S, text) {
  var fresh = S.carry === "" && S.phase === "start" && S.index === 0 && S.resume === 0;
  S.carry += text;
  if (fresh && S.carry.charCodeAt(0) === 0xfeff) S.carry = S.carry.slice(1); // BOM
  for (;;) {
    if (S.fatal !== null || !scanStep(S)) break;
  }
  var cut = S.elemStart >= 0 ? S.elemStart : S.resume;
  S.carry = S.carry.slice(cut);
  S.resume -= cut;
  if (S.elemStart >= 0) S.elemStart -= cut;
}

// One scanner step; returns true when it consumed input. All scan state
// persists in S, so an element, a string or an escape pair split across
// windows still parses. Phases: start → first | element | comma → done.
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
  readEntry(entry, S.index, S.problems, S.rows);
  S.index += 1;
  S.elemStart = -1;
  S.phase = "comma";
  S.resume = complete;
  return true;
}

function streamFeed(S, text, done) {
  if (S.fatal === null) scanWindow(S, text);
  if (!done) return { ok: true, stream: { entries: S.index, problems: S.problems.length } };
  if (S.fatal === null && S.phase === "start") S.fatal = "export root is not an array of entries";
  var open = S.elemStart >= 0 ? "export ends inside an entry" : "export array is not closed";
  if (S.fatal === null && S.phase !== "start" && S.phase !== "done") S.fatal = open;
  return streamFinish(S);
}

function streamFinish(S) {
  var finished = finishRows(newResult(), S.fileName, S.fatal, S.problems, S.rows);
  S.result = finished;
  return finished;
}

// Streaming session entry: one call per window on the persisted VM.
function streamMain(stream) {
  var name = typeof stream.fileName === "string" ? stream.fileName : null;
  if (STREAM === null) STREAM = streamBegin(name);
  var S = STREAM;
  if (S.result !== null) return S.result; // post-finish calls replay the cached result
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
  var stream =
    input !== null && typeof input === "object" && !Array.isArray(input) ? input.stream : null;
  if (stream && typeof stream === "object") return streamMain(stream);
  if (input === null || typeof input !== "object" || Array.isArray(input)) return ready();
  if (typeof input.text !== "string") return ready();
  var result = newResult();
  if (typeof mundus === "undefined" || !mundus || !mundus.objects) {
    return fail(result, "the mundus SDK global is not installed");
  }
  var read = readExport(input.text);
  if (read.error) return fail(result, read.error);
  var fileName = typeof input.fileName === "string" ? input.fileName : null;
  return finishRows(result, fileName, null, read.problems, read.rows);
}
