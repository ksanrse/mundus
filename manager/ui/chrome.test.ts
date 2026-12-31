import { expect, test } from "nsh/test";
import { drawsCaptionButtons } from "@/chrome";

test("only macOS keeps the system's window buttons", () => {
  expect(drawsCaptionButtons("macos")).toBe(false);
  expect(drawsCaptionButtons("windows")).toBe(true);
  expect(drawsCaptionButtons("linux")).toBe(true);
});
