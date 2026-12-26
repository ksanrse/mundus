// Hevy in-node entry — QuickJS VM (runtime/crates/mundus-connectors), plain
// script, no Node APIs, self-contained (the installer copies only this file).
// Contract v3 (docs/connectors.md): main({stream:{seq,text,done,fileName,
// totalBytes}}) once per window on ONE persisted VM (host: load_entry once,
// call_main per window); parse state lives in VM globals, the raw carry is
// bounded by the largest record; done:true returns the one-shot result shape;
// a re-sent seq is a no-op; post-done calls replay the cached result.
// main({fileName,text}) one-shot is UNCHANGED (one done window, local state);
// no input / no text → {status:"ready", connector, version}.
// IDs: "hevy-workout-<digest53>" of the start instant ONLY (editable metadata
// excluded → re-exports update, never duplicate; same-start refused). Ids
// differ from Node CLI sha256 ids — do not mix paths. WRITES:
// mundus.objects.upsert({id,typeId,title?,props,content?}), host-validated
// against the closed core.workout schema. Permissions: objects.list,
// objects.upsert. Limits (Node CLI keeps the full pipeline): metric-only, no
// named-month dates, no rpe validation, raw-rows content, no live API.

var SOURCE = "hevy";
var TYPE_ID = "core.workout";
var ENTRY_VERSION = "0.3.0"; // must equal connector.json "version"
var SEPARATOR = "\u0000";

// Persisted parse state for the streaming session on this VM (the host runs
// one VM per importId). One-shot runs use a local state instead.
var STREAM = null;

// Deterministic 53-bit string hash (cyrb53-style, Math.imul-exact).
// Not cryptographic — it only derives object ids.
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
  if (value !== null && typeof value === "object") {
    var parts = Object.keys(value)
      .sort()
      .map((key) => JSON.stringify(key) + ":" + stableStringify(value[key]));
    return "{" + parts.join(",") + "}";
  }
  return JSON.stringify(value == null ? null : value);
}

// Dates mirror connectors/hevy/dates.mjs; named-month forms are NOT parsed
// in-node — reported, not guessed.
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
  var match = INSTANT.exec(text);
  if (!match) return null;
  var year = Number(match[1]),
    month2 = Number(match[2]),
    day2 = Number(match[3]);
  var hour = Number(match[4] || "0"),
    minute = Number(match[5] || "0");
  var second = Number(match[6] || "0"),
    shift = offsetMinutes(match[8]);
  if (shift === null) return null;
  var millis = Number(((match[7] || "") + "000").slice(0, 3));
  var wallClock = Date.UTC(year, month2 - 1, day2, hour, minute, second, millis);
  if (!isFinite(wallClock)) return null;
  var wall = new Date(wallClock);
  if (wall.getUTCFullYear() !== year || wall.getUTCMonth() !== month2 - 1) return null;
  if (wall.getUTCDate() !== day2 || wall.getUTCHours() !== hour) return null;
  if (wall.getUTCMinutes() !== minute) return null;
  var parsed = new Date(wallClock - shift * 60000);
  return { iso: parsed.toISOString(), ms: parsed.getTime() };
}

function streamBegin(fileName) {
  var S = { fileName: fileName, carry: "", headers: null, rows: [], line: 1, resume: 0 };
  S.problems = [];
  S.weightCol = null;
  S.distanceCol = null;
  S.lastSeq = -1;
  S.fatal = null;
  S.quoted = false;
  S.result = null;
  return S;
}

function fatal(S, message) {
  S.fatal = message;
}

// Quote-aware cell split of ONE complete record (embedded newlines inside
// quoted cells arrive intact — the boundary scanner ignores them).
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

// Metric columns only: an imperial column is refused with a clear problem —
// unit conversion is Node-path only. A non-integer set_index is refused
// here, not slipped through as undefined like the Node reader does.
function unitColumn(headers, metric, imperial, label) {
  var hasMetric = headers.indexOf(metric) !== -1;
  var hasImperial = headers.indexOf(imperial) !== -1;
  if (hasMetric && hasImperial) return { error: "CSV holds both " + metric + " and " + imperial };
  if (hasImperial) {
    return {
      error: "imperial " + label + " (" + imperial + ") not converted in-node; use Node CLI",
    };
  }
  return { column: hasMetric ? metric : null };
}

function trimAll(cells) {
  var out = [];
  for (var i = 0; i < cells.length; i += 1) out.push(cells[i].trim());
  return out;
}

function streamHeaders(S, cells) {
  var headers = trimAll(cells);
  var seen = {};
  for (var h = 0; h < headers.length; h += 1) {
    if (headers[h] === "") return fatal(S, "CSV header row holds an empty column name");
    if (seen[headers[h]]) return fatal(S, 'CSV header repeats column "' + headers[h] + '"');
    seen[headers[h]] = true;
  }
  var missing = [];
  for (var m = 0; m < REQUIRED_COLUMNS.length; m += 1) {
    if (headers.indexOf(REQUIRED_COLUMNS[m]) === -1) missing.push(REQUIRED_COLUMNS[m]);
  }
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

function streamRow(S, cells) {
  var line = S.line;
  if (cells.length > S.headers.length) {
    return fatal(S, "CSV line " + line + " has more cells than the header has columns");
  }
  var fields = {};
  for (var c = 0; c < S.headers.length; c += 1) fields[S.headers[c]] = cells[c] || "";
  function bad(message) {
    S.problems.push("record " + line + ": " + message);
  }
  var start = parseHevyInstant(fields.start_time);
  var exerciseTitle = text(fields.exercise_title);
  var setIndex = parseInteger(fields.set_index);
  var reps = parseInteger(fields.reps);
  var heavy = S.weightCol === null ? { value: null } : parseNumber(fields[S.weightCol]);
  var far = S.distanceCol === null ? { value: null } : parseNumber(fields[S.distanceCol]);
  var duration = parseNumber(fields.duration_seconds);
  if (start === null) return bad('start_time "' + text(fields.start_time) + '" is not a timestamp');
  if (exerciseTitle === "") return bad("exercise_title is empty");
  var setBad = setIndex.value === null || setIndex.invalid !== undefined;
  if (setBad) return bad("set_index is not an integer");
  if (reps.invalid !== undefined) return bad("reps is not an integer");
  if (heavy.invalid !== undefined) return bad(S.weightCol + " is not a number");
  if (heavy.value !== null && heavy.value < 0) return bad("negative weight");
  if (far.invalid !== undefined) return bad(S.distanceCol + " is not a number");
  if (duration.invalid !== undefined) return bad("duration_seconds is not a number");
  S.rows.push({
    cells: cells,
    title: text(fields.title),
    startRaw: text(fields.start_time),
    endRaw: text(fields.end_time),
    exerciseTitle: exerciseTitle,
    setIndex: setIndex.value,
    weightKg: heavy.value === null ? null : Math.round(heavy.value * 1000) / 1000,
    reps: reps.value,
    distanceM: far.value === null ? null : Math.round(far.value * 100000) / 100,
    durationSec: duration.value === null ? null : Math.round(duration.value),
    start: start,
  });
}

function streamRecord(S, record) {
  if (S.fatal !== null) return;
  var cells = splitCells(record);
  if (cells.length === 1 && cells[0].trim() === "") return; // blank line
  if (S.headers === null) {
    streamHeaders(S, cells);
    return;
  }
  S.line += 1;
  streamRow(S, cells);
}

// One window of raw text: append to the carry, dispatch every complete
// record (row boundary = newline outside quotes), keep the incomplete tail.
// The quote flag and the resume offset persist in S, so a quoted cell, an
// escaped "" pair or a CRLF split across windows still parses; the carry
// stays bounded by the largest single record.
function streamFeed(S, text, done) {
  var fresh = S.carry === "" && S.headers === null && S.line === 1 && S.resume === 0;
  S.carry += text;
  if (fresh && S.carry.charCodeAt(0) === 0xfeff) S.carry = S.carry.slice(1); // BOM
  var start = 0;
  var i = S.resume;
  while (i < S.carry.length) {
    var ch = S.carry.charAt(i);
    if (ch === '"') {
      if (!S.quoted) S.quoted = true;
      else if (i + 1 >= S.carry.length && !done) break; // escaped "" may split across windows
      else if (S.carry.charAt(i + 1) === '"') i += 1; // escaped pair stays inside the cell
      else S.quoted = false;
    } else if (!S.quoted && (ch === "\n" || ch === "\r")) {
      if (ch === "\r" && i + 1 >= S.carry.length && !done) break; // CRLF may split
      streamRecord(S, S.carry.slice(start, i));
      if (ch === "\r" && S.carry.charAt(i + 1) === "\n") i += 1;
      start = i + 1;
    }
    i += 1;
  }
  S.resume = i - start;
  S.carry = S.carry.slice(start);
  if (!done) return { ok: true, stream: { rows: S.rows.length, problems: S.problems.length } };
  if (S.quoted && S.fatal === null) S.fatal = "CSV ends inside a quoted cell";
  if (S.carry !== "") streamRecord(S, S.carry);
  S.carry = "";
  return streamFinish(S);
}

function streamFinish(S) {
  var result = { ok: false, connector: SOURCE, error: "", problems: [], counts: null, items: [] };
  if (S.fatal !== null) fail(result, S.fatal);
  else if (S.headers === null) fail(result, "CSV holds no header row");
  else if (S.problems.length > 0) {
    fail(result, S.problems.length + " set row(s) cannot be imported", S.problems);
  } else if (S.rows.length === 0) fail(result, "the file holds no set rows");
  else {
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

function buildWorkoutDrafts(rows, headers, fileName) {
  var problems = [];
  var groups = {};
  var order = [];
  for (var i = 0; i < rows.length; i += 1) {
    // Grouping key keeps title + start raw; the object id uses the start instant only.
    var identity = rows[i].title + SEPARATOR + rows[i].startRaw;
    if (!groups[identity]) {
      groups[identity] = [];
      order.push(identity);
    }
    groups[identity].push(rows[i]);
  }
  var claimed = {};
  var drafts = [];
  for (i = 0; i < order.length; i += 1) {
    var ordered = groups[order[i]].slice().sort((a, b) => a.setIndex - b.setIndex);
    var first = ordered[0];
    if (ordered.some((row) => row.endRaw !== first.endRaw)) {
      problems.push("workout at " + first.startRaw + ": multiple end_times");
      continue;
    }
    var end = parseHevyInstant(first.endRaw);
    if (end === null) {
      // A guessed duration would be invented data: refuse, never default.
      problems.push('workout "' + first.startRaw + '": end_time is not a timestamp');
      continue;
    }
    var start = first.start;
    var exercises = [];
    var byTitle = {};
    var distanceSum = 0;
    var hasDistance = false;
    var setDurationSec = 0;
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
    // The object id derives ONLY from the workout start instant (normalized
    // ISO) — editable metadata (title, notes, set data) stays out so edits
    // update, never duplicate.
    var digest = digestOf(start.iso);
    var objectId = "hevy-workout-" + digest;
    if (claimed[objectId] !== undefined) {
      var clash = 'workout "' + first.title + '" at ' + first.startRaw;
      problems.push(clash + ": shares its start time with another workout");
      continue;
    }
    claimed[objectId] = true;
    var sourceId = SOURCE + ":" + digest;
    var title = first.title === "" ? "Hevy " + start.iso.slice(0, 10) : first.title;
    // Content carries the raw export rows (header first); the canonical
    // content.mjs shape is Node-path only.
    var contentRows = [headers].concat(ordered.map((row) => row.cells));
    drafts.push({
      objectId: objectId,
      sourceId: sourceId,
      title: title,
      props: {
        activity: "strength",
        startedAt: start.iso,
        durationSec: durationSec,
        distanceM: distanceM,
        avgHeartRate: null,
        calories: null,
        exercises: exercises,
        source: SOURCE,
        sourceId: sourceId,
      },
      content: { hevy: { version: 1, fileName: fileName, rows: contentRows } },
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
    var action = decision.action;
    var reason = decision.reason;
    if (action === "create" || action === "update") {
      // The host owns the envelope (typeVersion, timestamps) and validates
      // props against the closed core.workout schema.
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
  return { status: "ready", connector: SOURCE, version: ENTRY_VERSION };
}

function fail(result, error, problems) {
  result.error = error;
  if (problems) result.problems = problems;
  return result;
}

// Streaming session entry: one call per window on the persisted VM.
function streamMain(stream) {
  if (STREAM === null) {
    STREAM = streamBegin(typeof stream.fileName === "string" ? stream.fileName : null);
  }
  var S = STREAM;
  if (S.result !== null) return S.result; // post-finish calls replay the cached result
  var seq = typeof stream.seq === "number" && isFinite(stream.seq) ? stream.seq : 0;
  if (seq <= S.lastSeq) return { ok: true, stream: { seq: S.lastSeq, rows: S.rows.length } };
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
  // One-shot compatibility: the whole file as a single done window on a local
  // state — same parse core, same result shape as a streamed import.
  var S = streamBegin(typeof input.fileName === "string" ? input.fileName : null);
  if (typeof mundus === "undefined" || !mundus || !mundus.objects) {
    S.fatal = "the mundus SDK global is not installed";
  }
  return streamFeed(S, input.text, true);
}
