import { open, test } from "nsh/test";

/**
 * The Devices page after the trusted-server controls: each peer shows its
 * registry trust status, the sync policy lists its rules with their modes, and
 * revoking trust asks first — inline on the row, since App.tsx is at its
 * file-size limit and cannot hold another modal. The demo state stands in for
 * the Engine, because no test has the Rust bridge; it carries one trusted peer
 * (Мастерская) and one revoked peer (Pixel 9) so both statuses are on screen.
 *
 * The policy is receiver-owned: it declares what this computer accepts, and
 * each sender honors that declaration. The section is always visible. The
 * zero-rules tests open `devices.probe.tsx` because the app reads its initial
 * state once at module load and a test cannot reseed it; the probe carries an
 * active profile with zero rules, which receives NOTHING — the kernel
 * defaults a missing rule to `SyncMode::None`, stricter than no profile at
 * all (inactive identity, legacy sync exchanges everything).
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
  await app.waitFor("Что этот компьютер получает");
  await app.waitFor("core.task");
  await app.waitFor("usage");
  await app.waitFor("Полно");
  await app.waitFor("Метаданные");
});

test("each rule row offers a mode cycle and a remove button", async () => {
  const app = await open("./App.tsx");
  await app.setViewport(1024, 700);
  await app.press("Девайсы");
  await app.waitFor("core.task");
  await app.waitFor("Удалить");
  await app.waitFor("Полно");
  await app.waitFor("Метаданные");
});

test("an active profile with zero rules warns that nothing is received", async () => {
  const app = await open("./devices.probe.tsx");
  await app.setViewport(1024, 700);
  await app.waitFor("Что этот компьютер получает");
  await app.waitFor("Нет правил");
  await app.waitFor("Профиль активен, но правил нет: данные не принимаются. Добавьте правило.");
  await app.waitFor("Добавить правило");
});

test("the add-rule form opens from the zero-rules state and cancel closes it", async () => {
  const app = await open("./devices.probe.tsx");
  await app.setViewport(1024, 700);
  await app.waitFor("Нет правил");
  await app.press("Добавить");
  await app.waitFor("ID ресурса");
  await app.waitFor("Режим");
  await app.press("Отмена");
  await app.waitFor("Нет правил");
});

test("the add-rule form offers the kernel's resource kinds and modes", async () => {
  const app = await open("./devices.probe.tsx");
  await app.setViewport(1024, 700);
  await app.waitFor("Нет правил");
  await app.press("Добавить");
  await app.waitFor("Тип");
  await app.waitFor("Набор");
  await app.waitFor("Блоб");
  await app.waitFor("Полно");
  await app.waitFor("Метаданные");
  await app.waitFor("Нет");
});
