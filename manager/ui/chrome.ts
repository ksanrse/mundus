import { platform } from "os";

/**
 * Windows draws three caption buttons on the right of the titleband — the
 * host paints them (`manager/src/chrome.rs`) or, under `nsh run`, the surface
 * does. Either way that strip is not the app's: a page heading that claimed it
 * as a drag area would turn a press on those buttons into a titlebar press, and
 * the button would never click.
 */
export const CAPTION_BUTTON_SIZE = 24;
/** The air between the caption buttons and the window's edge. */
export const CAPTION_INSET = 16;

/** The draggable band above the page content. */
export const TITLEBAR_HEIGHT = 48;
/**
 * The sheet the page lies on: a gap to the window's edges, a radius of its own,
 * a hairline border — the shell's tone shows in the gap around it. Atlas's own
 * numbers, carried here so the Manager's window reads as the same app.
 */
export const CARD_GAP = 8;
export const CARD_RADIUS = 14;
/**
 * The page's rhythm inside the sheet: a gutter that keeps the column off the
 * sheet's edge, air above the first line, the step between sections, and the
 * gap between a section's heading and its card. Atlas's numbers.
 */
export const PAGE_GUTTER = 26;
/** Horizontal gutter for standalone windows without a sidebar, aligned to the macOS traffic lights (`controlsOffset.x`). */
export const STORE_GUTTER = 18;
export const PAGE_TOP = CAPTION_INSET + CAPTION_BUTTON_SIZE;
export const SECTION_GAP = 36;
export const LABEL_GAP = 8;
export const CARD_PADDING_X = 10;

/** The host, in NSH's words rather than the platform module's. */
export function hostOs(): string {
  const host = platform();
  if (host === "darwin" || host === "macos") return "macos";
  if (host === "win32" || host === "windows") return "windows";
  return host;
}

/**
 * Whether this platform's own caption buttons are hidden and the app draws
 * them (`titleBar().controls === "app"`): everywhere but macOS, whose traffic
 * lights stay the system's.
 */
export function drawsCaptionButtons(host: string = hostOs()): boolean {
  return host !== "macos";
}

/** Whether the window's caption buttons take the right end of the titleband. */
export function reservesCaptions(): boolean {
  return drawsCaptionButtons();
}

/**
 * The burger is the window's menu where the platform gives the app no menu bar
 * of its own. macOS has one in the system's bar (`manager/src/menu.rs`), and the
 * button there is a second door to commands the person already has — drawn over
 * the traffic lights. Atlas's burger follows the same rule.
 *
 * The host is a parameter so the rule holds for a platform the suite cannot
 * open; callers pass nothing and it reads the one it runs on.
 */
export function drawsWindowMenu(host: string = platform()): boolean {
  return !(host === "darwin" || host === "macos");
}

/** The width of the strip the caption buttons take, in points. */
export function captionStrip(): number {
  return reservesCaptions() ? CAPTION_BUTTON_SIZE * 3 + CAPTION_INSET : 0;
}

/** Where a caption button's square starts, centred on the titleband. */
export function captionButtonTop(): number {
  return (TITLEBAR_HEIGHT - CAPTION_BUTTON_SIZE) / 2;
}

/**
 * Where macOS puts the traffic lights: twenty points in and down from the
 * corner, the way Chrome and System Settings do it. `manager/src/main.rs` sets
 * the same point on the window, so the buttons land over the empty band the
 * sidebar keeps for them.
 */
export const MAC_LIGHTS_LEFT = 20;
export const MAC_LIGHTS_TOP = 18;

/** Top breathing room above a page's first card, shared with the sidebar so
 * the first sidebar row («Сервер») and the top card («Mundus Server») align. */
export const PAGE_BODY_TOP = 10;

/** Below the lights: aligns the first sidebar row with the page's top card. */
const MAC_LIGHTS_INSET = MAC_LIGHTS_TOP + 30 + PAGE_BODY_TOP;

/**
 * The page header's height. macOS puts the traffic lights a shade lower than
 * the band a Windows caption sits in, so the title needs a taller row to line
 * up with them; the window's own titlebar is not resized.
 */
export function headerHeight(): number {
  const host = platform();
  if (host === "darwin" || host === "macos") return MAC_LIGHTS_TOP + 30;
  return TITLEBAR_HEIGHT;
}

/**
 * The space above the sidebar's first row.
 *
 * macOS draws the traffic lights over that corner, so the first row starts
 * below the band they sit in. On Windows the corner holds nothing but the
 * caption buttons at the far right, so the sidebar begins where the page's
 * sheet begins — `CARD_GAP`, the same margin the sheet takes from the window's
 * edge — and the first row and the panel start on one line.
 */
export function sidebarTopInset(): number {
  const host = platform();
  if (host === "darwin" || host === "macos") return MAC_LIGHTS_INSET;
  if (host === "win32" || host === "windows") return CARD_GAP;
  return 16;
}
