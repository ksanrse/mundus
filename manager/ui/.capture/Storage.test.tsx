import { open, test } from "nsh/test";

// A screenshot needs a real platform drawing the app, so this runs with
// `--target windows`; the probe parks that window far off-screen itself.

test("storage page", async () => {
  const app = await open("./storage.probe.tsx");
  await app.setViewport(1024, 1150);
  await app.waitFor("Хранилище");
  await app.screenshot("storage.png");
  // The pointer over the ring names the first slice in the hole, dims the rest.
  await app.drag("id:storage-ring", { x: 0, y: -95 });
  await app.screenshot("storage-hover.png");
  // A row under the pointer trades its size for the clean button.
  await app.hover("Пакеты");
  await app.screenshot("storage-row-hover.png");
  // Same for a backup: the restore button replaces the size.
  await app.hover("3.9 МБ");
  await app.screenshot("storage-backup-hover.png");
});
