import type { IconName } from "@/nsh-ui";

/** How a platform reads on a page: the Engine reports Rust's
 * `std::env::consts::OS`, which is not a word for a person. */
export type PlatformLook = { label: string; icon: IconName };

const LOOKS: Record<string, PlatformLook> = {
  windows: { label: "Windows", icon: "windows" },
  macos: { label: "macOS", icon: "apple" },
  linux: { label: "Linux", icon: "linux" },
  android: { label: "Android", icon: "android" },
  ios: { label: "iOS", icon: "phone" },
};

/** A device paired before platforms were reported has none: it still gets a
 * glyph, and no name is made up for it. */
export function platformLook(platform: string): PlatformLook {
  return LOOKS[platform.toLowerCase()] ?? { label: "", icon: "monitor" };
}
