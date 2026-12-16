import { open, test } from "nsh/test";
test("nsh exports LayoutAnimation (from nsh/animated)", async () => {
  const app = await open("./Mod.probe.tsx");
  await app.waitFor("object");
});
