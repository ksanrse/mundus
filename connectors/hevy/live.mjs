// Optional: pull workouts from the Hevy API (`HEVY_API_KEY`) instead of a CSV
// export. Same output shape as the CSV reader, so grouping and validation stay
// in one place — this module only renames fields.
//
// Only an explicit command reaches the network. There is no schedule, no cache
// and no background collection: one run fetches, imports, exits.

export const HEVY_API_BASE = "https://api.hevyapp.com";
const PAGE_SIZE = 10;
const MAX_PAGES = 500;

function numberOrNull(value) {
  const parsed = Number(value);
  return value === null || value === undefined || value === "" || !Number.isFinite(parsed)
    ? null
    : parsed;
}

function textOrEmpty(value) {
  return value === null || value === undefined ? "" : String(value).trim();
}

function setRowOf({ workout, exercise, set, index, line }) {
  const metres = numberOrNull(set.distance_meters);
  const kilometres = numberOrNull(set.distance_km);
  const distance =
    metres !== null
      ? { value: metres, unit: "m" }
      : kilometres !== null
        ? { value: kilometres, unit: "km" }
        : null;
  const weight = numberOrNull(set.weight_kg);
  return {
    line,
    title: textOrEmpty(workout.title),
    startRaw: textOrEmpty(workout.start_time),
    endRaw: textOrEmpty(workout.end_time),
    description: textOrEmpty(workout.description),
    exerciseTitle: textOrEmpty(exercise.title),
    exerciseNotes: textOrEmpty(exercise.notes),
    supersetId:
      exercise.supersets_id === null || exercise.supersets_id === undefined
        ? ""
        : String(exercise.supersets_id),
    setIndex: numberOrNull(set.index) ?? index,
    setType: textOrEmpty(set.set_type),
    weight: weight === null ? null : { value: weight, unit: "kg" },
    reps: numberOrNull(set.reps),
    distance,
    durationSec: numberOrNull(set.duration_seconds),
    rpe: numberOrNull(set.rpe),
    raw: set,
  };
}

/** `{ rows, problems }` in the same shape `readSetRows` returns. */
export function setRowsFromWorkouts(workouts) {
  const rows = [];
  const problems = [];
  let line = 0;
  for (const workout of workouts) {
    if (textOrEmpty(workout.start_time) === "") {
      problems.push(`live workout ${textOrEmpty(workout.id) || "(no id)"}: no start_time`);
      continue;
    }
    for (const exercise of workout.exercises ?? []) {
      for (const [index, set] of (exercise.sets ?? []).entries()) {
        line += 1;
        rows.push(setRowOf({ workout, exercise, set, index: index + 1, line }));
      }
    }
  }
  return { rows, problems };
}

async function requestPage({ apiKey, page, fetchImpl, baseUrl }) {
  const url = `${baseUrl}/v1/workouts?page=${page}&pageSize=${PAGE_SIZE}`;
  const response = await fetchImpl(url, {
    redirect: "error",
    signal: AbortSignal.timeout(30000),
    headers: { "api-key": apiKey, accept: "application/json" },
  });
  if (!response.ok) {
    throw new Error(`Hevy API answered ${response.status} for ${url}`);
  }
  const payload = await response.json();
  if (!Array.isArray(payload?.workouts)) throw new Error("Hevy response is missing workouts");
  const workouts = payload.workouts;
  const pageCount = numberOrNull(payload?.page_count) ?? page;
  return { workouts, pageCount };
}

/**
 * Every workout on the account, one page at a time. The key stays in this
 * call: it is never returned, printed, or written to the report.
 */
export async function fetchHevySetRows({
  apiKey,
  fetchImpl = fetch,
  baseUrl = HEVY_API_BASE,
  maxPages = MAX_PAGES,
}) {
  if (typeof apiKey !== "string" || apiKey.trim() === "") {
    throw new Error("HEVY_API_KEY is not set; live import needs a Hevy API key");
  }
  const workouts = [];
  let page = 1;
  let pageCount = 1;
  do {
    if (page > maxPages) throw new Error(`Hevy API reported more than ${maxPages} pages; stopped`);
    const result = await requestPage({ apiKey: apiKey.trim(), page, fetchImpl, baseUrl });
    workouts.push(...result.workouts);
    pageCount = result.pageCount;
    page += 1;
  } while (page <= pageCount);
  return setRowsFromWorkouts(workouts);
}
