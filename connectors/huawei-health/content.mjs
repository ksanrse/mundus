// What a Huawei Health export entry said, kept whole. `props` is closed by the
// registered schema, so everything the export carries beyond the few measured
// fields — the raw summary object, the original entry with its track data, the
// time zone and the day grouping — lands here, under one `huaweiHealth`
// namespace of the free-form content object. Nothing the export said is
// dropped; the track data itself is not modeled, only preserved.

import { CONTENT_VERSION } from "./canonical.mjs";

/** `{ huaweiHealth: { ... } }` for one export row. */
export function buildContent(row, sport) {
  return {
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
  };
}
