// Hevy flattens a workout to one row per set; Mundus Core keeps one `core.workout`
// object. This module owns that grouping and the canonical shape it produces.
//
// `props` must satisfy core.workout exactly as registered in
// core/crates/domain/src/type/definitions/workout.json: the schema is closed
// (`additionalProperties: false`), so a set may hold only `weightKg` and
// `reps`. Everything else the export carries — set type, RPE, per-set
// distance and duration, exercise notes, superset ids, the raw timestamps and
// the original units — goes into `contentJson`, whose contract for this type
// is a free-form JSON object. Nothing the export said is dropped.

import { createHash } from "node:crypto";
import { SOURCE } from "./canonical.mjs";
import { buildContent } from "./content.mjs";
import { parseHevyInstant } from "./dates.mjs";
import { round, toKilogram, toMetres } from "./units.mjs";

// The columns a Hevy export ships, in its own order. The weight and distance
// columns come in a metric or an imperial spelling, never both.
export const EXPORT_COLUMNS = [
  "title",
  "start_time",
  "end_time",
  "description",
  "exercise_title",
  "superset_id",
  "exercise_notes",
  "set_index",
  "set_type",
  "weight_kg",
  "reps",
  "distance_km",
  "duration_seconds",
  "rpe",
];

const REQUIRED_COLUMNS = ["title", "start_time", "end_time", "exercise_title", "set_index"];
const IDENTITY_SEPARATOR = "\u0000";

function text(value) {
  return String(value ?? "").trim();
}

function parseNumber(raw) {
  const source = text(raw);
  if (source === "") return { value: null };
  const value = Number(source.replace(",", "."));
  if (!Number.isFinite(value)) return { invalid: source };
  return { value };
}

function parseInteger(raw) {
  const parsed = parseNumber(raw);
  if (parsed.invalid !== undefined) return parsed;
  if (parsed.value === null) return { value: null };
  if (!Number.isInteger(parsed.value)) return { invalid: String(raw).trim() };
  return { value: parsed.value };
}

/**
 * Which unit each measured column is written in. The export carries one of the
 * pair per file; both at once is ambiguous, so it is refused rather than
 * guessed.
 */
function resolveUnits(headers) {
  const pick = (metric, imperial, label) => {
    const hasMetric = headers.includes(metric);
    const hasImperial = headers.includes(imperial);
    if (hasMetric && hasImperial) {
      throw new Error(`CSV holds both ${metric} and ${imperial}; keep one ${label} unit`);
    }
    if (hasMetric) return { column: metric, unit: metric === "weight_kg" ? "kg" : "km" };
    if (hasImperial) return { column: imperial, unit: imperial === "weight_lbs" ? "lb" : "mi" };
    return null;
  };
  return {
    weight: pick("weight_kg", "weight_lbs", "weight"),
    distance: pick("distance_km", "distance_miles", "distance"),
  };
}

/**
 * One set of the export as plain data. `problems` holds lines that cannot be
 * imported at all; nothing is coerced into a valid-looking value.
 */
export function readSetRows({ headers, records }, units = resolveUnits(headers)) {
  const missing = REQUIRED_COLUMNS.filter((column) => !headers.includes(column));
  if (missing.length > 0) {
    throw new Error(`CSV is missing required column(s): ${missing.join(", ")}`);
  }
  const rows = [];
  const problems = [];
  for (const { line, fields } of records) {
    const start = parseHevyInstant(fields.start_time);
    if (start === null) {
      problems.push(`record ${line}: start_time "${text(fields.start_time)}" is not a timestamp`);
      continue;
    }
    const exerciseTitle = text(fields.exercise_title);
    if (exerciseTitle === "") {
      problems.push(`record ${line}: exercise_title is empty`);
      continue;
    }
    const setIndex = parseInteger(fields.set_index);
    if (setIndex.value === null) {
      problems.push(`record ${line}: set_index "${text(fields.set_index)}" is not an integer`);
      continue;
    }
    const reps = parseInteger(fields.reps);
    if (reps.invalid !== undefined) {
      problems.push(`record ${line}: reps "${reps.invalid}" is not an integer`);
      continue;
    }
    const weight =
      units.weight === null ? { value: null } : parseNumber(fields[units.weight.column]);
    if (weight.invalid !== undefined) {
      problems.push(`record ${line}: ${units.weight.column} "${weight.invalid}" is not a number`);
      continue;
    }
    const distance =
      units.distance === null ? { value: null } : parseNumber(fields[units.distance.column]);
    if (distance.invalid !== undefined) {
      problems.push(
        `record ${line}: ${units.distance.column} "${distance.invalid}" is not a number`,
      );
      continue;
    }
    const duration = parseNumber(fields.duration_seconds);
    if (duration.invalid !== undefined) {
      problems.push(`record ${line}: duration_seconds "${duration.invalid}" is not a number`);
      continue;
    }
    const rpe = parseNumber(fields.rpe);
    if (rpe.invalid !== undefined) {
      problems.push(`record ${line}: rpe "${rpe.invalid}" is not a number`);
      continue;
    }
    if (weight.value !== null && weight.value < 0) {
      problems.push(`record ${line}: negative weight`);
      continue;
    }
    rows.push({
      line,
      title: text(fields.title),
      startRaw: text(fields.start_time),
      endRaw: text(fields.end_time),
      description: text(fields.description),
      exerciseTitle,
      exerciseNotes: text(fields.exercise_notes),
      supersetId: text(fields.superset_id),
      setIndex: setIndex.value,
      setType: text(fields.set_type),
      weight: weight.value === null ? null : { value: weight.value, unit: units.weight.unit },
      reps: reps.value,
      distance:
        distance.value === null ? null : { value: distance.value, unit: units.distance.unit },
      durationSec: duration.value === null ? null : Math.round(duration.value),
      rpe: rpe.value,
    });
  }
  return { rows, problems };
}

function identityOf(row) {
  return `${row.title}${IDENTITY_SEPARATOR}${row.startRaw}`;
}

/** Stable across exports: the same workout keeps its id when its sets change. */
function digestOf(identity) {
  return createHash("sha256").update(identity, "utf8").digest("hex").slice(0, 32);
}

function shortDate(iso) {
  return iso.slice(0, 10);
}

/**
 * One JSON object per workout. Rows are grouped by the pair no export changes
 * casually — the title and the start timestamp — then ordered as the app shows
 * them: exercises in first-seen order, sets by `set_index`.
 */
export function buildWorkoutDrafts(rows) {
  const problems = [];
  const groups = new Map();
  for (const row of rows) {
    const identity = identityOf(row);
    const group = groups.get(identity);
    if (group === undefined) groups.set(identity, [row]);
    else group.push(row);
  }

  const drafts = [];
  for (const [identity, group] of groups) {
    const ordered = [...group].sort((a, b) => a.setIndex - b.setIndex || a.line - b.line);
    const starts = ordered.map((row) => parseHevyInstant(row.startRaw)).filter((value) => value);
    if (starts.length !== ordered.length) {
      problems.push(`workout "${ordered[0].startRaw}": start_time is not a timestamp`);
      continue;
    }
    if (new Set(ordered.map((row) => row.endRaw)).size > 1) {
      problems.push(
        `workout "${ordered[0].title}" at ${ordered[0].startRaw} carries more than one ` +
          "end_time; two workouts share its title and start, so rename one in Hevy",
      );
      continue;
    }
    const endTimes = ordered.map((row) => parseHevyInstant(row.endRaw)).filter((value) => value);
    const start = { iso: starts[0].iso, ms: Math.min(...starts.map((value) => value.ms)) };
    const end =
      endTimes.length === 0
        ? null
        : { iso: endTimes[0].iso, ms: Math.max(...endTimes.map((value) => value.ms)) };
    if (end === null) {
      // A guessed duration would be invented data, so the workout is refused
      // rather than written with a duration the export never stated.
      problems.push(`workout "${ordered[0].startRaw}": end_time is not a timestamp`);
      continue;
    }

    const exercises = [];
    const byTitle = new Map();
    for (const row of ordered) {
      let exercise = byTitle.get(row.exerciseTitle);
      if (exercise === undefined) {
        exercise = [row.exerciseTitle, []];
        byTitle.set(row.exerciseTitle, exercise);
        exercises.push(exercise);
      }
      exercise[1].push({ weightKg: toKilogram(row.weight), reps: row.reps });
    }

    const meterValues = ordered
      .map((row) => toMetres(row.distance))
      .filter((value) => value !== null);
    const setDurationSec = ordered.reduce((total, row) => total + (row.durationSec ?? 0), 0);
    const measuredSec = end === null ? 0 : Math.round((end.ms - start.ms) / 1000);
    const digest = digestOf(identity);
    const title = ordered[0].title === "" ? `Hevy ${shortDate(start.iso)}` : ordered[0].title;

    drafts.push({
      line: ordered[0].line,
      objectId: `hevy-workout-${digest}`,
      sourceId: `${SOURCE}:${digest}`,
      title,
      createdAt: start.iso,
      props: {
        activity: "strength",
        startedAt: start.iso,
        durationSec: measuredSec > 0 ? measuredSec : setDurationSec,
        distanceM:
          meterValues.length === 0
            ? null
            : round(
                meterValues.reduce((total, value) => total + value, 0),
                2,
              ),
        avgHeartRate: null,
        calories: null,
        exercises: exercises.map(([name, sets]) => ({ name, sets })),
        source: SOURCE,
        sourceId: `${SOURCE}:${digest}`,
      },
      content: buildContent(ordered, { start, end }),
    });
  }
  return { drafts, problems };
}
