// What a Hevy workout said, kept whole. `props` is closed by the registered
// schema, so everything the export carries beyond weight and reps — set type,
// RPE, per-set distance and duration, exercise notes, superset ids, the raw
// timestamps, the original units — lands here, under one `hevy` namespace of
// the free-form content object.

import { CONTENT_VERSION } from "./canonical.mjs";
import { toKilogram, toMetres } from "./units.mjs";

/** `{ hevy: { ... } }` for one workout's rows, already ordered. */
export function buildContent(rows, { start, end }) {
  const exercises = [];
  const byTitle = new Map();
  for (const row of rows) {
    let exercise = byTitle.get(row.exerciseTitle);
    if (exercise === undefined) {
      exercise = { title: row.exerciseTitle, notes: null, supersetId: null, sets: [] };
      byTitle.set(row.exerciseTitle, exercise);
      exercises.push(exercise);
    }
    if (exercise.notes === null && row.exerciseNotes !== "") exercise.notes = row.exerciseNotes;
    if (exercise.supersetId === null && row.supersetId !== "") exercise.supersetId = row.supersetId;
    const set = {
      index: row.setIndex,
      type: row.setType === "" ? null : row.setType,
      weight: row.weight,
      weightKg: toKilogram(row.weight),
      reps: row.reps,
      distance: row.distance,
      distanceM: toMetres(row.distance),
      durationSec: row.durationSec,
      rpe: row.rpe,
    };
    // A source that hands over whole records (the live API) keeps them: a
    // field this importer does not model is still the user's data.
    if (row.raw !== undefined) set.raw = row.raw;
    exercise.sets.push(set);
  }
  const first = rows[0];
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
      units: {
        weight: rows.find((row) => row.weight !== null)?.weight.unit ?? null,
        distance: rows.find((row) => row.distance !== null)?.distance.unit ?? null,
      },
      exercises,
    },
  };
}
