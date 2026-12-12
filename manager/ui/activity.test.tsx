import { open, test } from "nsh/test";
import { rangeFor } from "./pages/activity";
import { duration } from "./state";

/**
 * «Активность»: the period pills, the total, and the row that opens into the
 * stretches behind it. What is checked here is what the page draws from an
 * answer — the demo state stands in for the Engine, because no test has the
 * Rust bridge. The clipping, the idle split and the paging live in
 * `src/activity.rs`, where they are checked against spans and not against a
 * page.
 */

const DAY_MS = 86_400_000;

test("a period starts at local midnight and reaches back the days it names", async () => {
  const today = rangeFor("today");
  const start = new Date(today.fromMs);
  if (
    start.getHours() !== 0 ||
    start.getMinutes() !== 0 ||
    start.getSeconds() !== 0 ||
    start.getMilliseconds() !== 0
  ) {
    throw new Error(`«сегодня» does not start at local midnight: ${start.toString()}`);
  }
  if (today.toMs < today.fromMs) {
    throw new Error("«сегодня» ends before it starts");
  }
  // Six days back, and DST inside the range is why this is a round and not an
  // equality: the local calendar has a 23- or 25-hour day in it twice a year.
  const week = Math.round((today.fromMs - rangeFor("week").fromMs) / DAY_MS);
  if (week !== 6) {
    throw new Error(`«7 дней» reaches back ${week} days, not 6`);
  }
  const month = Math.round((today.fromMs - rangeFor("month").fromMs) / DAY_MS);
  if (month !== 29) {
    throw new Error(`«30 дней» reaches back ${month} days, not 29`);
  }
});

test("a duration reads in hours and minutes, and in seconds when there is nothing more", () => {
  if (duration(0) !== "0 с") throw new Error(duration(0));
  if (duration(45_000) !== "45 с") throw new Error(duration(45_000));
  if (duration(90_000) !== "1 мин") throw new Error(duration(90_000));
  if (duration(3_600_000) !== "1 ч") throw new Error(duration(3_600_000));
  if (duration(5_400_000) !== "1 ч 30 мин") throw new Error(duration(5_400_000));
});

test("the activity page draws its periods and the apps inside them", async () => {
  const app = await open("./App.tsx");
  await app.setViewport(1024, 700);
  await app.press("Активность");
  await app.waitFor("За период");
  await app.waitFor("Сегодня");
  await app.waitFor("7 дней");
  await app.waitFor("30 дней");
  await app.waitFor("Visual Studio Code");
  await app.waitFor("Приложения");
});

/** A press on a period is not a page that lost its answer: the numbers stay
 * until the next read replaces them. */
test("switching the period keeps the page on its numbers", async () => {
  const app = await open("./App.tsx");
  await app.setViewport(1024, 700);
  await app.press("Активность");
  await app.waitFor("7 дней");
  await app.press("7 дней");
  await app.waitFor("Visual Studio Code");
  if (app.shows("Активность не прочитана")) {
    throw new Error("a period press turned the page into an error");
  }
});

/** A row opens into the stretches behind its total: without a host the answer
 * never comes, and the page says it is reading instead of showing an empty
 * list as if the app had no time. */
test("an app opens into the stretches it was in front", async () => {
  const app = await open("./App.tsx");
  await app.setViewport(1024, 700);
  await app.press("Активность");
  await app.press("Visual Studio Code");
  await app.waitFor("Читаем интервалы…");
});
