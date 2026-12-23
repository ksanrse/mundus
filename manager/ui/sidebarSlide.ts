import { signal } from "nsh";
import { settingsMetrics } from "./nsh-ui";

/**
 * The sidebar's drawn width, walked over the couple of hundred milliseconds the
 * store takes to replace it — Atlas's own motion, `chrome.tsx`'s
 * `SIDEBAR_HIDE_MS` and `SIDEBAR_OPEN_MS` on cubic-bezier(0, 0, 0.58, 1).
 *
 * A CSS transition cannot do this: nsh animates paint — opacity, colours,
 * transforms, filters, clips — and a width is a frame, which the layout engine
 * owns. So the width is a signal here and a display-frame callback steps it,
 * once per frame the screen draws, which is what keeps it smooth on a 165 Hz
 * panel. A window that draws nothing calls back nothing, so a watchdog lands
 * the column at its end after the tween's own time — the animation must never
 * leave it halfway.
 */
export const sidebarWidth = signal<number>(settingsMetrics.sidebarWidth);

/** Hiding runs slower than showing, as Atlas's does. */
const HIDE_MS = 150;
const OPEN_MS = 100;
/** How long past its own time a tween is allowed to wait for a frame. */
const WATCHDOG_MS = 60;

/** Cubic-bezier(0, 0, 0.58, 1), solved for the curve's own time the way
 * Atlas's `easeOut` does — the easing the bar's toggle has always worn. */
function easeOut(t: number): number {
  const x2 = 0.58;
  let u = t;
  for (let i = 0; i < 6; i++) {
    const x = 3 * (1 - u) * u * u * x2 + u * u * u;
    const slope = 6 * (1 - u) * u * x2 + 3 * u * u * (1 - x2);
    if (Math.abs(slope) < 1e-6) break;
    u = Math.min(1, Math.max(0, u - (x - t) / slope));
  }
  return 3 * (1 - u) * u * u + u * u * u;
}

let frame = 0;
let watchdog: ReturnType<typeof setTimeout> | null = null;
let generation = 0;

function stop() {
  if (frame) {
    cancelAnimationFrame(frame);
    frame = 0;
  }
  if (watchdog !== null) {
    clearTimeout(watchdog);
    watchdog = null;
  }
}

/** Slides the column to `to` points wide, or lands there at once when there is
 * nowhere to slide from. */
export function slideSidebar(to: number) {
  generation += 1;
  const mine = generation;
  stop();
  const from = sidebarWidth();
  if (from === to) {
    sidebarWidth.set(to);
    return;
  }
  const duration = to === 0 ? HIDE_MS : OPEN_MS;
  const started = Date.now();
  /** One step; true while the tween has frames left to walk. */
  const step = (): boolean => {
    if (mine !== generation) return false;
    const t = Math.min(1, (Date.now() - started) / duration);
    sidebarWidth.set(from + (to - from) * easeOut(t));
    return t < 1;
  };
  const tick = () => {
    frame = 0;
    if (step()) frame = requestAnimationFrame(tick);
    else stop();
  };
  frame = requestAnimationFrame(tick);
  // The window may stop drawing mid-tween — minimised, hidden, a capture run
  // off screen — and then no frame ever comes: land the column anyway.
  watchdog = setTimeout(() => {
    watchdog = null;
    if (mine !== generation) return;
    stop();
    sidebarWidth.set(to);
  }, duration + WATCHDOG_MS);
}
