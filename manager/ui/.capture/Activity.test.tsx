import { open, test } from "nsh/test";

// A screenshot needs a real platform drawing the app, so this runs with
// `--target windows`; the probe parks that window far off-screen itself.

test("activity page: week bars", async () => {
  const app = await open("./activity.probe.tsx");
  await app.setViewport(1024, 900);
  await app.waitFor("Неделя");
  await app.waitFor("По дням");
  await app.screenshot("activity-week.png");
  // The pointer over a bar stacks it by app and dims the rest.
  await app.drag("id:activity-chart", { x: -60, y: 0 });
  await app.screenshot("activity-week-hover.png");
  await app.drag("id:activity-chart", { x: 80, y: 0 });
  await app.screenshot("activity-week-hover2.png");
});

test("activity page: month bars", async () => {
  const app = await open("./activity.probe.tsx");
  await app.setViewport(1024, 900);
  await app.waitFor("Неделя");
  await app.press("period-month");
  await app.waitFor("По дням");
  await app.screenshot("activity-month.png");
});

test("activity page: year bars", async () => {
  const app = await open("./activity.probe.tsx");
  await app.setViewport(1024, 900);
  await app.waitFor("Неделя");
  await app.press("period-year");
  await app.waitFor("По месяцам");
  await app.screenshot("activity-year.png");
});

test("activity page: all-time mountain", async () => {
  const app = await open("./activity.probe.tsx");
  await app.setViewport(1024, 900);
  await app.waitFor("Неделя");
  await app.press("period-all");
  await app.waitFor("По месяцам");
  await app.screenshot("activity-all.png");
});
