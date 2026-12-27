// The sportType codes of the Huawei Health export, mapped to the activity
// tokens Mundus Core stores and to the names the export's own UI uses.
//
// The codes are properties of the export format, not of any one parser: the
// same integers appear in every public description of the "motion path
// detail" JSON. A code this table does not know is not an error — the
// workout still imports as `other` and the raw code stays in the content,
// because an unknown sport is still the user's data.

/** `{ activity, name, known }` for one exported sportType code. */
export function sportTypeInfo(code) {
  const known = SPORT_TYPES.get(code);
  if (known !== undefined) return { ...known, known: true };
  return { activity: "other", name: "Other", known: false };
}

const SPORT_TYPES = new Map([
  [2, { activity: "hike", name: "Mountain hike" }],
  [3, { activity: "cycle", name: "Cycle" }],
  [4, { activity: "run", name: "Run" }],
  [5, { activity: "walk", name: "Walk" }],
  [101, { activity: "run", name: "Indoor run" }],
  [102, { activity: "swim", name: "Pool swim" }],
  [103, { activity: "cycle", name: "Indoor cycle" }],
  [104, { activity: "swim", name: "Open water swim" }],
  [111, { activity: "cross-trainer", name: "Cross trainer" }],
  [117, { activity: "other", name: "Other" }],
  [118, { activity: "run", name: "Cross-country run" }],
  [145, { activity: "crossfit", name: "Crossfit" }],
  [262, { activity: "swim", name: "Pool swim" }],
  [282, { activity: "hike", name: "Hike" }],
]);
