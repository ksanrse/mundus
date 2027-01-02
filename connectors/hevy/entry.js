// Hevy in-node entry: runs inside the node's QuickJS VM
// (runtime/crates/mundus-connectors). Plain script, no Node APIs — the VM
// has no require/process/fetch/TextEncoder, and the installer copies ONLY
// connector.json + this file (install.rs), so the file is self-contained.
//
// RUN CONTRACT v2 (local run): main(input) receives {fileName, text} — the
// raw CSV export text. There is NO id field: input.id is not read at all.
// Parsing is minimal, in-entry (quote-aware CSV split mirroring
// connectors/hevy/csv.mjs; a naive split silently corrupts quoted cells).
// Documented limitations — the Node CLI path (scripts/hevy-import.mjs)
// keeps the full pipeline: metric columns only (imperial files are refused,
// not converted), named-month dates not parsed, rpe not validated, content
// carries raw export rows (header first), not the canonical content.mjs
// shape. fileName is METADATA only (content.hevy.fileName): it rides in
// content, so a different file name refreshes it via update — never a new
// object, because the id derives from the record identity alone.
//
// REMOTE RUN (activation) takes NO input: main(undefined) — or any input
// without a string `text` — returns {status:"ready", connector, version}
// without importing or calling the SDK. Activation is a health check, not
// an import; real imports run locally where the data file is.
//
// IDS: derived ONLY from the record's own identity — the workout start
// instant (normalized ISO), the one field a Hevy re-export never edits —
// via a compact built-in 53-bit hash: "hevy-workout-<digest>". Title, notes
// and set data are editable in Hevy and deliberately NOT in the identity,
// so a re-export with edited metadata updates the same object instead of
// duplicating it. Two workouts sharing a start instant are refused with a
// clear problem rather than merged. The hash is compact because the
// 500-line single-file gate cannot fit a sha256 mirror alongside the
// in-entry parser; ids therefore DIFFER from the Node CLI path's sha256 ids
// — do not mix the two paths for the same file.
//
// WRITES: mundus.objects.upsert({id, typeId, title?, props, content?})
// (conn-runtime write slice, runtime/crates/mundus-node/
// src/connector_writes.rs). The host owns the envelope (typeVersion,
// timestamps) and validates props against the closed core.workout schema
// (domain/src/type/definitions/workout.json); this entry writes exactly
// that schema's fields. Permissions (connector.json): objects.list,
// objects.upsert — exactly the ops called.
//
// The live Hevy API is NOT reachable in-node (no network, no key); live
// import remains the Node CLI path (--live, HEVY_API_KEY). Live-shaped test
// data is a labeled fixture, not an account.

var SOURCE = "hevy";
var TYPE_ID = "core.workout";
// Must equal connector.json "version" (asserted by entry.test.mjs).
var ENTRY_VERSION = "0.3.0";
var SEPARATOR = "\u0000";

// Deterministic 53-bit string hash (cyrb53-style, Math.imul-exact in every
// JS engine). Not cryptographic — it only derives object ids.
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
      .map(function (key) {
        return JSON.stringify(key) + ":" + stableStringify(value[key]);
      });
    return "{" + parts.join(",") + "}";
  }
  return JSON.stringify(value == null ? null : value);
}

// --- dates (mirrors connectors/hevy/dates.mjs); named-month forms
// ("15 Mar 2024, 07:32") are NOT parsed in-node — reported, not guessed.

var INSTANT =
  /^(\d{4})-(\d{2})-(\d{2})(?:[T ](\d{2}):(\d{2})(?::(\d{2})(?:\.(\d{1,9}))?)?(Z|z|[+-]\d{2}:?\d{2})?)?$/;

function offsetMinutes(raw) {
  if (raw === undefined || raw === "Z" || raw === "z") return 0;
  var digits = raw.slice(1).replace(":", "");
  var hours = Number(digits.slice(0, 2));
  var minutes = Number(digits.slice(2, 4));
  if (!isFinite(hours) || !isFinite(minutes) || hours > 23 || minutes > 59) return null;
  return (raw.charAt(0) === "-" ? -1 : 1) * (hours * 60 + minutes);
}

function parseHevyInstant(raw) {
  var text = String(raw == null ? "" : raw).trim();
  if (text === "") return null;
  var match = INSTANT.exec(text);
  if (!match) return null;
  var year = Number(match[1]);
  var month2 = Number(match[2]);
  var day2 = Number(match[3]);
  var hour = Number(match[4] || "0");
  var minute = Number(match[5] || "0");
  var second = Number(match[6] || "0");
  var shift = offsetMinutes(match[8]);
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

function parseCsv(text) {
  if (text.charCodeAt(0) === 0xfeff) text = text.slice(1);
  var grid = [[]];
  var field = "";
  var quoted = false;
  for (var i = 0; i < text.length; i += 1) {
    var ch = text[i];
    if (quoted) {
      if (ch !== '"') {
        field += ch;
      } else if (text[i + 1] === '"') {
        field += '"';
        i += 1;
      } else {
        quoted = false;
      }
      continue;
    }
    if (ch === '"') {
      quoted = true;
      continue;
    }
    if (ch === ",") {
      grid[grid.length - 1].push(field);
      field = "";
      continue;
    }
    if (ch === "\r" || ch === "\n") {
      if (ch === "\r" && text[i + 1] === "\n") i += 1;
      grid[grid.length - 1].push(field);
      field = "";
      grid.push([]);
      continue;
    }
    field += ch;
  }
  if (quoted) return { error: "CSV ends inside a quoted cell" };
  grid[grid.length - 1].push(field);
  var records = grid.filter(function (cells) {
    return !(cells.length === 1 && cells[0].trim() === "");
  });
  return { grid: records };
}

// Metric columns only: an imperial column (weight_lbs / distance_miles) is
// refused with a clear problem — unit conversion is Node-path only. Unlike
// the Node reader, a non-integer set_index is refused here, not slipped
// through as undefined.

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
  if (hasMetric && hasImperial) {
    return { error: "CSV holds both " + metric + " and " + imperial };
  }
  if (hasImperial) {
    var message = "imperial " + label + " (" + imperial + ") not converted in-node; use Node CLI";
    return { error: message };
  }
  return { column: hasMetric ? metric : null };
}

function readSetRows(csvText) {
  var parsed = parseCsv(csvText);
  if (parsed.error) return { error: parsed.error };
  var grid = parsed.grid;
  if (grid.length === 0) return { error: "CSV holds no header row" };
  var headers = grid[0].map(function (header) {
    return header.trim();
  });
  var seen = {};
  for (var h = 0; h < headers.length; h += 1) {
    if (headers[h] === "") return { error: "CSV header row holds an empty column name" };
    if (seen[headers[h]]) return { error: 'CSV header repeats column "' + headers[h] + '"' };
    seen[headers[h]] = true;
  }
  var missing = [];
  for (var m = 0; m < REQUIRED_COLUMNS.length; m += 1) {
    if (headers.indexOf(REQUIRED_COLUMNS[m]) === -1) missing.push(REQUIRED_COLUMNS[m]);
  }
  if (missing.length > 0) {
    return { error: "CSV is missing required column(s): " + missing.join(", ") };
  }
  var weight = unitColumn(headers, "weight_kg", "weight_lbs", "weight");
  if (weight.error) return { error: weight.error };
  var distance = unitColumn(headers, "distance_km", "distance_miles", "distance");
  if (distance.error) return { error: distance.error };
  var rows = [];
  var problems = [];
  function bad(line, message) {
    problems.push("record " + line + ": " + message);
  }
  for (var r = 1; r < grid.length; r += 1) {
    var line = r + 1;
    var cells = grid[r];
    if (cells.length > headers.length) {
      return { error: "CSV line " + line + " has more cells than the header has columns" };
    }
    var fields = {};
    for (var c = 0; c < headers.length; c += 1) fields[headers[c]] = cells[c] || "";
    var start = parseHevyInstant(fields.start_time);
    if (start === null) {
      bad(line, 'start_time "' + text(fields.start_time) + '" is not a timestamp');
      continue;
    }
    var exerciseTitle = text(fields.exercise_title);
    if (exerciseTitle === "") {
      bad(line, "exercise_title is empty");
      continue;
    }
    var setIndex = parseInteger(fields.set_index);
    if (setIndex.value === null || setIndex.invalid !== undefined) {
      bad(line, "set_index is not an integer");
      continue;
    }
    var reps = parseInteger(fields.reps);
    if (reps.invalid !== undefined) {
      bad(line, "reps is not an integer");
      continue;
    }
    var heavy = weight.column === null ? { value: null } : parseNumber(fields[weight.column]);
    if (heavy.invalid !== undefined) {
      bad(line, weight.column + " is not a number");
      continue;
    }
    if (heavy.value !== null && heavy.value < 0) {
      bad(line, "negative weight");
      continue;
    }
    var far = distance.column === null ? { value: null } : parseNumber(fields[distance.column]);
    if (far.invalid !== undefined) {
      bad(line, distance.column + " is not a number");
      continue;
    }
    var duration = parseNumber(fields.duration_seconds);
    if (duration.invalid !== undefined) {
      bad(line, "duration_seconds is not a number");
      continue;
    }
    rows.push({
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
  return { headers: headers, rows: rows, problems: problems };
}

// --- drafts (minimal mirror of connectors/hevy/workout.mjs) ---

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
    var ordered = groups[order[i]].slice().sort(function (a, b) {
      return a.setIndex - b.setIndex;
    });
    var first = ordered[0];
    var multiEnd = ordered.some(function (row) {
      return row.endRaw !== first.endRaw;
    });
    if (multiEnd) {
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
    // ISO) — the one field a Hevy re-export never edits; editable metadata
    // (title, notes, set data) stays out so edits update, never duplicate.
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
    // content.mjs shape is Node-path only (documented limitation).
    var contentRows = [headers].concat(
      ordered.map(function (row) {
        return row.cells;
      }),
    );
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
        deviceId: null,
      },
      content: { hevy: { version: 1, fileName: fileName, rows: contentRows } },
    });
  }
  return { drafts: drafts, problems: problems };
}

// --- convergence (mirrors connectors/lib/converge.mjs) ---

function classifyExisting(existing, draft) {
  if (existing === undefined || existing === null) return { action: "create", reason: "" };
  if (existing.typeId !== TYPE_ID) {
    return { action: "conflict", reason: "id is already a " + existing.typeId + " object" };
  }
  var props = existing.propsJson || {};
  if (props.source !== SOURCE) {
    return { action: "conflict", reason: "id belongs to source " + String(props.source) };
  }
  if (props.sourceId !== draft.sourceId) {
    return { action: "conflict", reason: "id was imported from another export" };
  }
  var same =
    stableStringify(existing.propsJson) === stableStringify(draft.props) &&
    stableStringify(existing.contentJson) === stableStringify(draft.content);
  if (same) return { action: "skip", reason: "unchanged" };
  return { action: "update", reason: "" };
}

function runConvergence(drafts) {
  var ids = [];
  for (var i = 0; i < drafts.length; i += 1) ids.push(drafts[i].objectId);
  var listed = ids.length === 0 ? [] : mundus.objects.list({ ids: ids });
  var existing = {};
  var list = listed || [];
  for (i = 0; i < list.length; i += 1) existing[list[i].id] = list[i];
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
  // Activation / no-text input: a health answer, never an import, no SDK calls.
  return { status: "ready", connector: SOURCE, version: ENTRY_VERSION };
}

function fail(result, error, problems) {
  result.error = error;
  if (problems) result.problems = problems;
  return result;
}

function main(input) {
  if (input === null || typeof input !== "object" || Array.isArray(input)) return ready();
  if (typeof input.text !== "string") return ready();
  var result = { ok: false, connector: SOURCE, error: "", problems: [], counts: null, items: [] };
  if (typeof mundus === "undefined" || !mundus || !mundus.objects) {
    return fail(result, "the mundus SDK global is not installed");
  }
  var fileName = typeof input.fileName === "string" ? input.fileName : null;
  var read = readSetRows(input.text);
  if (read.error) return fail(result, read.error);
  if (read.problems.length > 0) {
    return fail(result, read.problems.length + " set row(s) cannot be imported", read.problems);
  }
  if (read.rows.length === 0) return fail(result, "the file holds no set rows");
  var built = buildWorkoutDrafts(read.rows, read.headers, fileName);
  if (built.problems.length > 0) {
    return fail(result, built.problems.length + " workout(s) cannot be imported", built.problems);
  }
  if (built.drafts.length === 0) return fail(result, "the file holds no workout");
  var converged = runConvergence(built.drafts);
  result.ok = true;
  result.counts = converged.counts;
  result.items = converged.items;
  return result;
}
