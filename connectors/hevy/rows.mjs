// Hevy export rows: the flat one-row-per-set shape a CSV export parses into,
// and the reader that produces it. Pure module — no node: imports — so any
// caller (the Node CLI path, an in-node entry's caller, a Manager page)
// can parse an export without pulling node:crypto. workout.mjs re-exports
// the pieces the Node path has always imported from it.
//
// readSetRows mirrors the pre-refactor workout.mjs reader verbatim,
// including its set_index check (value === null only). The only import is
// the pure dates.mjs (no node: builtins anywhere in this chain).

import { parseHevyInstant } from "./dates.mjs";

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

export const REQUIRED_COLUMNS = ["title", "start_time", "end_time", "exercise_title", "set_index"];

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
export function resolveUnits(headers) {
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
