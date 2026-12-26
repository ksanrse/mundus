// Huawei Health in-node entry: runs inside the node's QuickJS VM
// (runtime/crates/mundus-connectors). Plain script, no Node APIs — the VM
// has no require/process/fetch/TextEncoder, and the installer copies ONLY
// connector.json + this file (install.rs), so the file is self-contained.
//
// RUN CONTRACT v2 (local run): main(input) receives {fileName, text} — the
// raw export JSON text. There is NO id field: input.id is not read at all.
// The entry parses it minimally in-entry (JSON.parse; mirrors
// connectors/huawei-health/export.mjs). Documented limitations of the
// in-node slice — the Node CLI path (connectors/huawei-health/cli.mjs)
// keeps the full pipeline: the partTimeMap quoting repair is NOT applied
// (such a file is refused with an honest parse problem), the summary inside
// the `attribute` simplify marker is NOT read, and content carries the raw
// entry instead of the canonical content shape. Handled in-node: BOM,
// day-grouped (motionPathData) and flat shapes, summaryData as a JSON
// string. fileName is METADATA only (content.huaweiHealth.fileName): it
// rides in content, so a different file name refreshes it via update —
// never a new object, because the id derives from the record identity alone.
//
// REMOTE RUN (activation) takes NO input: main(undefined) — or any input
// without a string `text` — returns {status:"ready", connector, version}
// without importing or calling the SDK. Activation is a health check, not
// an import; real imports run locally where the data file is.
//
// IDS: derived ONLY from the record's own identity — startTime (epoch ms)
// + sportType, both factual record fields a re-export does not edit (no
// title/notes exist in this export) — via a compact built-in 53-bit hash:
// "huawei-health-workout-<digest>". The hash is compact because the
// 500-line single-file gate cannot fit a sha256 mirror alongside the
// in-entry parser; ids therefore DIFFER from the Node CLI path's sha256
// ids — do not mix the two paths for the same file.
//
// WRITES go through mundus.objects.upsert({id, typeId, title?, props,
// content?}) — the connector-facing shape of PR #392
// (runtime/crates/mundus-node/src/connector_writes.rs). The host owns the
// envelope (typeVersion, createdAt/updatedAt) and validates props against
// the closed core.workout schema (domain/src/type/definitions/workout.json);
// this entry writes exactly that schema's fields. Declared permissions
// (connector.json): objects.list, objects.upsert — exactly the ops called.
//
// File-sourced only — live cloud sync is not available in-node (no
// network) and is not invented here.

var SOURCE = "huawei-health";
var TYPE_ID = "core.workout";
// Must equal connector.json "version"; entry.test.mjs asserts the ready
// response carries exactly it.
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

function isPlainObject(value) {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function round(value, digits) {
  var factor = Math.pow(10, digits);
  return Math.round(value * factor) / factor;
}

// --- sport codes (mirrors connectors/huawei-health/sport.mjs) ---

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

// --- export parsing (minimal mirror of connectors/huawei-health/export.mjs) ---

function parseExportRoot(text) {
  var source = text.charCodeAt(0) === 0xfeff ? text.slice(1) : text;
  var root;
  try {
    root = JSON.parse(source);
  } catch (error) {
    return {
      error:
        "export is not readable JSON in-node (" +
        error.message +
        "); the partTimeMap" +
        " repair is Node-path only — import with connectors/huawei-health/cli.mjs",
    };
  }
  if (!Array.isArray(root)) return { error: "export root is not an array of entries" };
  return { root: root };
}

function summaryOf(entry, label, problems) {
  if (typeof entry.summaryData !== "string") return {};
  try {
    return JSON.parse(entry.summaryData);
  } catch (error) {
    problems.push(label + ": summaryData is not readable JSON");
    return null;
  }
}

function numberField(merged, field, label, problems) {
  var value = merged[field];
  if (value === undefined || value === null) return { present: false, value: null };
  if (typeof value !== "number" || !isFinite(value) || value < 0) {
    problems.push(label + ": " + field + " is not a number >= 0");
    return { present: true, value: null, invalid: true };
  }
  return { present: true, value: value };
}

// One activity entry as plain data; the entry wins over its summary on the
// fields both carry. A missing duration is refused rather than defaulted —
// a guessed duration would be invented data.
function readActivity(entry, label, recordDay, problems) {
  if (!isPlainObject(entry)) {
    problems.push(label + ": not an object");
    return null;
  }
  var summary = summaryOf(entry, label, problems);
  if (summary === null) return null;
  var merged = {};
  var keys = Object.keys(summary);
  for (var i = 0; i < keys.length; i += 1) merged[keys[i]] = summary[keys[i]];
  keys = Object.keys(entry);
  for (i = 0; i < keys.length; i += 1) merged[keys[i]] = entry[keys[i]];
  var sportType = merged.sportType;
  if (
    typeof sportType !== "number" ||
    !isFinite(sportType) ||
    Math.floor(sportType) !== sportType
  ) {
    problems.push(label + ": sportType is not an integer");
    return null;
  }
  var startTime = merged.startTime;
  if (typeof startTime !== "number" || !isFinite(startTime)) {
    problems.push(label + ": startTime is not a number");
    return null;
  }
  var start = new Date(startTime);
  var year = start.getUTCFullYear();
  if (isNaN(start.getTime()) || year < 2000 || year > 2100) {
    // A seconds-vs-milliseconds confusion would land in 1970; refuse it
    // instead of importing a workout nobody ran.
    problems.push(label + ": startTime is not a plausible epoch milliseconds");
    return null;
  }
  var totalTime = numberField(merged, "totalTime", label, problems);
  if (!totalTime.present || totalTime.invalid) {
    if (!totalTime.present) problems.push(label + ": totalTime is missing");
    return null;
  }
  var distance = numberField(merged, "totalDistance", label, problems);
  if (distance.invalid) return null;
  var calories = numberField(merged, "totalCalories", label, problems);
  if (calories.invalid) return null;
  return {
    label: label,
    sportType: sportType,
    startTimeMs: startTime,
    startedAt: start.toISOString(),
    timeZone: typeof merged.timeZone === "string" ? merged.timeZone : null,
    durationMs: totalTime.value,
    durationSec: Math.round(totalTime.value / 1000),
    distanceM: distance.present ? round(distance.value, 2) : null,
    totalDistance: distance.present ? distance.value : null,
    calories: calories.present ? Math.round(calories.value / 1000) : null,
    totalCalories: calories.present ? calories.value : null,
    raw: entry,
    recordDay: typeof recordDay === "number" ? recordDay : null,
  };
}

function readExport(text) {
  var parsed = parseExportRoot(text);
  if (parsed.error) return { error: parsed.error };
  var root = parsed.root;
  var rows = [];
  var problems = [];
  for (var i = 0; i < root.length; i += 1) {
    var entry = root[i];
    var label = "entry " + (i + 1);
    if (isPlainObject(entry) && Array.isArray(entry.motionPathData)) {
      for (var j = 0; j < entry.motionPathData.length; j += 1) {
        var row = readActivity(
          entry.motionPathData[j],
          label + " activity " + (j + 1),
          entry.recordDay,
          problems,
        );
        if (row !== null) rows.push(row);
      }
      continue;
    }
    var single = readActivity(entry, label, null, problems);
    if (single !== null) rows.push(single);
  }
  return { rows: rows, problems: problems };
}

// --- drafts (minimal mirror of connectors/huawei-health/workout.mjs) ---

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
    drafts.push({
      objectId: objectId,
      sourceId: sourceId,
      title: sport.name + " " + row.startedAt.slice(0, 10),
      props: {
        activity: sport.activity,
        startedAt: row.startedAt,
        durationSec: row.durationSec,
        distanceM: row.distanceM,
        avgHeartRate: null,
        calories: row.calories,
        exercises: [],
        source: SOURCE,
        sourceId: sourceId,
      },
      // Content carries the raw entry — nothing the file said is dropped;
      // the canonical content shape is a Node-path product (documented
      // limitation).
      content: {
        huaweiHealth: {
          version: 1,
          fileName: fileName,
          sport: {
            code: row.sportType,
            name: sport.name,
            activity: sport.activity,
            known: sport.known,
          },
          workout: {
            startTimeMs: row.startTimeMs,
            startedAt: row.startedAt,
            timeZone: row.timeZone,
            durationMs: row.durationMs,
            totalDistance: row.totalDistance,
            totalCalories: row.totalCalories,
          },
          recordDay: row.recordDay,
          raw: row.raw,
        },
      },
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

// --- entry point ---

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

function main(input) {
  if (input === null || typeof input !== "object" || Array.isArray(input)) return ready();
  if (typeof input.text !== "string") return ready();
  var result = { ok: false, connector: SOURCE, error: "", problems: [], counts: null, items: [] };
  if (typeof mundus === "undefined" || !mundus || !mundus.objects) {
    return fail(result, "the mundus SDK global is not installed");
  }
  var fileName = typeof input.fileName === "string" ? input.fileName : null;
  var read = readExport(input.text);
  if (read.error) return fail(result, read.error);
  if (read.problems.length > 0) {
    return fail(result, read.problems.length + " entr(y/ies) cannot be imported", read.problems);
  }
  if (read.rows.length === 0) return fail(result, "the file holds no activity");
  var built = buildWorkoutDrafts(read.rows, fileName);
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
