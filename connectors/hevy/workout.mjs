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

export { EXPORT_COLUMNS, REQUIRED_COLUMNS, readSetRows, resolveUnits } from "./rows.mjs";

const IDENTITY_SEPARATOR = "\u0000";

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
        deviceId: null,
      },
      content: buildContent(ordered, { start, end }),
    });
  }
  return { drafts, problems };
}
