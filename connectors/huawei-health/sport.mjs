// The sportType codes of Huawei Health mapped to canonical Mundus Core
// activity tokens and display names. Unknown codes import as `other` with the
// raw code preserved in `content`.

/** `{ activity, name, known }` for one Huawei sportType code. */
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
  [113, { activity: "strength", name: "Strength" }],
  [116, { activity: "walk", name: "Indoor walk" }],
  [117, { activity: "other", name: "Other" }],
  [118, { activity: "run", name: "Cross-country run" }],
  [145, { activity: "crossfit", name: "Crossfit" }],
  [146, { activity: "hiit", name: "HIIT" }],
  [257, { activity: "walk", name: "Outdoor walk" }],
  [258, { activity: "run", name: "Outdoor run" }],
  [259, { activity: "cycle", name: "Outdoor cycle" }],
  [262, { activity: "swim", name: "Pool swim" }],
  [281, { activity: "walk", name: "Outdoor walk" }],
  [282, { activity: "hike", name: "Hike" }],
]);
