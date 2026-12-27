// Reading the Huawei Health data export: the "motion path detail data" JSON
// inside the ZIP the Huawei Health app delivers on a data-export request.
//
// The file has shipped in three shapes over the years, and this reader accepts
// all of them:
//   * day-grouped — a list of `{ recordDay, motionPathData: [...] }`,
//   * flat — a list of activity entries directly,
//   * current — activity entries whose summary travels as a JSON-encoded
//     string in `summaryData` (older files carry the same summary inside the
//     `attribute` string, after the `HW_EXT_TRACK_SIMPLIFY@is` marker).
//
// Two quirks of the real files are handled here rather than in every caller:
// a BOM at the start, and a `partTimeMap` object whose keys the exporter
// sometimes writes without quotes, which makes the whole file invalid JSON.
// The repair replaces that one value with `null`; everything else is parsed
// as written. A file that still does not parse after the repair is refused
// with its own error — no silent guessing.
//
// Only the summary level is read: sport type, start, duration, distance,
// calories. The per-second track data (route, heart-rate points) stays
// untouched inside `raw` and is not modeled — see docs/huawei-health.md.

const BOM = 0xfeff;
const SIMPLIFY_MARKER = "&&HW_EXT_TRACK_SIMPLIFY@is";
const PART_TIME_MAP = '"partTimeMap"';

function isPlainObject(value) {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

/**
 * The file as written, with every `"partTimeMap":{...}` value replaced by
 * `null`. The scan is brace-matching and string-aware, so a nested value or a
 * quoted brace inside it cannot confuse it; a `partTimeMap` that is not an
 * object is left alone and the parse below fails on its own.
 */
export function repairPartTimeMap(text) {
  let out = "";
  let index = 0;
  while (index < text.length) {
    const at = text.indexOf(PART_TIME_MAP, index);
    if (at === -1) {
      out += text.slice(index);
      break;
    }
    out += text.slice(index, at);
    let cursor = at + PART_TIME_MAP.length;
    while (/\s/.test(text[cursor])) cursor += 1;
    if (text[cursor] !== ":") {
      out += PART_TIME_MAP;
      index = at + PART_TIME_MAP.length;
      continue;
    }
    cursor += 1;
    while (/\s/.test(text[cursor])) cursor += 1;
    if (text[cursor] !== "{") {
      out += PART_TIME_MAP;
      index = at + PART_TIME_MAP.length;
      continue;
    }
    const end = matchBrace(text, cursor);
    if (end === -1) {
      out += text.slice(at);
      break;
    }
    out += '"partTimeMap":null';
    index = end + 1;
  }
  return out;
}

/** The index of the brace closing the one at `open`, or -1. Strings count. */
function matchBrace(text, open) {
  let depth = 0;
  let inString = false;
  for (let index = open; index < text.length; index += 1) {
    const char = text[index];
    if (inString) {
      if (char === "\\") index += 1;
      else if (char === '"') inString = false;
      continue;
    }
    if (char === '"') inString = true;
    else if (char === "{") depth += 1;
    else if (char === "}") {
      depth -= 1;
      if (depth === 0) return index;
    }
  }
  return -1;
}

/** The export root: a JSON array, BOM and the partTimeMap quirk aside. */
export function parseExportRoot(text) {
  const source = text.charCodeAt(0) === BOM ? text.slice(1) : text;
  try {
    return JSON.parse(source);
  } catch (first) {
    try {
      return JSON.parse(repairPartTimeMap(source));
    } catch {
      throw new Error(
        `export is not readable JSON (${first.message}); ` +
          "even the known partTimeMap repair did not help",
      );
    }
  }
}

/**
 * The summary object of one entry: `summaryData` when the export carries it
 * as a string, else the tail of the `attribute` string after the simplify
 * marker, else an empty object. A summary that is present but not readable
 * JSON is a problem of that entry, not of the whole file.
 */
function summaryOf(entry, label, problems) {
  if (typeof entry.summaryData === "string") {
    try {
      return JSON.parse(entry.summaryData);
    } catch {
      problems.push(`${label}: summaryData is not readable JSON`);
      return null;
    }
  }
  if (typeof entry.attribute === "string" && entry.attribute.includes(SIMPLIFY_MARKER)) {
    const tail = entry.attribute.slice(
      entry.attribute.indexOf(SIMPLIFY_MARKER) + SIMPLIFY_MARKER.length,
    );
    try {
      return JSON.parse(tail);
    } catch {
      problems.push(`${label}: the summary inside attribute is not readable JSON`);
      return null;
    }
  }
  return {};
}

function numberField(merged, field, label, problems) {
  const value = merged[field];
  if (value === undefined || value === null) return { present: false, value: null };
  if (typeof value !== "number" || !Number.isFinite(value) || value < 0) {
    problems.push(`${label}: ${field} ${JSON.stringify(value)} is not a number >= 0`);
    return { present: true, value: null, invalid: true };
  }
  return { present: true, value };
}

/**
 * One activity entry as plain data. `problems` holds the entries that cannot
 * be imported at all; nothing is coerced into a valid-looking value, and a
 * missing duration is refused rather than defaulted — a guessed duration
 * would be invented data.
 */
function readActivity(entry, label, recordDay, problems) {
  if (!isPlainObject(entry)) {
    problems.push(`${label}: not an object`);
    return null;
  }
  const summary = summaryOf(entry, label, problems);
  if (summary === null) return null;
  // The entry wins over the summary on the fields both carry.
  const merged = { ...summary, ...entry };

  const sportType = merged.sportType;
  if (!Number.isInteger(sportType)) {
    problems.push(`${label}: sportType ${JSON.stringify(sportType)} is not an integer`);
    return null;
  }
  const startTime = merged.startTime;
  if (typeof startTime !== "number" || !Number.isFinite(startTime)) {
    problems.push(`${label}: startTime ${JSON.stringify(startTime)} is not a number`);
    return null;
  }
  const start = new Date(startTime);
  const year = start.getUTCFullYear();
  if (Number.isNaN(start.getTime()) || year < 2000 || year > 2100) {
    // A seconds-vs-milliseconds confusion would land in 1970; refuse it
    // instead of importing a workout nobody ran.
    problems.push(`${label}: startTime ${startTime} is not a plausible epoch milliseconds`);
    return null;
  }
  const totalTime = numberField(merged, "totalTime", label, problems);
  if (!totalTime.present || totalTime.invalid) {
    if (!totalTime.present) problems.push(`${label}: totalTime is missing`);
    return null;
  }
  const distance = numberField(merged, "totalDistance", label, problems);
  if (distance.invalid) return null;
  const calories = numberField(merged, "totalCalories", label, problems);
  if (calories.invalid) return null;

  return {
    label,
    sportType,
    startTimeMs: startTime,
    startedAt: start.toISOString(),
    timeZone: typeof merged.timeZone === "string" ? merged.timeZone : null,
    durationMs: totalTime.value,
    durationSec: Math.round(totalTime.value / 1000),
    distanceM: distance.present ? Math.round(distance.value * 100) / 100 : null,
    totalDistance: distance.present ? distance.value : null,
    calories: calories.present ? Math.round(calories.value / 1000) : null,
    totalCalories: calories.present ? calories.value : null,
    summary,
    raw: entry,
    recordDay: Number.isInteger(recordDay) ? recordDay : null,
  };
}

/**
 * `{ rows, problems }` for a whole export file. Day-grouped entries hand their
 * `motionPathData` members over one by one; everything else is read as one
 * activity per array element.
 */
export function readExport(text) {
  const root = parseExportRoot(text);
  if (!Array.isArray(root)) {
    throw new Error("export root is not an array of entries");
  }
  const rows = [];
  const problems = [];
  for (const [index, entry] of root.entries()) {
    const label = `entry ${index + 1}`;
    if (isPlainObject(entry) && Array.isArray(entry.motionPathData)) {
      for (const [subIndex, sub] of entry.motionPathData.entries()) {
        const row = readActivity(
          sub,
          `${label} activity ${subIndex + 1}`,
          entry.recordDay,
          problems,
        );
        if (row !== null) rows.push(row);
      }
      continue;
    }
    const row = readActivity(entry, label, null, problems);
    if (row !== null) rows.push(row);
  }
  return { rows, problems };
}
