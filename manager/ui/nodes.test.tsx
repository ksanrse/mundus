import { open, test } from "nsh/test";

/**
 * The «Узлы» sections headless, against the probe that simulates the bridge:
 * the demo state carries two paired remotes, the probe answers the ask in
 * flight the way the bridge lands it. No test has the Rust bridge; the probe
 * stands in for the dispatch, which is exactly the dependency the PR
 * documents.
 */

test("the sections ask about each paired remote in turn, one relayed ask at a time", async () => {
  const app = await open("./nodes.probe.tsx");
  await app.setViewport(1024, 700);
  await app.waitFor("text:probe-cmd: node.status desktop");
  await app.press("probe-ok");
  await app.waitFor("text:probe-cmd: node.peers desktop");
  await app.press("probe-ok");
  await app.waitFor("text:probe-cmd: node.status phone");
});

test("a peer card shows the relayed status, the reachability and the remote's own list", async () => {
  const app = await open("./nodes.probe.tsx");
  await app.setViewport(1024, 700);
  await app.waitFor("text:probe-cmd: node.status desktop");
  await app.press("probe-ok");
  await app.waitFor("Мастерская · работает · видит узлов: 1");
  await app.waitFor("Отвечает на команды управления");
  await app.waitFor("text:probe-cmd: node.peers desktop");
  await app.press("probe-ok");
  await app.waitFor("Видит: Pixel 9");
});

test("an offline peer shows the interpret() message, never a stack", async () => {
  const app = await open("./nodes.probe.tsx");
  await app.setViewport(1024, 700);
  await app.waitFor("text:probe-cmd: node.status desktop");
  await app.press("probe-error");
  await app.waitFor("the node is offline");
});

test("the local node not running shows the honest empty state", async () => {
  const app = await open("./nodes.probe.tsx");
  await app.setViewport(1024, 700);
  await app.waitFor("text:probe-cmd: node.status desktop");
  await app.press("probe-localdown");
  await app.waitFor(
    "Статусы и диагностика связанных узлов появятся, когда узел на этом компьютере запустится.",
  );
});

test("diagnostics answer with their own fields as rows, per selected node", async () => {
  const app = await open("./nodes.probe.tsx");
  await app.setViewport(1024, 700);
  for (const command of [
    "node.status desktop",
    "node.peers desktop",
    "node.status phone",
    "node.peers phone",
    "node.policy.get desktop",
  ]) {
    await app.waitFor(`text:probe-cmd: ${command}`);
    await app.press("probe-ok");
  }
  await app.waitFor("text:probe-cmd: node.diag.summary desktop");
  await app.press("probe-ok");
  await app.waitFor("usage_ms");
  await app.waitFor("text:probe-cmd: node.diag.storage desktop");
  await app.press("probe-ok");
  await app.waitFor("total_bytes");
});

test("pressing a peer row selects that node for the target sections", async () => {
  const app = await open("./nodes.probe.tsx");
  await app.setViewport(1024, 700);
  await app.waitFor("text:probe-cmd: node.status desktop");
  await app.press("Pixel 9");
  await app.waitFor("Диагностика · Pixel 9");
  await app.waitFor("Устройства · Pixel 9");
  await app.waitFor("Политика · Pixel 9");
});

test("pause dispatches node.sync.pause, shows the ack and re-reads the status", async () => {
  const app = await open("./nodes.probe.tsx");
  await app.setViewport(1024, 700);
  await app.waitFor("text:probe-cmd: node.status desktop");
  await app.press("probe-ok");
  await app.press("Пауза >> nth=0");
  await app.press("probe-ok");
  await app.waitFor("text:probe-cmd: node.sync.pause desktop");
  await app.press("probe-ok");
  await app.waitFor("Пауза включена · канал управления остаётся живым");
  await app.waitFor("text:probe-cmd: node.status desktop");
});

test("a paused node offers resume, which dispatches node.sync.resume", async () => {
  const app = await open("./nodes.probe.tsx");
  await app.setViewport(1024, 700);
  await app.press("probe-paused");
  await app.waitFor("text:probe-cmd: node.status desktop");
  await app.press("probe-ok");
  await app.waitFor("Продолжить");
  await app.press("Продолжить");
  await app.press("probe-ok");
  await app.waitFor("text:probe-cmd: node.sync.resume desktop");
  await app.press("probe-ok");
  await app.waitFor("Синхронизация продолжена");
});

test("policy save warns about all connections, confirms, and sends the revision", async () => {
  const app = await open("./nodes.probe.tsx");
  await app.setViewport(1024, 700);
  for (const command of [
    "node.status desktop",
    "node.peers desktop",
    "node.status phone",
    "node.peers phone",
    "node.policy.get desktop",
  ]) {
    await app.waitFor(`text:probe-cmd: ${command}`);
    await app.press("probe-ok");
  }
  await app.waitFor("core.task");
  await app.press("Полно");
  await app.press("Сохранить");
  await app.waitFor("Подтвердите сохранение");
  await app.waitFor(
    "Затронет ВСЕ связи узла: профиль общий для его синхронизации с каждым пиром. Подтвердите сохранение.",
  );
  await app.press("Да, сохранить");
  await app.press("probe-ok");
  await app.waitFor("text:probe-cmd: node.policy.set desktop rev=3 rules=1 mode=metadata");
  await app.press("probe-ok");
  await app.waitFor("Политика сохранена");
  await app.waitFor("text:probe-cmd: node.policy.get desktop");
});

test("device disable asks first, then dispatches node.device.disable with the device id", async () => {
  const app = await open("./nodes.probe.tsx");
  await app.setViewport(1024, 700);
  await app.waitFor("text:probe-cmd: node.status desktop");
  await app.press("probe-ok");
  await app.waitFor("text:probe-cmd: node.peers desktop");
  await app.press("probe-ok");
  await app.press("Отключить");
  await app.waitFor("Отключить? Устройство потеряет доступ при переподключении.");
  await app.press("Да, отключить");
  await app.press("probe-ok");
  await app.waitFor("text:probe-cmd: node.device.disable desktop phone");
  await app.press("probe-ok");
  await app.waitFor("Устройство отключено · доступ потерян при переподключении");
  await app.waitFor("text:probe-cmd: node.peers desktop");
});

test("revoke refusal shows the target's own words", async () => {
  const app = await open("./nodes.probe.tsx");
  await app.setViewport(1024, 700);
  await app.waitFor("text:probe-cmd: node.status desktop");
  await app.press("probe-ok");
  await app.waitFor("text:probe-cmd: node.peers desktop");
  await app.press("probe-ok");
  await app.press("Отозвать");
  await app.press("probe-ok");
  await app.waitFor("text:probe-cmd: node.revoke desktop phone");
  await app.press("probe-error");
  await app.waitFor("the node is offline");
});

test("the devices page carries the nodes sections with their controls", async () => {
  const app = await open("./App.tsx");
  await app.setViewport(1024, 700);
  await app.press("Девайсы");
  await app.waitFor("Узел этого компьютера");
  await app.waitFor("Контрольный API узла");
  await app.waitFor("Связанные узлы");
  await app.waitFor("Опрашиваем узел…");
  await app.waitFor("Пауза");
  await app.waitFor("Устройства · Мастерская");
  await app.waitFor("Политика · Мастерская");
  await app.waitFor("Диагностика · Мастерская");
});
