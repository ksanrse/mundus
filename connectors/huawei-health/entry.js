// Huawei Health QuickJS entry: cloud dry-fact sync, local export import, ready check.
var SOURCE = "huawei-health";
var TYPE_ID = "core.workout";
var ENTRY_VERSION = "0.6.0";
var MAX_PAGES = 5000;
var SHA_H = [];
var SHA_K = [];
(function () {
  var mark = {};
  for (var n = 2, c = 0; c < 64; n += 1) {
    if (mark[n]) continue;
    for (var m = n * n; m < 320; m += n) mark[m] = 1;
    if (c < 8) SHA_H.push(((Math.sqrt(n) - Math.floor(Math.sqrt(n))) * 4294967296) | 0);
    SHA_K.push(((Math.cbrt(n) - Math.floor(Math.cbrt(n))) * 4294967296) | 0);
    c += 1;
  }
})();

function rotr(x, n) {
  return (x >>> n) | (x << (32 - n));
}

function utf8Bytes(s) {
  var b = [];
  for (var i = 0; i < s.length; i += 1) {
    var c = s.charCodeAt(i);
    if (c < 0x80) b.push(c);
    else if (c < 0x800) b.push(0xc0 | (c >> 6), 0x80 | (c & 63));
    else if (c >= 0xd800 && c <= 0xdbff && i + 1 < s.length) {
      var p = 0x10000 + ((c - 0xd800) << 10) + (s.charCodeAt(++i) - 0xdc00);
      b.push(0xf0 | (p >> 18), 0x80 | ((p >> 12) & 63), 0x80 | ((p >> 6) & 63), 0x80 | (p & 63));
    } else b.push(0xe0 | (c >> 12), 0x80 | ((c >> 6) & 63), 0x80 | (c & 63));
  }
  return b;
}

// Pure-JS SHA-256 prefix (32 hex chars) matching workout.mjs and huawei_objects.rs.
function digestOf(text) {
  var b = utf8Bytes(text);
  var bits = b.length * 8;
  b.push(0x80);
  while (b.length % 64 !== 56) b.push(0);
  var hi = Math.floor(bits / 4294967296);
  var lo = bits >>> 0;
  b.push(hi >>> 24, hi >>> 16, hi >>> 8, hi, lo >>> 24, lo >>> 16, lo >>> 8, lo);
  var h = SHA_H.slice();
  var w = new Array(64);
  for (var o = 0; o < b.length; o += 64) {
    for (var i = 0; i < 16; i += 1) {
      var j = o + i * 4;
      w[i] = (b[j] << 24) | ((b[j + 1] & 255) << 16) | ((b[j + 2] & 255) << 8) | (b[j + 3] & 255);
    }
    for (i = 16; i < 64; i += 1) {
      var s0 = rotr(w[i - 15], 7) ^ rotr(w[i - 15], 18) ^ (w[i - 15] >>> 3);
      var s1 = rotr(w[i - 2], 17) ^ rotr(w[i - 2], 19) ^ (w[i - 2] >>> 10);
      w[i] = (w[i - 16] + s0 + w[i - 7] + s1) | 0;
    }
    var x = h.slice();
    for (i = 0; i < 64; i += 1) {
      var sA = rotr(x[0], 2) ^ rotr(x[0], 13) ^ rotr(x[0], 22);
      var sE = rotr(x[4], 6) ^ rotr(x[4], 11) ^ rotr(x[4], 25);
      var t1 = (x[7] + sE + ((x[4] & x[5]) ^ (~x[4] & x[6])) + SHA_K[i] + w[i]) | 0;
      var t2 = (sA + ((x[0] & x[1]) ^ (x[0] & x[2]) ^ (x[1] & x[2]))) | 0;
      x = [(t1 + t2) | 0, x[0], x[1], x[2], (x[3] + t1) | 0, x[4], x[5], x[6]];
    }
    for (i = 0; i < 8; i += 1) h[i] = (h[i] + x[i]) | 0;
  }
  return h
    .slice(0, 4)
    .map(function (v) {
      return (v >>> 0).toString(16).padStart(8, "0");
    })
    .join("");
}

function stableStringify(v) {
  if (Array.isArray(v)) return "[" + v.map(stableStringify).join(",") + "]";
  if (v !== null && typeof v === "object") {
    var keys = Object.keys(v).sort();
    return (
      "{" +
      keys
        .map(function (k) {
          return JSON.stringify(k) + ":" + stableStringify(v[k]);
        })
        .join(",") +
      "}"
    );
  }
  return JSON.stringify(v == null ? null : v);
}

function isObj(v) {
  return typeof v === "object" && v !== null && !Array.isArray(v);
}

var SPORT_TYPES = JSON.parse(
  '{"2":["hike","Mountain hike"],"3":["cycle","Cycle"],"4":["run","Run"],"5":["walk","Walk"],"101":["run","Indoor run"],"102":["swim","Pool swim"],"103":["cycle","Indoor cycle"],"104":["swim","Open water swim"],"111":["cross-trainer","Cross trainer"],"113":["strength","Strength"],"116":["walk","Indoor walk"],"117":["other","Other"],"118":["run","Cross-country run"],"145":["crossfit","Crossfit"],"146":["hiit","HIIT"],"257":["walk","Outdoor walk"],"258":["run","Outdoor run"],"259":["cycle","Outdoor cycle"],"262":["swim","Pool swim"],"281":["walk","Outdoor walk"],"282":["hike","Hike"]}',
);
function sportTypeInfo(code) {
  var k = SPORT_TYPES[code];
  return k
    ? { activity: k[0], name: k[1], known: true }
    : { activity: "other", name: "Other", known: false };
}

function numField(m, field, label, problems) {
  var v = m[field];
  if (v === undefined || v === null) return { ok: true, has: false, v: null };
  if (typeof v !== "number" || !isFinite(v) || v < 0) {
    problems.push(label + ": " + field + " is not a number >= 0");
    return { ok: false };
  }
  return { ok: true, has: true, v: v };
}

function readActivity(entry, label, recordDay, problems) {
  if (!isObj(entry)) return (problems.push(label + ": not an object"), null);
  var summary = {};
  if (typeof entry.summaryData === "string") {
    try {
      summary = JSON.parse(entry.summaryData);
    } catch (e) {
      return (problems.push(label + ": summaryData is not readable JSON"), null);
    }
  }
  var m = Object.assign({}, summary, entry);
  if (
    typeof m.sportType !== "number" ||
    !isFinite(m.sportType) ||
    Math.floor(m.sportType) !== m.sportType
  )
    return (problems.push(label + ": sportType is not an integer"), null);
  if (typeof m.startTime !== "number" || !isFinite(m.startTime))
    return (problems.push(label + ": startTime is not a number"), null);
  var d = new Date(m.startTime);
  if (isNaN(d.getTime()) || d.getUTCFullYear() < 2000 || d.getUTCFullYear() > 2100)
    return (problems.push(label + ": startTime is not a plausible epoch milliseconds"), null);
  var tt = numField(m, "totalTime", label, problems);
  if (!tt.ok) return null;
  if (!tt.has) return (problems.push(label + ": totalTime is missing"), null);
  var dist = numField(m, "totalDistance", label, problems);
  var cal = numField(m, "totalCalories", label, problems);
  if (!dist.ok || !cal.ok) return null;
  return {
    label: label,
    sportType: m.sportType,
    startTimeMs: m.startTime,
    startedAt: d.toISOString(),
    timeZone: typeof m.timeZone === "string" ? m.timeZone : null,
    durationMs: tt.v,
    durationSec: Math.round(tt.v / 1000),
    distanceM: dist.has ? Math.round(dist.v * 100) / 100 : null,
    totalDistance: dist.has ? dist.v : null,
    calories: cal.has ? Math.round(cal.v / 1000) : null,
    totalCalories: cal.has ? cal.v : null,
    raw: entry,
    recordDay: typeof recordDay === "number" ? recordDay : null,
  };
}

function readExport(text) {
  var root;
  try {
    root = JSON.parse(text.charCodeAt(0) === 0xfeff ? text.slice(1) : text);
  } catch (e) {
    return {
      error: "export is not readable JSON in-node (" + e.message + "); use cli.mjs",
    };
  }
  if (!Array.isArray(root)) return { error: "export root is not an array of entries" };
  var rows = [];
  var problems = [];
  for (var i = 0; i < root.length; i += 1) {
    var e = root[i];
    var lbl = "entry " + (i + 1);
    if (isObj(e) && Array.isArray(e.motionPathData)) {
      for (var j = 0; j < e.motionPathData.length; j += 1) {
        var r = readActivity(
          e.motionPathData[j],
          lbl + " activity " + (j + 1),
          e.recordDay,
          problems,
        );
        if (r) rows.push(r);
      }
    } else {
      var s = readActivity(e, lbl, null, problems);
      if (s) rows.push(s);
    }
  }
  return { rows: rows, problems: problems };
}

function buildWorkoutDrafts(rows, fileName) {
  var problems = [];
  var claimed = {};
  var drafts = [];
  for (var i = 0; i < rows.length; i += 1) {
    var r = rows[i];
    var key = r.startTimeMs + "\u0000" + r.sportType;
    if (claimed[key]) {
      problems.push(r.label + ": duplicates " + claimed[key] + " (same start and sport)");
      continue;
    }
    claimed[key] = r.label;
    var sp = sportTypeInfo(r.sportType);
    var digest = digestOf(key);
    var sourceId = SOURCE + ":" + digest;
    drafts.push({
      objectId: "huawei-health-workout-" + digest,
      sourceId: sourceId,
      title: sp.name + " " + r.startedAt.slice(0, 10),
      props: {
        activity: sp.activity,
        startedAt: r.startedAt,
        durationSec: r.durationSec,
        distanceM: r.distanceM,
        avgHeartRate: null,
        calories: r.calories,
        exercises: [],
        source: SOURCE,
        sourceId: sourceId,
        deviceId: null,
      },
      content: {
        huaweiHealth: {
          version: 1,
          fileName: fileName,
          sport: { code: r.sportType, name: sp.name, activity: sp.activity, known: sp.known },
          workout: {
            startTimeMs: r.startTimeMs,
            startedAt: r.startedAt,
            timeZone: r.timeZone,
            durationMs: r.durationMs,
            totalDistance: r.totalDistance,
            totalCalories: r.totalCalories,
          },
          recordDay: r.recordDay,
          raw: r.raw,
        },
      },
    });
  }
  return { drafts: drafts, problems: problems };
}

function classifyExisting(existing, draft) {
  if (!existing) return { action: "create", reason: "" };
  if (existing.typeId !== TYPE_ID)
    return { action: "conflict", reason: "id is already a " + existing.typeId + " object" };
  var p = existing.propsJson || {};
  if (p.source !== SOURCE)
    return { action: "conflict", reason: "id belongs to source " + String(p.source) };
  if (p.sourceId !== draft.sourceId)
    return { action: "conflict", reason: "id was imported from another export" };
  var same =
    stableStringify(existing.propsJson) === stableStringify(draft.props) &&
    stableStringify(existing.contentJson) === stableStringify(draft.content);
  return same ? { action: "skip", reason: "unchanged" } : { action: "update", reason: "" };
}

function runConvergence(drafts) {
  var ids = drafts.map(function (d) {
    return d.objectId;
  });
  var list = ids.length ? mundus.objects.list({ ids: ids }) || [] : [];
  var existing = {};
  for (var i = 0; i < list.length; i += 1) existing[list[i].id] = list[i];
  var counts = { create: 0, update: 0, skip: 0, conflict: 0, failed: 0 };
  var items = [];
  for (i = 0; i < drafts.length; i += 1) {
    var d = drafts[i];
    var st = existing[d.objectId];
    var dec = classifyExisting(st, d);
    var action = dec.action;
    var reason = dec.reason;
    if (action === "create" || action === "update") {
      try {
        var title = st && typeof st.title === "string" && st.title !== "" ? st.title : d.title;
        mundus.objects.upsert({
          id: d.objectId,
          typeId: TYPE_ID,
          title: title,
          props: d.props,
          content: d.content,
        });
      } catch (e) {
        action = "failed";
        reason = String(e && e.message ? e.message : e);
      }
    }
    counts[action] += 1;
    items.push({ id: d.objectId, title: d.title, action: action, reason: reason });
  }
  return { counts: counts, items: items };
}

var CLOUD_LEGACY = [1, 2, 7, 9, 11, 16];
var CLOUD_POINT = [10002, 10006, 200003, 400012, 500010];
function cpKey(account, stream) {
  return "mundus.connector.huawei-health.v2." + account + "." + stream;
}
function readCheckpoint(account, stream) {
  var raw = mundus.kv.get(cpKey(account, stream));
  if (!raw) return { cursor: 0, expected: 0 };
  var p = JSON.parse(raw);
  if (p.account !== account || p.stream !== stream) throw new Error("corrupt checkpoint " + stream);
  return { cursor: p.cursor || 0, expected: p.expected || 0 };
}
function nextStreamVersion(reply, prev, expected) {
  if (reply.resultCode !== 0) throw new Error("Huawei stream resultCode " + reply.resultCode);
  var v = reply.currentVersion;
  if (typeof v === "number" && v > prev) return v;
  if (reply.count === 0 && prev >= expected && (!v || v === prev)) return null;
  throw new Error("Huawei stream cursor did not advance");
}
function streamPath(group, kind) {
  if (group === "legacy" && kind === 1) return "sport/getSportsDataByVersion";
  if (group === "legacy" && kind === 2) return "path/getMotionPathByVersion";
  return "health/getHealthDataByVersion";
}
function writeProgress(p) {
  mundus.kv.set("mundus.connector.huawei-health.progress", JSON.stringify(p));
}

function syncOneStream(account, group, kind, target, res, prog) {
  var stream = group + "-" + kind;
  var prev = readCheckpoint(account, stream);
  if (target < prev.cursor || target < prev.expected)
    throw new Error("version regressed " + stream);
  var cursor = prev.cursor;
  if (cursor >= target && prev.expected >= target) return "ok";
  var path = streamPath(group, kind);
  var advanced = false;
  var completed = false;
  prog.stream = stream;
  writeProgress(prog);
  for (var page = 0; page < MAX_PAGES; page += 1) {
    var req = { version: cursor, dataType: 2 };
    if (!(group === "legacy" && (kind === 1 || kind === 2))) req.type = kind;
    var reply = mundus.http.post({ path: path, params: req, ingest: { stream: stream } });
    if (reply.resultCode === 101) return "archived";
    var next = nextStreamVersion(reply, cursor, target);
    res.pagesSynced += 1;
    res.metricsWritten += reply.metricsWritten || 0;
    res.objectsWritten += reply.objectsWritten || 0;
    res.recordsCount += reply.count || 0;
    Object.assign(prog, {
      pagesSynced: res.pagesSynced,
      metricsWritten: res.metricsWritten,
      objectsWritten: res.objectsWritten,
      recordsCount: res.recordsCount,
    });
    writeProgress(prog);
    cursor = next !== null ? next : cursor;
    advanced = true;
    mundus.kv.set(
      cpKey(account, stream),
      JSON.stringify({
        account: account,
        stream: stream,
        cursor: cursor,
        expected: target,
        complete: next === null,
      }),
    );
    if (next === null) {
      completed = true;
      break;
    }
  }
  if (!completed) throw new Error("Huawei stream " + stream + " exceeded " + MAX_PAGES + " pages");
  if (advanced) res.streamsSynced += 1;
  return "ok";
}

function runCloudSync() {
  var res = {
    ok: false,
    connector: SOURCE,
    mode: "sync",
    error: "",
    account: null,
    dataOrigin: null,
    streamsChecked: 0,
    streamsSynced: 0,
    pagesSynced: 0,
    metricsWritten: 0,
    objectsWritten: 0,
    recordsCount: 0,
    archivedPending: [],
  };
  var auth = mundus.auth.info();
  if (
    !auth ||
    auth.connected !== true ||
    typeof auth.account !== "string" ||
    auth.account.length !== 64
  )
    return fail(res, "Аккаунт Huawei Health не подключён — выполните вход в окне подключения");
  var account = auth.account;
  res.account = account;
  res.dataOrigin = auth.dataOrigin || null;
  var groups = [
    ["legacy", CLOUD_LEGACY],
    ["point", CLOUD_POINT],
  ];
  var prog = {
    group: "legacy",
    groupIndex: 0,
    groupTotal: 2,
    stream: "",
    streamsDone: 0,
    streamsTotal: 0,
    pagesSynced: 0,
    metricsWritten: 0,
    objectsWritten: 0,
    recordsCount: 0,
  };
  var archivedQueue = [];
  for (var g = 0; g < groups.length; g += 1) {
    var group = groups[g][0];
    var kinds = groups[g][1];
    Object.assign(prog, { group: group, groupIndex: g + 1, stream: group + "-versions" });
    writeProgress(prog);
    var syncKeys = kinds.map(function (k) {
      return { type: k, dataType: 2 };
    });
    var verRes = mundus.http.post({
      path: "common/getSyncVersions",
      params: { syncKeys: syncKeys },
      ingest: { stream: group + "-versions" },
    });
    if (verRes.resultCode !== 0 || !verRes.body || !Array.isArray(verRes.body.versions))
      return fail(res, "Huawei getSyncVersions failed for " + group);
    prog.streamsTotal += verRes.body.versions.filter(function (v) {
      return v.version > 0;
    }).length;
    for (var vi = 0; vi < verRes.body.versions.length; vi += 1) {
      var kind = verRes.body.versions[vi].type;
      var target = verRes.body.versions[vi].version;
      res.streamsChecked += 1;
      if (!target || target <= 0) continue;
      if (syncOneStream(account, group, kind, target, res, prog) === "archived")
        archivedQueue.push([group, kind, target]);
      prog.streamsDone += 1;
      writeProgress(prog);
    }
  }
  for (var aq = 0; aq < archivedQueue.length; aq += 1) {
    var item = archivedQueue[aq];
    if (syncOneStream(account, item[0], item[1], item[2], res, prog) === "archived")
      res.archivedPending.push(item[0] + "-" + item[1]);
  }
  mundus.kv.set(cpKey(account, "last_success"), JSON.stringify({ at: new Date().toISOString() }));
  res.ok = true;
  return res;
}

function ready() {
  return { status: "ready", connector: SOURCE, version: ENTRY_VERSION };
}
function fail(r, error, problems) {
  r.error = error;
  if (problems) r.problems = problems;
  return r;
}
function main(input) {
  if (input === null || typeof input !== "object" || Array.isArray(input)) return ready();
  if (input.mode === "sync" || input.sync === true) return runCloudSync();
  if (typeof input.text !== "string") return ready();
  var result = { ok: false, connector: SOURCE, error: "", problems: [], counts: null, items: [] };
  if (typeof mundus === "undefined" || !mundus || !mundus.objects)
    return fail(result, "the mundus SDK global is not installed");
  var read = readExport(input.text);
  if (read.error) return fail(result, read.error);
  if (read.problems.length > 0)
    return fail(result, read.problems.length + " entr(y/ies) cannot be imported", read.problems);
  if (read.rows.length === 0) return fail(result, "the file holds no activity");
  var built = buildWorkoutDrafts(
    read.rows,
    typeof input.fileName === "string" ? input.fileName : null,
  );
  if (built.problems.length > 0)
    return fail(result, built.problems.length + " activity cannot be imported", built.problems);
  if (built.drafts.length === 0) return fail(result, "the file holds no activity");
  var converged = runConvergence(built.drafts);
  return Object.assign(result, { ok: true, counts: converged.counts, items: converged.items });
}
