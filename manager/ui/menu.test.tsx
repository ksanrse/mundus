import { open, test } from "nsh/test";
import { platform } from "os";
import { drawsWindowMenu } from "./chrome";

/**
 * The burger is the window's menu where the platform gives the app no menu bar
 * of its own (MNDS-42). macOS has one in the system's bar (`manager/src/menu.rs`),
 * so the button there is a second door to commands the person already has — and
 * it stands over the traffic lights. Windows has no menu bar and needs it.
 *
 * The rule is checked for every desktop by name, so a macOS regression fails
 * wherever this suite runs, not only on a Mac.
 */
test("the window menu is drawn only where the platform has no menu bar of its own", () => {
  for (const host of ["darwin", "macos"]) {
    if (drawsWindowMenu(host)) {
      throw new Error(`${host} would draw the window menu over the traffic lights`);
    }
  }
  for (const host of ["win32", "windows", "linux"]) {
    if (!drawsWindowMenu(host)) {
      throw new Error(`${host} has no menu bar and lost the window's menu`);
    }
  }
});

/// The app follows that rule on the platform it is opened on.
test("the window draws the menu button the rule asks for", async () => {
  const app = await open("./App.tsx");
  await app.waitFor("Настройки");
  const drawn = app.accessibility("label:Меню") !== null;
  if (drawn !== drawsWindowMenu()) {
    throw new Error(
      `on ${platform()} the window menu button is ${drawn ? "drawn" : "missing"}, the rule says otherwise`,
    );
  }
});
