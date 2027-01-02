// The Mundus Core side of the connector: what a `core.workout` write may
// contain, and the check that says so before the Engine has to.
//
// The shape is frozen in core/crates/domain/src/type/definitions/workout.json
// and the schema is closed (`additionalProperties: false`). Unlike the Hevy
// connector, which insists on at least one set per exercise, this validator
// follows the schema exactly: a Huawei Health summary carries no strength
// sets, so `exercises` is empty and `avgHeartRate` stays null — the schema
// allows both, and inventing sets would be worse than an empty list.

export const WORKOUT_TYPE_ID = "core.workout";
export const SOURCE = "huawei-health";
export const CONTENT_VERSION = 1;

export const WORKOUT_PROPS_KEYS = [
  "activity",
  "startedAt",
  "durationSec",
  "distanceM",
  "avgHeartRate",
  "calories",
  "exercises",
  "source",
  "sourceId",
  "deviceId",
];
export const EXERCISE_KEYS = ["name", "sets"];
export const SET_KEYS = ["weightKg", "reps"];

function isPlainObject(value) {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function describeKeys(value) {
  return Object.keys(value).sort().join(", ");
}

function sortedKeys(keys) {
  return [...keys].sort().join(", ");
}

/**
 * Every reason the Engine would refuse this draft, as readable lines. A bad
 * draft fails here with an entry label instead of as a `canonical_field`
 * pointer from the Core.
 */
export function validateWorkoutDraft(draft) {
  const problems = [];
  const where = `workout ${draft.objectId} (${draft.label ?? "no label"})`;
  if (typeof draft.objectId !== "string" || draft.objectId === "") {
    problems.push(`${where}: objectId is empty`);
  }
  if (typeof draft.title !== "string" || draft.title === "") {
    problems.push(`${where}: title is empty`);
  }
  const props = draft.props;
  if (!isPlainObject(props)) return [...problems, `${where}: props is not an object`];
  const wanted = sortedKeys(WORKOUT_PROPS_KEYS);
  if (describeKeys(props) !== wanted) {
    problems.push(`${where}: props keys are [${describeKeys(props)}], schema wants [${wanted}]`);
  }
  if (typeof props.activity !== "string" || props.activity === "") {
    problems.push(`${where}: activity must be a non-empty string`);
  }
  if (typeof props.startedAt !== "string" || Number.isNaN(Date.parse(props.startedAt))) {
    problems.push(
      `${where}: startedAt must be a timestamp, got ${JSON.stringify(props.startedAt)}`,
    );
  }
  if (!Number.isInteger(props.durationSec) || props.durationSec < 0) {
    problems.push(`${where}: durationSec must be an integer >= 0`);
  }
  if (props.distanceM !== null && !(typeof props.distanceM === "number" && props.distanceM >= 0)) {
    problems.push(`${where}: distanceM must be a number >= 0 or null`);
  }
  if (
    props.avgHeartRate !== null &&
    !(Number.isInteger(props.avgHeartRate) && props.avgHeartRate >= 0)
  ) {
    problems.push(`${where}: avgHeartRate must be an integer >= 0 or null`);
  }
  if (props.calories !== null && !(Number.isInteger(props.calories) && props.calories >= 0)) {
    problems.push(`${where}: calories must be an integer >= 0 or null`);
  }
  if (props.source !== SOURCE) problems.push(`${where}: source must be "${SOURCE}"`);
  if (props.sourceId !== draft.sourceId)
    problems.push(`${where}: sourceId must match the object id`);
  if (!Array.isArray(props.exercises)) {
    problems.push(`${where}: exercises must be an array`);
    return problems;
  }
  const exerciseKeys = sortedKeys(EXERCISE_KEYS);
  const setKeys = sortedKeys(SET_KEYS);
  for (const exercise of props.exercises) {
    if (!isPlainObject(exercise) || describeKeys(exercise) !== exerciseKeys) {
      problems.push(`${where}: an exercise must hold exactly [${exerciseKeys}]`);
      continue;
    }
    if (typeof exercise.name !== "string" || exercise.name === "") {
      problems.push(`${where}: an exercise name is empty`);
    }
    if (!Array.isArray(exercise.sets)) {
      problems.push(`${where}: exercise "${exercise.name}" sets must be an array`);
      continue;
    }
    for (const set of exercise.sets) {
      if (!isPlainObject(set) || describeKeys(set) !== setKeys) {
        problems.push(`${where}: a set must hold exactly [${setKeys}]`);
        continue;
      }
      if (set.weightKg !== null && !(typeof set.weightKg === "number" && set.weightKg >= 0)) {
        problems.push(`${where}: weightKg must be a number >= 0 or null`);
      }
      if (set.reps !== null && !(Number.isInteger(set.reps) && set.reps >= 0)) {
        problems.push(`${where}: reps must be an integer >= 0 or null`);
      }
    }
  }
  if (!isPlainObject(draft.content)) problems.push(`${where}: content must be a JSON object`);
  return problems;
}
