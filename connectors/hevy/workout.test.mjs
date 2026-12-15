// The pure layer: export text in, canonical drafts out, and the check that
// says whether the Engine would accept them. No RPC, no files.

import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import path from "node:path";
import test from "node:test";
import { EXERCISE_KEYS, SET_KEYS, WORKOUT_PROPS_KEYS, validateWorkoutDraft } from "./canonical.mjs";
import { readCsvRecords } from "./csv.mjs";
import { parseHevyInstant } from "./dates.mjs";
import { EXPORT_COLUMNS, buildWorkoutDrafts, readSetRows } from "./workout.mjs";

const root = path.resolve(import.meta.dirname, "../..");
const definition = JSON.parse(
  readFileSync(path.join(root, "core/crates/domain/src/type/definitions/workout.json"), "utf8"),
);
const HEADER = EXPORT_COLUMNS.join(",");

/** One export row, so a test states only what it is about. */
function row({
  title = "Push",
  start = "2024-03-15 07:32:00",
  end = "2024-03-15 08:00:00",
  description = "",
  exercise = "Bench",
  superset = "",
  notes = "",
  index = 1,
  type = "normal",
  weight = 80,
  reps = 5,
  distance = "",
  duration = "",
  rpe = "",
} = {}) {
  const cells = [title, start, end, description, exercise, superset, notes];
  cells.push(index, type, weight, reps, distance, duration, rpe);
  return cells.map((cell) => String(cell)).join(",");
}

function buildFrom(text) {
  const source = readSetRows(readCsvRecords(text));
  assert.deepEqual(source.problems, []);
  const built = buildWorkoutDrafts(source.rows);
  assert.deepEqual(built.problems, []);
  return built.drafts;
}

function draftsOf(...rows) {
  return buildFrom([HEADER, ...rows].join("\n"));
}

/** Everything about one run that cannot be read back is a problem, not a zero. */
function problemsOf(rows) {
  return buildWorkoutDrafts(readSetRows(readCsvRecords([HEADER, ...rows].join("\n"))).rows)
    .problems;
}

test("the writer's prop names are the registered schema's, not a guess", () => {
  const props = definition.schema.properties;
  assert.deepEqual([...WORKOUT_PROPS_KEYS].sort(), Object.keys(props).sort());
  assert.deepEqual([...definition.schema.required].sort(), [
    "activity",
    "durationSec",
    "source",
    "sourceId",
    "startedAt",
  ]);
  const exercise = props.exercises.items;
  assert.deepEqual([...EXERCISE_KEYS].sort(), Object.keys(exercise.properties).sort());
  assert.deepEqual([...exercise.required].sort(), ["name", "sets"]);
  assert.equal(exercise.additionalProperties, false);
  const set = exercise.properties.sets.items;
  assert.deepEqual([...SET_KEYS].sort(), Object.keys(set.properties).sort());
  assert.deepEqual([...set.required].sort(), ["reps", "weightKg"]);
  assert.equal(set.additionalProperties, false);
  assert.equal(definition.contentContract.mediaType, "application/json");
  assert.equal(definition.contentContract.shape, "object");
});

test("a quoted, multi-line, CRLF export reads as records", () => {
  const lines = [
    HEADER,
    '"Leg day","2024-03-15 07:32:00","2024-03-15 08:16:00","Note, with comma","Squat","",' +
      '"deeper\nthen pause",1,normal,100,5,,0,8',
    '"Leg day","2024-03-15 07:32:00","2024-03-15 08:16:00","x","Squat","","",2,warmup,60,5,,,6',
  ];
  const text = `\ufeff${lines.join("\r\n").replace('"deeper\nthen pause"', '"deeper\r\nthen pause"')}`;
  const { headers, records } = readCsvRecords(text);
  assert.equal(headers.length, EXPORT_COLUMNS.length);
  assert.equal(records.length, 2);
  assert.equal(records[0].fields.description, "Note, with comma");
  assert.equal(records[0].fields.exercise_notes, "deeper\r\nthen pause");
  assert.equal(records[1].fields.set_type, "warmup");
});

test("a header row that repeats a column, or is absent, is refused", () => {
  assert.throws(() => readCsvRecords("title,title\n1,2\n"), /repeats column "title"/);
  assert.throws(() => readCsvRecords(""), /no header row/);
});

test("Hevy timestamps parse to UTC instants and impossible days do not", () => {
  assert.equal(parseHevyInstant("2024-03-15T07:32:00Z").iso, "2024-03-15T07:32:00.000Z");
  assert.equal(parseHevyInstant("2024-03-15 07:32:00").iso, "2024-03-15T07:32:00.000Z");
  assert.equal(parseHevyInstant("2024-03-15 07:32:00.250").iso, "2024-03-15T07:32:00.250Z");
  assert.equal(parseHevyInstant("2024-03-15T10:32:00+03:00").iso, "2024-03-15T07:32:00.000Z");
  assert.equal(parseHevyInstant("15 Mar 2024, 07:32").iso, "2024-03-15T07:32:00.000Z");
  assert.equal(parseHevyInstant("31 Apr 2024, 07:32:00"), null);
  assert.equal(parseHevyInstant("2024-03-15T07:32:00+25:00"), null);
  assert.equal(parseHevyInstant("2024-03-15").iso, "2024-03-15T00:00:00.000Z");
  assert.equal(parseHevyInstant("2024-02-31 07:00:00"), null);
  assert.equal(parseHevyInstant("15/03/2024"), null);
  assert.equal(parseHevyInstant(""), null);
});

test("rows of one workout become one object, sets ordered and detail preserved", () => {
  const [draft] = draftsOf(
    row({ end: "2024-03-15 08:16:00", description: "heavy", exercise: "Bench Press" }),
    row({ end: "2024-03-15 08:16:00", description: "heavy", exercise: "Row" }),
  );
  assert.equal(draft.title, "Push");
  assert.equal(draft.props.activity, "strength");
  assert.equal(draft.props.startedAt, "2024-03-15T07:32:00.000Z");
  assert.equal(draft.props.durationSec, 44 * 60);
  assert.equal(draft.props.distanceM, null);
  assert.equal(draft.props.avgHeartRate, null);
  assert.equal(draft.props.calories, null);
  assert.equal(draft.props.source, "hevy");
  assert.match(draft.props.sourceId, /^hevy:[0-9a-f]{32}$/);
  assert.equal(draft.objectId, `hevy-workout-${draft.props.sourceId.slice("hevy:".length)}`);
  assert.deepEqual(draft.props.exercises, [
    { name: "Bench Press", sets: [{ weightKg: 80, reps: 5 }] },
    { name: "Row", sets: [{ weightKg: 80, reps: 5 }] },
  ]);
  const hevy = draft.content.hevy;
  assert.equal(hevy.version, 1);
  assert.equal(hevy.workout.description, "heavy");
  assert.equal(hevy.workout.startTime, "2024-03-15 07:32:00");
  assert.deepEqual(hevy.units, { weight: "kg", distance: null });
  assert.deepEqual(validateWorkoutDraft(draft), []);
});

test("a set keeps its type, RPE and duration in the content, ordered by index", () => {
  const [draft] = draftsOf(
    row({ index: 2, duration: 90, rpe: 8, superset: 7, notes: "elbows tucked" }),
    row({ index: 1, type: "warmup", weight: 40, reps: 10, duration: 60, rpe: 6 }),
  );
  const [exercise] = draft.content.hevy.exercises;
  assert.deepEqual(
    exercise.sets.map((set) => [set.index, set.type, set.durationSec, set.rpe]),
    [
      [1, "warmup", 60, 6],
      [2, "normal", 90, 8],
    ],
  );
  assert.equal(exercise.notes, "elbows tucked");
  assert.equal(exercise.supersetId, "7");
  assert.deepEqual(
    draft.props.exercises[0].sets.map((set) => set.weightKg),
    [40, 80],
  );
});

test("an untitled workout gets a date title; a broken end_time is refused", () => {
  const [draft] = draftsOf(row({ title: "" }));
  assert.equal(draft.title, "Hevy 2024-03-15");
  assert.match(problemsOf([row({ end: "yesterday" })])[0], /end_time is not a timestamp/);
});

test("pounds and miles are converted, and the original unit is kept", () => {
  const imperial = HEADER.replace("weight_kg", "weight_lbs").replace(
    "distance_km",
    "distance_miles",
  );
  const [draft] = buildFrom(
    [
      imperial,
      row({ title: "Run", exercise: "Treadmill", weight: 0, reps: 0, distance: 1.5 }),
      row({ title: "Run", exercise: "Bench", weight: 225 }),
    ].join("\n"),
  );
  assert.deepEqual(draft.props.exercises[0].sets, [{ weightKg: 0, reps: 0 }]);
  assert.deepEqual(draft.props.exercises[1].sets, [{ weightKg: 102.058, reps: 5 }]);
  assert.equal(draft.props.distanceM, 2414.02);
  assert.deepEqual(draft.content.hevy.units, { weight: "lb", distance: "mi" });
  assert.deepEqual(draft.content.hevy.exercises[1].sets[0].weight, { value: 225, unit: "lb" });
});

test("the id follows the workout identity, not its set values", () => {
  const [first] = draftsOf(row({ weight: 80 }));
  const [second] = draftsOf(row({ weight: 82.5 }));
  assert.equal(first.objectId, second.objectId);
  assert.notEqual(
    first.props.exercises[0].sets[0].weightKg,
    second.props.exercises[0].sets[0].weightKg,
  );
});

test("only a shared title and start time could ever merge two workouts", () => {
  assert.equal(draftsOf(row({ title: "Push" }), row({ title: "Pull" })).length, 2);
  const problems = problemsOf([row(), row({ end: "2024-03-15 08:05:00" })]);
  assert.match(problems[0], /carries more than one end_time/);
});

test("a value that cannot be read stops the row instead of becoming a zero", () => {
  const source = readSetRows(readCsvRecords([HEADER, row({ weight: "n/a" })].join("\n")));
  assert.equal(source.rows.length, 0);
  assert.match(source.problems[0], /weight_kg "n\/a" is not a number/);
});

test("a missing identity column, or both units at once, is refused", () => {
  assert.throws(
    () => readSetRows(readCsvRecords("title,start_time\nA,B\n")),
    /missing required column/,
  );
  const both = `${HEADER.replace("weight_kg", "weight_kg,weight_lbs")}\n${row()},1`;
  assert.throws(() => readSetRows(readCsvRecords(both)), /both weight_kg and weight_lbs/);
});

test("validation catches a prop the frozen schema would reject", () => {
  const [draft] = draftsOf(row());
  const withNotes = { ...draft, props: { ...draft.props, notes: "mine" } };
  assert.match(validateWorkoutDraft(withNotes).join("\n"), /props keys are \[/);
  const sets = (value) => ({ ...draft, props: { ...draft.props, exercises: value } });
  assert.match(
    validateWorkoutDraft(sets([{ name: "Bench", sets: [{ weightKg: 80, reps: 5, rpe: 8 }] }])).join(
      "\n",
    ),
    /a set must hold exactly/,
  );
  assert.match(validateWorkoutDraft(sets([{ name: "Bench", sets: [] }])).join("\n"), /has no sets/);
  assert.match(
    validateWorkoutDraft(sets([{ name: "", sets: [{ weightKg: 80, reps: 5 }] }])).join("\n"),
    /name is empty/,
  );
});
