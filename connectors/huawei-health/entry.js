// Huawei Health in-node entry: runs inside the node's QuickJS VM
// (runtime/crates/mundus-connectors). Plain script, no Node APIs — the VM
// has no require/process/fetch/TextEncoder, and the installer copies ONLY
// connector.json + this file (install.rs), so the file is self-contained by
// contract. The sha256/UTF-8 and convergence core mirrors the Node path
// (node:crypto, connectors/lib/converge.mjs); entry.test.mjs pins both
// against node:crypto vectors, Node-path draft parity and repeat-import
// behavior. No imports: the VM has no module system.
//
// Input (POST /v1/connectors/run {id, input}): the export rows — an array
// (or {rows}) as produced by connectors/huawei-health/export.mjs readExport
// from the export file content. Parsing stays in that pure module, shared
// by the Node CLI path and any caller; this entry derives ids, builds
// core.workout drafts, converges and writes. Output: a JSON result object;
// data problems are reported, not thrown. File-sourced only — live cloud
// sync is not available in-node (no network) and is not invented here.
//
// SDK calls (declared in connector.json permissions): mundus.objects.list,
// mundus.objects.upsert ({object} mirrors the kernel op params; the host
// validates the core.workout shape). objects.snapshot is not in the SDK, so
// in-node writes carry no expectedSnapshot — the Node CLI path remains the
// snapshot-protected one.

var SOURCE = "huawei-health";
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

// --- drafts (mirrors connectors/huawei-health/workout.mjs + content.mjs) ---

function validRow(row, problems) {
  var label = isPlainObject(row) && typeof row.label === "string" ? row.label : "row";
  if (!isPlainObject(row)) {
    problems.push(label + ": not an object");
    return false;
  }
  if (
    typeof row.sportType !== "number" ||
    !isFinite(row.sportType) ||
    Math.floor(row.sportType) !== row.sportType
  ) {
    problems.push(label + ": sportType is not an integer");
    return false;
  }
  if (typeof row.startTimeMs !== "number" || !isFinite(row.startTimeMs)) {
    problems.push(label + ": startTimeMs is not a number");
    return false;
  }
  if (typeof row.startedAt !== "string" || isNaN(Date.parse(row.startedAt))) {
    problems.push(label + ": startedAt is not a timestamp");
    return false;
  }
  if (typeof row.durationSec !== "number" || !isFinite(row.durationSec) || row.durationSec < 0) {
    problems.push(label + ": durationSec is not a number >= 0");
    return false;
  }
  return true;
}

function buildWorkoutDrafts(rows) {
  var problems = [];
  var claimed = {};
  var drafts = [];
  for (var i = 0; i < rows.length; i += 1) {
    var row = rows[i];
    if (!validRow(row, problems)) continue;
    var identity = row.startTimeMs + SEPARATOR + row.sportType;
    if (claimed[identity] !== undefined) {
      problems.push(
        row.label + ": duplicates " + claimed[identity] + " (same startTime and sportType)",
      );
      continue;
    }
    claimed[identity] = row.label;
    var sport = sportTypeInfo(row.sportType);
    var digest = digestOf(identity);
    var sourceId = SOURCE + ":" + digest;
    drafts.push({
      label: row.label,
      objectId: "huawei-health-workout-" + digest,
      sourceId: sourceId,
      title: sport.name + " " + row.startedAt.slice(0, 10),
      createdAt: row.startedAt,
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
      content: {
        huaweiHealth: {
          version: CONTENT_VERSION,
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
          summary: row.summary,
          raw: row.raw,
          recordDay: row.recordDay,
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
  if (rows === null) return fail(result, "no input: pass export rows as an array or {rows}");
  var built = buildWorkoutDrafts(rows);
  if (built.problems.length > 0) {
    return fail(result, built.problems.length + " row(s) cannot be imported", built.problems);
  }
  if (built.drafts.length === 0) return fail(result, "the input holds no activity");
  var converged = runConvergence(built.drafts);
  result.ok = true;
  result.counts = converged.counts;
  result.items = converged.items;
  return result;
}
