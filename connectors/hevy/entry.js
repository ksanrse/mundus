// Hevy in-node entry: runs inside the node's QuickJS VM
// (runtime/crates/mundus-connectors). Plain script, no Node APIs — the VM
// has no require/process/fetch/TextEncoder, and the installer copies ONLY
// connector.json + this file (install.rs), so the file is self-contained by
// contract. The sha256/UTF-8 and convergence core mirrors the Node path
// (node:crypto, connectors/lib/converge.mjs); entry.test.mjs pins ids,
// Node-path draft parity and repeat-import behavior. No imports: the VM has
// no module system.
//
// Input (POST /v1/connectors/run {id, input}): Hevy set rows — an array (or
// {rows}) as produced by connectors/hevy/rows.mjs readSetRows from the CSV
// export content (via csv.mjs readCsvRecords). Parsing stays in those pure
// modules, shared by the Node CLI path and any caller; this entry derives
// ids, groups rows into workouts, builds core.workout drafts, converges and
// writes. Output: a JSON result object; data problems are reported, not
// thrown.
//
// The live Hevy API is NOT reachable in-node (no network, no key) — live
// import remains the Node CLI path (scripts/hevy-import.mjs --live,
// HEVY_API_KEY); live-shaped test data is a labeled fixture, not an account.
//
// SDK calls (declared in connector.json permissions): mundus.objects.list,
// mundus.objects.upsert ({object} mirrors the kernel op params; the host
// validates the core.workout shape). objects.snapshot is not in the SDK, so
// in-node writes carry no expectedSnapshot — the Node CLI path remains the
// snapshot-protected one.
//
// Known divergence, deliberate: the named-month date form
// ("15 Mar 2024, 07:32") is not parsed in-node — real Hevy CSV exports use
// ISO-like timestamps. Accepted rows build identical drafts on both paths.

var SOURCE = "hevy";
var TYPE_ID = "core.workout";
// Must match core/crates/domain/src/type/definitions/workout.json "version";
// entry.test.mjs asserts written objects carry exactly that version.
var TYPE_VERSION = "0.1.0";
var CONTENT_VERSION = 1;
var SEPARATOR = "\u0000";

function utf8Bytes(text) {
  var bytes = [];
  for (var i = 0; i < text.length; i += 1) {
    var code = text.codePointAt(i);
    if (code > 0xffff) i += 1; // surrogate pair, consumed as one code point
    if (code >= 0xd800 && code <= 0xdfff) {
      bytes.push(0xef, 0xbf, 0xbd); // lone surrogate → U+FFFD, as node does
    } else if (code < 0x80) {
      bytes.push(code);
    } else if (code < 0x800) {
      bytes.push(0xc0 | (code >> 6), 0x80 | (code & 0x3f));
    } else if (code < 0x10000) {
      bytes.push(0xe0 | (code >> 12), 0x80 | ((code >> 6) & 0x3f), 0x80 | (code & 0x3f));
    } else {
      bytes.push(0xf0 | (code >> 18), 0x80 | ((code >> 12) & 0x3f));
      bytes.push(0x80 | ((code >> 6) & 0x3f), 0x80 | (code & 0x3f));
    }
  }
  return bytes;
}

function rotr(x, n) {
  return ((x >>> n) | (x << (32 - n))) >>> 0;
}

var SHA256_K = [
  0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
  0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
  0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
  0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
  0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
  0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
  0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
  0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

function sha256Hex(text) {
  var bytes = utf8Bytes(text);
  var bitLength = bytes.length * 8;
  bytes.push(0x80);
  while (bytes.length % 64 !== 56) bytes.push(0);
  var hi = Math.floor(bitLength / 0x100000000);
  var lo = bitLength >>> 0;
  bytes.push((hi >>> 24) & 0xff, (hi >>> 16) & 0xff, (hi >>> 8) & 0xff, hi & 0xff);
  bytes.push((lo >>> 24) & 0xff, (lo >>> 16) & 0xff, (lo >>> 8) & 0xff, lo & 0xff);
  var h = [
    0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
  ];
  var w = new Array(64);
  for (var block = 0; block < bytes.length; block += 64) {
    for (var t = 0; t < 16; t += 1) {
      var i = block + t * 4;
      w[t] = ((bytes[i] << 24) | (bytes[i + 1] << 16) | (bytes[i + 2] << 8) | bytes[i + 3]) >>> 0;
    }
    for (t = 16; t < 64; t += 1) {
      var s0 = (rotr(w[t - 15], 7) ^ rotr(w[t - 15], 18) ^ (w[t - 15] >>> 3)) >>> 0;
      var s1 = (rotr(w[t - 2], 17) ^ rotr(w[t - 2], 19) ^ (w[t - 2] >>> 10)) >>> 0;
      w[t] = (w[t - 16] + s0 + w[t - 7] + s1) >>> 0;
    }
    // v = [a, b, c, d, e, f, g, h]; the round rotation is one array rebuild.
    var v = [h[0], h[1], h[2], h[3], h[4], h[5], h[6], h[7]];
    for (t = 0; t < 64; t += 1) {
      var S1 = (rotr(v[4], 6) ^ rotr(v[4], 11) ^ rotr(v[4], 25)) >>> 0;
      var ch = ((v[4] & v[5]) ^ (~v[4] & v[6])) >>> 0;
      var t1 = (v[7] + S1 + ch + SHA256_K[t] + w[t]) >>> 0;
      var S0 = (rotr(v[0], 2) ^ rotr(v[0], 13) ^ rotr(v[0], 22)) >>> 0;
      var maj = ((v[0] & v[1]) ^ (v[0] & v[2]) ^ (v[1] & v[2])) >>> 0;
      var t2 = (S0 + maj) >>> 0;
      v = [(t1 + t2) >>> 0, v[0], v[1], v[2], (v[3] + t1) >>> 0, v[4], v[5], v[6]];
    }
    for (var j = 0; j < 8; j += 1) h[j] = (h[j] + v[j]) >>> 0;
  }
  var out = "";
  for (var n = 0; n < 8; n += 1) out += h[n].toString(16).padStart(8, "0");
  return out;
}

function digestOf(identity) {
  return sha256Hex(identity).slice(0, 32);
}

function stableStringify(value) {
  if (Array.isArray(value)) return "[" + value.map(stableStringify).join(",") + "]";
  if (value !== null && typeof value === "object") {
    var keys = Object.keys(value).sort();
    var parts = [];
    for (var i = 0; i < keys.length; i += 1) {
      parts.push(JSON.stringify(keys[i]) + ":" + stableStringify(value[keys[i]]));
    }
    return "{" + parts.join(",") + "}";
  }
  return JSON.stringify(value == null ? null : value);
}

function isPlainObject(value) {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

// --- dates (mirrors connectors/hevy/dates.mjs) ---

var INSTANT =
  /^(\d{4})-(\d{2})-(\d{2})(?:[T ](\d{2}):(\d{2})(?::(\d{2})(?:\.(\d{1,9}))?)?(Z|z|[+-]\d{2}:?\d{2})?)?$/;

function offsetMinutes(raw) {
  if (raw === undefined || raw === "Z" || raw === "z") return 0;
  var sign = raw.charAt(0) === "-" ? -1 : 1;
  var digits = raw.slice(1).replace(":", "");
  var hours = Number(digits.slice(0, 2));
  var minutes = Number(digits.slice(2, 4));
  if (!isFinite(hours) || !isFinite(minutes) || hours > 23 || minutes > 59) return null;
  return sign * (hours * 60 + minutes);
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

function parseAll(rows, field) {
  return rows.map(function (row) {
    return parseHevyInstant(row[field]);
  });
}

function minMs(list) {
  return Math.min.apply(
    null,
    list.map(function (value) {
      return value.ms;
    }),
  );
}

function maxMs(list) {
  return Math.max.apply(
    null,
    list.map(function (value) {
      return value.ms;
    }),
  );
}

function sum(list) {
  return list.reduce(function (total, value) {
    return total + value;
  }, 0);
}

// --- units (mirrors connectors/hevy/units.mjs) ---

var KG_PER_LB = 0.45359237;
var M_PER_MILE = 1609.344;

function round(value, digits) {
  var factor = Math.pow(10, digits);
  return Math.round(value * factor) / factor;
}

function toKilogram(weight) {
  if (weight === null) return null;
  var kg = weight.unit === "lb" ? weight.value * KG_PER_LB : weight.value;
  return round(kg, 3);
}

function toMetres(distance) {
  if (distance === null) return null;
  var metres = distance.value * 1000;
  if (distance.unit === "mi") metres = distance.value * M_PER_MILE;
  else if (distance.unit === "m") metres = distance.value;
  return round(metres, 2);
}

// --- drafts (mirrors connectors/hevy/workout.mjs + content.mjs) ---

function identityOf(row) {
  return row.title + SEPARATOR + row.startRaw;
}

function validRow(row, problems) {
  if (!isPlainObject(row)) {
    problems.push("row: not an object");
    return false;
  }
  if (
    typeof row.startRaw !== "string" ||
    typeof row.exerciseTitle !== "string" ||
    row.exerciseTitle === ""
  ) {
    problems.push("record " + row.line + ": bad startRaw/exerciseTitle");
    return false;
  }
  return true;
}

function buildContent(rows, start, end) {
  var exercises = [];
  var byTitle = {};
  for (var i = 0; i < rows.length; i += 1) {
    var row = rows[i];
    var exercise = byTitle[row.exerciseTitle];
    if (exercise === undefined) {
      exercise = { title: row.exerciseTitle, notes: null, supersetId: null, sets: [] };
      byTitle[row.exerciseTitle] = exercise;
      exercises.push(exercise);
    }
    if (exercise.notes === null && row.exerciseNotes !== "") exercise.notes = row.exerciseNotes;
    if (exercise.supersetId === null && row.supersetId !== "") exercise.supersetId = row.supersetId;
    exercise.sets.push({
      index: row.setIndex,
      type: row.setType === "" ? null : row.setType,
      weight: row.weight,
      weightKg: toKilogram(row.weight),
      reps: row.reps,
      distance: row.distance,
      distanceM: toMetres(row.distance),
      durationSec: row.durationSec,
      rpe: row.rpe,
    });
  }
  var first = rows[0];
  var weighted = rows.filter(function (r) {
    return r.weight !== null;
  })[0];
  var distanced = rows.filter(function (r) {
    return r.distance !== null;
  })[0];
  var weightUnit = weighted ? weighted.weight.unit : null;
  var distanceUnit = distanced ? distanced.distance.unit : null;
  return {
    hevy: {
      version: CONTENT_VERSION,
      workout: {
        title: first.title === "" ? null : first.title,
        description: first.description === "" ? null : first.description,
        startTime: first.startRaw,
        endTime: first.endRaw === "" ? null : first.endRaw,
        startedAt: start.iso,
        endedAt: end === null ? null : end.iso,
      },
      units: { weight: weightUnit, distance: distanceUnit },
      exercises: exercises,
    },
  };
}

function buildWorkoutDrafts(rows) {
  var problems = [];
  var valid = [];
  for (var i = 0; i < rows.length; i += 1) {
    if (validRow(rows[i], problems)) valid.push(rows[i]);
  }
  var groups = {};
  var order = [];
  for (i = 0; i < valid.length; i += 1) {
    var identity = identityOf(valid[i]);
    if (groups[identity] === undefined) {
      groups[identity] = [];
      order.push(identity);
    }
    groups[identity].push(valid[i]);
  }
  var drafts = [];
  for (i = 0; i < order.length; i += 1) {
    var ordered = groups[order[i]].slice().sort(function (a, b) {
      return a.setIndex - b.setIndex || a.line - b.line;
    });
    var starts = parseAll(ordered, "startRaw");
    if (starts.indexOf(null) !== -1) {
      problems.push('workout "' + ordered[0].startRaw + '": start_time is not a timestamp');
      continue;
    }
    var multiEnd = ordered.some(function (row) {
      return row.endRaw !== ordered[0].endRaw;
    });
    if (multiEnd) {
      var where = 'workout "' + ordered[0].title + '" at ' + ordered[0].startRaw;
      problems.push(
        where +
          " carries more than one end_time; two workouts share its title and start, so rename one in Hevy",
      );
      continue;
    }
    var endTimes = parseAll(ordered, "endRaw").filter(function (value) {
      return value !== null;
    });
    var start = { iso: starts[0].iso, ms: minMs(starts) };
    var end = endTimes.length === 0 ? null : { iso: endTimes[0].iso, ms: maxMs(endTimes) };
    if (end === null) {
      problems.push('workout "' + ordered[0].startRaw + '": end_time is not a timestamp');
      continue;
    }
    var exercises = [];
    var byTitle = {};
    var meterValues = [];
    var setDurationSec = 0;
    for (var j = 0; j < ordered.length; j += 1) {
      var row = ordered[j];
      var exercise = byTitle[row.exerciseTitle];
      if (exercise === undefined) {
        exercise = [row.exerciseTitle, []];
        byTitle[row.exerciseTitle] = exercise;
        exercises.push(exercise);
      }
      exercise[1].push({ weightKg: toKilogram(row.weight), reps: row.reps });
      var metres = toMetres(row.distance);
      if (metres !== null) meterValues.push(metres);
      setDurationSec += row.durationSec === null ? 0 : row.durationSec;
    }
    var measuredSec = Math.round((end.ms - start.ms) / 1000);
    var digest = digestOf(identityOf(ordered[0]));
    var title = ordered[0].title === "" ? "Hevy " + start.iso.slice(0, 10) : ordered[0].title;
    var distanceM = meterValues.length === 0 ? null : round(sum(meterValues), 2);
    var propsExercises = exercises.map(function (exercise) {
      return { name: exercise[0], sets: exercise[1] };
    });
    var sourceId = SOURCE + ":" + digest;
    drafts.push({
      label: "record " + ordered[0].line,
      objectId: "hevy-workout-" + digest,
      sourceId: sourceId,
      title: title,
      createdAt: start.iso,
      props: {
        activity: "strength",
        startedAt: start.iso,
        durationSec: measuredSec > 0 ? measuredSec : setDurationSec,
        distanceM: distanceM,
        avgHeartRate: null,
        calories: null,
        exercises: propsExercises,
        source: SOURCE,
        sourceId: sourceId,
      },
      content: buildContent(ordered, start, end),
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
    return {
      action: "conflict",
      reason: "id is already an object with source " + String(props.source),
    };
  }
  if (props.sourceId !== draft.sourceId) {
    return { action: "conflict", reason: "id is already an object imported from another export" };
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
      var renamed = stored && typeof stored.title === "string" && stored.title !== "";
      var object = {
        id: draft.objectId,
        typeId: TYPE_ID,
        typeVersion: TYPE_VERSION,
        title: renamed ? stored.title : draft.title,
        contentJson: draft.content,
        propsJson: draft.props,
        createdAt: stored && stored.createdAt != null ? stored.createdAt : draft.createdAt,
        updatedAt: new Date().toISOString(),
        deletedAt: null,
      };
      try {
        mundus.objects.upsert({ object: object });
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

function inputRows(input) {
  if (Array.isArray(input)) return input;
  if (isPlainObject(input) && Array.isArray(input.rows)) return input.rows;
  return null;
}

function fail(result, error, problems) {
  result.error = error;
  if (problems) result.problems = problems;
  return result;
}

function main(input) {
  var result = { ok: false, connector: SOURCE, error: "", problems: [], counts: null, items: [] };
  if (typeof mundus === "undefined" || !mundus || !mundus.objects) {
    return fail(result, "the mundus SDK global is not installed");
  }
  var rows = inputRows(input);
  if (rows === null) return fail(result, "no input: pass Hevy set rows as an array or {rows}");
  var built = buildWorkoutDrafts(rows);
  if (built.problems.length > 0) {
    return fail(result, built.problems.length + " set row(s) cannot be imported", built.problems);
  }
  if (built.drafts.length === 0) return fail(result, "the input holds no workout");
  var converged = runConvergence(built.drafts);
  result.ok = true;
  result.counts = converged.counts;
  result.items = converged.items;
  return result;
}
