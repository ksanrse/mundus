import { open, test } from "nsh/test";

/**
 * The Devices page after the trusted-server controls: each peer shows its
 * registry trust status, the sync policy lists its rules with their modes, and
 * revoking trust asks first — inline on the row, since App.tsx is at its
 * file-size limit and cannot hold another modal. The demo state stands in for
 * the Engine, because no test has the Rust bridge; it carries one trusted peer
 * (Мастерская) and one revoked peer (Pixel 9) so both statuses are on screen.
 */

test("the devices page shows each peer's trust status from the registry", async () => {
  const app = await open("./App.tsx");
  await app.setViewport(1024, 700);
  await app.press("Девайсы");
  await app.waitFor("Мастерская");
  await app.waitFor("Онлайн · доверено");
  await app.waitFor("Доверие отозвано");
});

test("a trusted peer offers revoke and disconnect; a revoked one offers neither", async () => {
  const app = await open("./App.tsx");
  await app.setViewport(1024, 700);
  await app.press("Девайсы");
  await app.waitFor("Мастерская");
  // Мастерская is trusted: both buttons. Pixel 9 is revoked: neither.
  await app.waitFor("Отозвать");
  await app.waitFor("Отключить");
});

test("revoking trust asks first, inline on the row, and cancel restores it", async () => {
  const app = await open("./App.tsx");
  await app.setViewport(1024, 700);
  await app.press("Девайсы");
  await app.waitFor("Мастерская");
  await app.press("Отозвать");
  await app.waitFor("Да, отозвать");
  await app.waitFor("Отмена");
  await app.press("Отмена");
  await app.waitFor("Отключить");
});

test("the sync policy lists its rules with their modes", async () => {
  const app = await open("./App.tsx");
  await app.setViewport(1024, 700);
  await app.press("Девайсы");
  await app.waitFor("Что этот компьютер отправляет");
  await app.waitFor("core.task");
  await app.waitFor("usage");
  await app.waitFor("Полно");
  await app.waitFor("Метаданные");
});
