// Hevy in-node entry — QuickJS VM, plain script, no Node APIs, self-contained
// (the installer copies only this file). Contract v4, variant Б two-phase import
// (docs/connectors.md). Phase 1 (stream windows): parse rows incrementally,
// stage each valid row via mundus.import.stage({seq, identityKey, payload})
// (identityKey = title+startRaw), VM memory O(carry + one row); done returns
// {ok, counts:{rows:N}} (any problem/fatal is an error — the host discards
// the spool, publishes ZERO); re-sent seq no-op, post-done replays.
// Phase 2 (group windows): main({group:{identityKey,rows,done,groupIndex,
// groupCount}}) — the host groups staged records by identityKey (file order
// within an identity, so A,B,A merges into ONE workout); rows accumulate
// across windows (bounded by the largest workout); done builds the full
// workout, converges via objects.list by id, answers {ok, decision, upsert?,
// item?}; intermediate windows answer {ok:true}; ONE atomic batch publish.
// Legacy one-shot main({fileName,text}) UNCHANGED (whole file, local state,
// direct objects.upsert, full result with items). No input → ready answer.
// IDs: "hevy-workout-<digest53>" of the start instant ONLY (metadata excluded
// → re-exports update, never duplicate; same-start refused). Permissions:
// objects.list, objects.upsert (import.stage gated by objects.upsert).

var SOURCE = "hevy";
var TYPE_ID = "core.workout";
var ENTRY_VERSION = "0.3.0"; // must equal connector.json "version"
var SEPARATOR = "\u0000";
var STREAM = null;
var GROUP = null;
var CLAIMED = {};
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
function stableStringify(v) {
  if (Array.isArray(v)) return "[" + v.map(stableStringify).join(",") + "]";
  if (v === null || typeof v !== "object") return JSON.stringify(v ?? null);
  var keys = Object.keys(v).sort();
  var parts = keys.map((k) => JSON.stringify(k) + ":" + stableStringify(v[k]));
  return "{" + parts.join(",") + "}";
}
var INSTANT =
  /^(\d{4})-(\d{2})-(\d{2})(?:[T ](\d{2}):(\d{2})(?::(\d{2})(?:\.(\d{1,9}))?)?(Z|z|[+-]\d{2}:?\d{2})?)?$/;
function offsetMinutes(raw) {
  if (raw === undefined || raw === "Z" || raw === "z") return 0;
  var digits = raw.slice(1).replace(":", "");
  var hours = Number(digits.slice(0, 2)),
    minutes = Number(digits.slice(2, 4));
  if (!isFinite(hours) || !isFinite(minutes) || hours > 23 || minutes > 59) return null;
  return (raw.charAt(0) === "-" ? -1 : 1) * (hours * 60 + minutes);
}
function parseHevyInstant(raw) {
  var text = String(raw == null ? "" : raw).trim();
  if (text === "") return null;
  var m = INSTANT.exec(text);
  if (!m) return null;
  var shift = offsetMinutes(m[8]);
  if (shift === null) return null;
  var ms = Number(((m[7] || "") + "000").slice(0, 3));
  var wallClock = Date.UTC(+m[1], +m[2] - 1, +m[3], +(m[4] || 0), +(m[5] || 0), +(m[6] || 0), ms);
  if (!isFinite(wallClock)) return null;
  var wall = new Date(wallClock);
  if (wall.getUTCFullYear() !== +m[1] || wall.getUTCMonth() !== +m[2] - 1) return null;
  if (wall.getUTCDate() !== +m[3] || wall.getUTCHours() !== +(m[4] || 0)) return null;
  if (wall.getUTCMinutes() !== +(m[5] || 0)) return null;
  var parsed = new Date(wallClock - shift * 60000);
  return { iso: parsed.toISOString(), ms: parsed.getTime() };
}

function streamBegin(name, mode) {
  var S = { fileName: name, mode: mode, carry: "", headers: null, line: 1, resume: 0, rows: [] };
  S.problems = [];
  S.weightCol = null;
  S.distanceCol = null;
  S.lastSeq = -1;
  S.fatal = null;
  S.quoted = false;
  S.result = null;
  S.staged = 0;
  return S;
}
function fatal(S, message) {
  S.fatal = message;
}
function splitCells(record) {
  var cells = [];
  var field = "";
  var quoted = false;
  for (var i = 0; i < record.length; i += 1) {
    var ch = record.charAt(i);
    if (quoted && ch !== '"') field += ch;
    else if (quoted && record.charAt(i + 1) === '"') {
      field += '"';
      i += 1;
    } else if (quoted) quoted = false;
    else if (ch === '"') quoted = true;
    else if (ch === ",") {
      cells.push(field);
      field = "";
    } else field += ch;
  }
  cells.push(field);
  return cells;
}

var REQUIRED_COLUMNS = ["title", "start_time", "end_time", "exercise_title", "set_index"];
function text(value) {
  return String(value == null ? "" : value).trim();
}
function parseNumber(raw) {
  var source = text(raw);
  if (source === "") return { value: null };
  var value = Number(source.replace(",", "."));
  if (!isFinite(value)) return { invalid: source };
  return { value: value };
}
function parseInteger(raw) {
  var parsed = parseNumber(raw);
  if (parsed.invalid !== undefined) return parsed;
  if (parsed.value === null) return { value: null };
  if (Math.floor(parsed.value) !== parsed.value) return { invalid: text(raw) };
  return { value: parsed.value };
}
function unitColumn(headers, metric, imperial, label) {
  var hasMetric = headers.indexOf(metric) !== -1;
  var hasImperial = headers.indexOf(imperial) !== -1;
  if (hasMetric && hasImperial) return { error: "CSV holds both " + metric + " and " + imperial };
  if (!hasImperial) return { column: hasMetric ? metric : null };
  var error = "imperial " + label + " (" + imperial + ") not converted in-node; use Node CLI";
  return { error: error };
}
function streamHeaders(S, cells) {
  var headers = cells.map((cell) => cell.trim()),
    seen = {};
  for (var h = 0; h < headers.length; h += 1) {
    if (headers[h] === "") return fatal(S, "CSV header row holds an empty column name");
    if (seen[headers[h]]) return fatal(S, 'CSV header repeats column "' + headers[h] + '"');
    seen[headers[h]] = true;
  }
  var missing = REQUIRED_COLUMNS.filter((name) => headers.indexOf(name) === -1);
  if (missing.length > 0) {
    return fatal(S, "CSV is missing required column(s): " + missing.join(", "));
  }
  var weight = unitColumn(headers, "weight_kg", "weight_lbs", "weight");
  if (weight.error) return fatal(S, weight.error);
  var distance = unitColumn(headers, "distance_km", "distance_miles", "distance");
  if (distance.error) return fatal(S, distance.error);
  S.headers = headers;
  S.weightCol = weight.column;
  S.distanceCol = distance.column;
}
// Phase 1: stage one parsed row for the host spool; the VM keeps no rows.
function stageRow(S, row) {
  var record = { seq: S.staged, identityKey: row.title + SEPARATOR + row.startRaw, payload: row };
  try {
    var receipt = mundus.import.stage(record);
    if (!receipt || receipt.ok !== true) return fatal(S, "the import stage refused a row");
  } catch (error) {
    return fatal(S, String(error && error.message ? error.message : error));
  }
  S.staged += 1;
}

function streamRow(S, cells) {
  var line = S.line;
  if (cells.length > S.headers.length) {
    return fatal(S, "CSV line " + line + " has more cells than the header has columns");
  }
  var fields = {};
  for (var c = 0; c < S.headers.length; c += 1) fields[S.headers[c]] = cells[c] || "";
  var bad = (message) => S.problems.push("record " + line + ": " + message);
  var start = parseHevyInstant(fields.start_time),
    exerciseTitle = text(fields.exercise_title);
  var si = parseInteger(fields.set_index),
    reps = parseInteger(fields.reps);
  var heavy = S.weightCol === null ? { value: null } : parseNumber(fields[S.weightCol]);
  var far = S.distanceCol === null ? { value: null } : parseNumber(fields[S.distanceCol]);
  var duration = parseNumber(fields.duration_seconds);
  if (start === null) return bad('start_time "' + text(fields.start_time) + '" is not a timestamp');
  if (exerciseTitle === "") return bad("exercise_title is empty");
  if (si.value === null || si.invalid !== undefined) return bad("set_index is not an integer");
  if (reps.invalid !== undefined) return bad("reps is not an integer");
  if (heavy.invalid !== undefined) return bad(S.weightCol + " is not a number");
  if (heavy.value !== null && heavy.value < 0) return bad("negative weight");
  if (far.invalid !== undefined) return bad(S.distanceCol + " is not a number");
  if (duration.invalid !== undefined) return bad("duration_seconds is not a number");
  var row = { cells: cells, title: text(fields.title), startRaw: text(fields.start_time) };
  row.endRaw = text(fields.end_time);
  row.exerciseTitle = exerciseTitle;
  row.setIndex = si.value;
  row.reps = reps.value;
  row.start = start;
  row.weightKg = heavy.value === null ? null : Math.round(heavy.value * 1000) / 1000;
  row.distanceM = far.value === null ? null : Math.round(far.value * 100000) / 100;
  row.durationSec = duration.value === null ? null : Math.round(duration.value);
  if (S.mode === "stage") stageRow(S, row);
  else S.rows.push(row);
}
function streamRecord(S, record) {
  if (S.fatal !== null) return;
  var cells = splitCells(record);
  if (cells.length === 1 && cells[0].trim() === "") return;
  if (S.headers === null) return streamHeaders(S, cells);
  S.line += 1;
  streamRow(S, cells);
}
// One window of raw text: dispatch complete records, keep the incomplete tail;
// quote flag and resume offset persist in S, so window splits still parse.
function streamFeed(S, text, done) {
  var fresh = S.carry === "" && S.headers === null && S.line === 1 && S.resume === 0;
  S.carry += text;
  if (fresh && S.carry.charCodeAt(0) === 0xfeff) S.carry = S.carry.slice(1);
  var start = 0,
    i = S.resume;
  while (i < S.carry.length) {
    var ch = S.carry.charAt(i);
    if (ch === '"') {
      if (!S.quoted) S.quoted = true;
      else if (i + 1 >= S.carry.length && !done) break;
      else if (S.carry.charAt(i + 1) === '"') i += 1;
      else S.quoted = false;
    } else if (!S.quoted && (ch === "\n" || ch === "\r")) {
      if (ch === "\r" && i + 1 >= S.carry.length && !done) break;
      streamRecord(S, S.carry.slice(start, i));
      if (ch === "\r" && S.carry.charAt(i + 1) === "\n") i += 1;
      start = i + 1;
    }
    i += 1;
  }
  S.resume = i - start;
  S.carry = S.carry.slice(start);
  if (!done) return { ok: true, stream: { rows: S.staged, problems: S.problems.length } };
  if (S.quoted && S.fatal === null) S.fatal = "CSV ends inside a quoted cell";
  if (S.carry !== "") streamRecord(S, S.carry);
  S.carry = "";
  return streamFinish(S);
}
// The shared finish: phase 1 returns the parse verdict only (counts carry
// the staged row count; any problem/fatal discards the spool host-side);
// legacy writes and converges whole-file.
function streamFinish(S) {
  var result = { ok: false, connector: SOURCE, error: "", problems: [], counts: null, items: [] };
  var staged = S.mode === "stage";
  if (S.fatal !== null) fail(result, S.fatal);
  else if (S.headers === null) fail(result, "CSV holds no header row");
  else if (S.problems.length > 0) {
    fail(result, S.problems.length + " set row(s) cannot be imported", S.problems);
  } else if ((staged ? S.staged : S.rows.length) === 0) fail(result, "the file holds no set rows");
  else if (staged) {
    // Host convention: phase-1 counts carry the staged row count; the host
    // aggregates decision counts itself (connector_import_publish.rs).
    result = { ok: true, connector: SOURCE, counts: { rows: S.staged } };
  } else {
    var built = buildWorkoutDrafts(S.rows, S.headers, S.fileName);
    if (built.problems.length > 0) {
      fail(result, built.problems.length + " workout(s) cannot be imported", built.problems);
    } else if (built.drafts.length === 0) fail(result, "the file holds no workout");
    else {
      var converged = runConvergence(built.drafts);
      result.ok = true;
      result.counts = converged.counts;
      result.items = converged.items;
    }
  }
  S.result = result;
  return result;
}
// One workout group (all rows of one title+startRaw identity, file order —
// A,B,A merges here) via today's group body; `claimed` persists in phase 2.
function buildWorkoutDraft(rows, headers, fileName, claimed) {
  var problems = [];
  var ordered = rows.slice().sort((a, b) => a.setIndex - b.setIndex);
  var first = ordered[0];
  var consistent = ordered.every((row) => row.endRaw === first.endRaw);
  var end = consistent ? parseHevyInstant(first.endRaw) : null;
  if (end === null) {
    var why = "workout at " + first.startRaw + ": multiple end_times";
    if (consistent) why = 'workout "' + first.startRaw + '": end_time is not a timestamp';
    problems.push(why);
    return { draft: null, problems: problems };
  }
  var start = first.start;
  var exercises = [],
    byTitle = {};
  var distanceSum = 0,
    hasDistance = false,
    setDurationSec = 0;
  for (var j = 0; j < ordered.length; j += 1) {
    var row = ordered[j];
    var exercise = byTitle[row.exerciseTitle];
    if (exercise === undefined) {
      exercise = { name: row.exerciseTitle, sets: [] };
      byTitle[row.exerciseTitle] = exercise;
      exercises.push(exercise);
    }
    exercise.sets.push({ weightKg: row.weightKg, reps: row.reps });
    if (row.distanceM !== null) {
      distanceSum += row.distanceM;
      hasDistance = true;
    }
    setDurationSec += row.durationSec === null ? 0 : row.durationSec;
  }
  var measuredSec = Math.round((end.ms - start.ms) / 1000);
  var durationSec = measuredSec > 0 ? measuredSec : setDurationSec;
  var distanceM = hasDistance ? Math.round(distanceSum * 100) / 100 : null;
  // The object id derives ONLY from the start instant (normalized ISO).
  var digest = digestOf(start.iso),
    objectId = "hevy-workout-" + digest;
  if (claimed[objectId] !== undefined) {
    var clash = 'workout "' + first.title + '" at ' + first.startRaw;
    problems.push(clash + ": shares its start time with another workout");
    return { draft: null, problems: problems };
  }
  claimed[objectId] = true;
  var sourceId = SOURCE + ":" + digest;
  var title = first.title === "" ? "Hevy " + start.iso.slice(0, 10) : first.title;
  var props = { activity: "strength", startedAt: start.iso, durationSec: durationSec };
  props.distanceM = distanceM;
  props.avgHeartRate = null;
  props.calories = null;
  props.exercises = exercises;
  props.source = SOURCE;
  props.sourceId = sourceId;
  var contentRows = [headers].concat(ordered.map((r) => r.cells));
  var content = { hevy: { version: 1, fileName: fileName, rows: contentRows } };
  var draft = { objectId: objectId, title: title, props: props, content: content };
  draft.sourceId = sourceId;
  return { draft: draft, problems: problems };
}

function buildWorkoutDrafts(rows, headers, fileName) {
  var problems = [],
    groups = {},
    order = [];
  for (var i = 0; i < rows.length; i += 1) {
    var identity = rows[i].title + SEPARATOR + rows[i].startRaw;
    if (!groups[identity]) {
      groups[identity] = [];
      order.push(identity);
    }
    groups[identity].push(rows[i]);
  }
  var claimed = {},
    drafts = [];
  for (i = 0; i < order.length; i += 1) {
    var built = buildWorkoutDraft(groups[order[i]], headers, fileName, claimed);
    if (built.draft === null) problems.push.apply(problems, built.problems);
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
// Convergence core: list, classify, build the write envelope (rename-
// preserving). No write here — legacy upserts, phase 2 returns the envelope.
function convergeDrafts(drafts) {
  var ids = drafts.map((draft) => draft.objectId);
  var listed = ids.length === 0 ? [] : mundus.objects.list({ ids: ids });
  var existing = {},
    list = listed || [];
  for (var i = 0; i < list.length; i += 1) existing[list[i].id] = list[i];
  var decisions = [];
  for (i = 0; i < drafts.length; i += 1) {
    var draft = drafts[i];
    var stored = existing[draft.objectId];
    var dec = classifyExisting(stored, draft);
    var envelope = null;
    if (dec.action === "create" || dec.action === "update") {
      // The host owns the envelope (typeVersion, timestamps) and validates props.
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
  var counts = { create: 0, update: 0, skip: 0, conflict: 0, failed: 0 },
    items = [];
  for (var i = 0; i < decisions.length; i += 1) {
    var d = decisions[i];
    var action = d.action,
      reason = d.reason;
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
function fail(result, error, problems) {
  result.error = error;
  if (problems) result.problems = problems;
  return result;
}
function refuse(error, problems) {
  return fail({ ok: false, connector: SOURCE, error: "" }, error, problems);
}
// Phase 2: one group window; rows accumulate across windows (bounded by the
// largest workout); done builds, converges, answers {ok, decision, upsert?, item?}.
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
  if (S === null || S.headers === null) return refuse("no phase-1 stream session on this VM");
  if (g.rows.length === 0) return refuse("group window completed with no rows");
  var built = buildWorkoutDraft(g.rows, S.headers, S.fileName, CLAIMED);
  if (built.draft === null) {
    return refuse(built.problems.length + " workout(s) cannot be imported", built.problems);
  }
  var decisions;
  try {
    decisions = convergeDrafts([built.draft]);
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
    STREAM = streamBegin(typeof stream.fileName === "string" ? stream.fileName : null, "stage");
    var imp = typeof mundus !== "undefined" && mundus && mundus.import;
    var stage = imp && imp.stage;
    if (typeof stage !== "function") STREAM.fatal = "streaming import requires mundus.import.stage";
  }
  var S = STREAM;
  if (S.result !== null) return S.result;
  var seq = typeof stream.seq === "number" && isFinite(stream.seq) ? stream.seq : 0;
  if (seq <= S.lastSeq) return { ok: true, stream: { seq: S.lastSeq, rows: S.staged } };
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
  if (object === null) return { status: "ready", connector: SOURCE, version: ENTRY_VERSION };
  if (object.stream && typeof object.stream === "object") return streamMain(object.stream);
  if (object.group && typeof object.group === "object") return groupMain(object.group);
  if (typeof object.text !== "string") {
    return { status: "ready", connector: SOURCE, version: ENTRY_VERSION };
  }
  var S = streamBegin(typeof object.fileName === "string" ? object.fileName : null, "legacy");
  if (typeof mundus === "undefined" || !mundus || !mundus.objects) {
    S.fatal = "the mundus SDK global is not installed";
  }
  return streamFeed(S, object.text, true);
}
