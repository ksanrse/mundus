import { open, test } from "nsh/test";

/**
 * The «Узлы» sections headless, against the probe that simulates the bridge:
 * the demo state carries two paired remotes, the probe answers the ask in
 * flight the way the bridge lands it. No test has the Rust bridge, and the
 * management commands node.peers / node.diag.* are dispatched only from
 * PR #370 (in flight at this base) — the probe stands in for that dispatch
 * too, which is exactly the dependency the PR documents.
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

test("pressing a peer row selects that node for diagnostics", async () => {
  const app = await open("./nodes.probe.tsx");
  await app.setViewport(1024, 700);
  await app.waitFor("text:probe-cmd: node.status desktop");
  await app.press("Pixel 9");
  await app.waitFor("Диагностика · Pixel 9");
});

test("the devices page carries the nodes sections with their loading states", async () => {
  const app = await open("./App.tsx");
  await app.setViewport(1024, 700);
  await app.press("Девайсы");
  await app.waitFor("Узел этого компьютера");
  await app.waitFor("Контрольный API узла");
  await app.waitFor("Связанные узлы");
  await app.waitFor("Опрашиваем узел…");
});
