// One export entry is one workout: Huawei Health already keeps one record per
// activity, so this module owns only the canonical shape each entry produces
// and the identity the object id is derived from.
//
// `props` must satisfy core.workout exactly as registered in
// core/crates/domain/src/type/definitions/workout.json: the schema is closed
// (`additionalProperties: false`). A summary entry carries no strength sets,
// so `exercises` is empty and `avgHeartRate` is null — the per-point heart
// rate lives in the track data, which this connector preserves but does not
// model. Everything else the export said goes into `contentJson`.

import { createHash } from "node:crypto";
import { SOURCE } from "./canonical.mjs";
import { buildContent } from "./content.mjs";
import { sportTypeInfo } from "./sport.mjs";

const IDENTITY_SEPARATOR = "\u0000";

/** Stable across exports: the same activity keeps its id when its values change. */
function digestOf(identity) {
  return createHash("sha256").update(identity, "utf8").digest("hex").slice(0, 32);
}

function identityOf(row) {
  // The start instant plus the sport code: neither changes when the export
  // re-reports distance or calories, and two activities rarely share both.
  return `${row.startTimeMs}${IDENTITY_SEPARATOR}${row.sportType}`;
}

/**
 * One JSON object per export row. A row whose identity another row already
 * claimed is refused rather than merged: two entries for the same start and
 * sport would silently overwrite each other on import.
 */
export function buildWorkoutDrafts(rows) {
  const problems = [];
  const claimed = new Map();
  const drafts = [];
  for (const row of rows) {
    const identity = identityOf(row);
    if (claimed.has(identity)) {
      problems.push(
        `${row.label}: duplicates ${claimed.get(identity)} (same startTime and sportType)`,
      );
      continue;
    }
    claimed.set(identity, row.label);
    const sport = sportTypeInfo(row.sportType);
    const digest = digestOf(identity);
    drafts.push({
      label: row.label,
      objectId: `huawei-health-workout-${digest}`,
      sourceId: `${SOURCE}:${digest}`,
      title: `${sport.name} ${row.startedAt.slice(0, 10)}`,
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
        sourceId: `${SOURCE}:${digest}`,
        deviceId: null,
      },
      content: buildContent(row, sport),
    });
  }
  return { drafts, problems };
}
