// The pure layer: export text in, canonical drafts out, and the check that
// says whether the Engine would accept them. No RPC, no files.

import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import path from "node:path";
import test from "node:test";
import { EXERCISE_KEYS, SET_KEYS, WORKOUT_PROPS_KEYS, validateWorkoutDraft } from "./canonical.mjs";
import { readExport, repairPartTimeMap } from "./export.mjs";
import { buildWorkoutDrafts } from "./workout.mjs";

const root = path.resolve(import.meta.dirname, "../..");
const definition = JSON.parse(
  readFileSync(path.join(root, "core/crates/domain/src/type/definitions/workout.json"), "utf8"),
);

const START = Date.UTC(2024, 2, 15, 7, 32, 0); // 2024-03-15T07:32:00.000Z

/** One flat-format export entry, so a test states only what it is about. */
function entry(overrides = {}) {
  return {
    sportType: 4,
    startTime: START,
    totalTime: 44 * 60 * 1000,
    timeZone: "+0300",
    totalDistance: 7000,
    totalCalories: 350000,
    ...overrides,
  };
}

function draftsOf(...entries) {
  const source = readExport(JSON.stringify(entries));
  assert.deepEqual(source.problems, []);
  const built = buildWorkoutDrafts(source.rows);
  assert.deepEqual(built.problems, []);
  return built.drafts;
}

function problemsOf(...entries) {
  return buildWorkoutDrafts(readExport(JSON.stringify(entries)).rows).problems;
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
  // An empty exercises list is schema-legal — a summary carries no sets.
  assert.equal(props.exercises.minItems, undefined);
  assert.equal(definition.contentContract.mediaType, "application/json");
  assert.equal(definition.contentContract.shape, "object");
});

test("a flat export reads as one row per entry, summary fields converted", () => {
  const { rows, problems } = readExport(JSON.stringify([entry()]));
  assert.deepEqual(problems, []);
  assert.equal(rows.length, 1);
  const [row] = rows;
  assert.equal(row.sportType, 4);
  assert.equal(row.startedAt, "2024-03-15T07:32:00.000Z");
  assert.equal(row.durationSec, 44 * 60);
  assert.equal(row.distanceM, 7000);
  assert.equal(row.calories, 350);
  assert.equal(row.timeZone, "+0300");
  assert.equal(row.label, "entry 1");
});

test("the day-grouped and the current summaryData shapes read the same", () => {
  const summary = { totalDistance: 7000, totalCalories: 350000 };
  const grouped = readExport(JSON.stringify([{ recordDay: 20240315, motionPathData: [entry()] }]));
  assert.deepEqual(grouped.problems, []);
  assert.equal(grouped.rows[0].label, "entry 1 activity 1");
  assert.equal(grouped.rows[0].recordDay, 20240315);

  const current = readExport(
    JSON.stringify([
      {
        sportType: 4,
        startTime: START,
        timeZone: "+0300",
        detailData: "TRACK",
        summaryData: JSON.stringify({ sportType: 4, totalTime: 44 * 60 * 1000, ...summary }),
      },
    ]),
  );
  assert.deepEqual(current.problems, []);
  assert.equal(current.rows[0].durationSec, 44 * 60);
  assert.equal(current.rows[0].distanceM, 7000);
  assert.equal(current.rows[0].calories, 350);

  const attribute = readExport(
    JSON.stringify([
      {
        ...entry({ totalDistance: undefined, totalCalories: undefined }),
        attribute:
          "HW_EXT_TRACK_DETAIL@isTRACK&&HW_EXT_TRACK_SIMPLIFY@is" + JSON.stringify(summary),
      },
    ]),
  );
  assert.deepEqual(attribute.problems, []);
  assert.equal(attribute.rows[0].distanceM, 7000);
  assert.equal(attribute.rows[0].calories, 350);
});

test("the partTimeMap quirk is repaired, and only that value", () => {
  const broken =
    '[{"sportType":4,"startTime":' +
    START +
    ',"totalTime":60000,' +
    '"partTimeMap":{1710466320000:{hr:120},1710466321000:{hr:121}},"totalDistance":100}]';
  assert.throws(() => JSON.parse(broken));
  const { rows, problems } = readExport(broken);
  assert.deepEqual(problems, []);
  assert.equal(rows.length, 1);
  assert.equal(rows[0].raw.partTimeMap, null);
  assert.equal(rows[0].raw.totalDistance, 100);
  // Nested values and quoted braces inside the map cannot confuse the scan.
  const nested = '{"partTimeMap":{"a":{"b":"}"}},"x":1}';
  assert.equal(repairPartTimeMap(nested), '{"partTimeMap":null,"x":1}');
});

test("a root that is not an array, or unparseable even after repair, is refused", () => {
  assert.throws(() => readExport('{"a":1}'), /not an array/);
  assert.throws(() => readExport("not json at all"), /not readable JSON/);
});

test("an entry that cannot be read stops with a problem, not a zero", () => {
  const cases = [
    [entry({ startTime: undefined }), /startTime .* is not a number/],
    [entry({ startTime: 1710466320 }), /not a plausible epoch milliseconds/],
    [entry({ sportType: "run" }), /sportType .* is not an integer/],
    [entry({ totalTime: undefined }), /totalTime is missing/],
    [entry({ totalDistance: -5 }), /totalDistance -5 is not a number >= 0/],
    [entry({ totalCalories: "350" }), /totalCalories .* is not a number >= 0/],
    [{ sportType: 4 }, /startTime/],
  ];
  for (const [broken, pattern] of cases) {
    const { rows, problems } = readExport(JSON.stringify([broken]));
    assert.equal(rows.length, 0);
    assert.match(problems[0], pattern);
  }
});

test("one entry becomes one core.workout draft with the summary mapped", () => {
  const [draft] = draftsOf(entry());
  assert.equal(draft.title, "Run 2024-03-15");
  assert.equal(draft.props.activity, "run");
  assert.equal(draft.props.startedAt, "2024-03-15T07:32:00.000Z");
  assert.equal(draft.props.durationSec, 44 * 60);
  assert.equal(draft.props.distanceM, 7000);
  assert.equal(draft.props.avgHeartRate, null);
  assert.equal(draft.props.calories, 350);
  assert.deepEqual(draft.props.exercises, []);
  assert.equal(draft.props.source, "huawei-health");
  assert.match(draft.props.sourceId, /^huawei-health:[0-9a-f]{32}$/);
  assert.equal(
    draft.objectId,
    `huawei-health-workout-${draft.props.sourceId.slice("huawei-health:".length)}`,
  );
  const content = draft.content.huaweiHealth;
  assert.equal(content.version, 1);
  assert.deepEqual(content.sport, { code: 4, name: "Run", activity: "run", known: true });
  assert.equal(content.workout.timeZone, "+0300");
  assert.equal(content.workout.durationMs, 44 * 60 * 1000);
  assert.equal(content.workout.totalCalories, 350000);
  assert.deepEqual(content.raw, entry());
  assert.deepEqual(validateWorkoutDraft(draft), []);
});

test("an unknown sport code still imports as other, with the code kept", () => {
  const [draft] = draftsOf(entry({ sportType: 999 }));
  assert.equal(draft.props.activity, "other");
  assert.equal(draft.title, "Other 2024-03-15");
  assert.deepEqual(draft.content.huaweiHealth.sport, {
    code: 999,
    name: "Other",
    activity: "other",
    known: false,
  });
});

test("the id follows the activity identity, not its measured values", () => {
  const [first] = draftsOf(entry());
  const [second] = draftsOf(entry({ totalDistance: 8000, totalCalories: 400000 }));
  assert.equal(first.objectId, second.objectId);
  assert.notEqual(first.props.distanceM, second.props.distanceM);
  const [otherSport] = draftsOf(entry({ sportType: 5 }));
  assert.notEqual(first.objectId, otherSport.objectId);
});

test("two entries claiming one identity are refused, not merged", () => {
  const problems = problemsOf(entry(), entry({ totalDistance: 1 }));
  assert.equal(problems.length, 1);
  assert.match(problems[0], /duplicates entry 1/);
});

test("validation catches a prop the frozen schema would reject", () => {
  const [draft] = draftsOf(entry());
  const withNotes = { ...draft, props: { ...draft.props, notes: "mine" } };
  assert.match(validateWorkoutDraft(withNotes).join("\n"), /props keys are \[/);
  const badCalories = { ...draft, props: { ...draft.props, calories: 350.5 } };
  assert.match(validateWorkoutDraft(badCalories).join("\n"), /calories must be an integer/);
  const badSource = { ...draft, props: { ...draft.props, source: "hevy" } };
  assert.match(validateWorkoutDraft(badSource).join("\n"), /source must be/);
  const sets = (value) => ({ ...draft, props: { ...draft.props, exercises: value } });
  assert.match(
    validateWorkoutDraft(
      sets([{ name: "Run", sets: [{ weightKg: null, reps: null, rpe: 8 }] }]),
    ).join("\n"),
    /a set must hold exactly/,
  );
});
