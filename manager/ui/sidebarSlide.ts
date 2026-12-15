import { signal } from "nsh";
import { settingsMetrics } from "./nsh-ui";

/**
 * The sidebar's drawn width, walked over the couple of hundred milliseconds the
 * store takes to replace it — Atlas's own motion, `chrome.tsx`'s
 * `SIDEBAR_HIDE_MS` and `SIDEBAR_OPEN_MS` on cubic-bezier(0, 0, 0.58, 1).
 *
 * A CSS transition cannot do this: nsh animates paint — opacity, colours,
 * transforms, filters, clips — and a width is a frame, which the layout engine
 * owns. So the width is a signal here and a timer steps it; each step dirties
 * the layout, which is what draws the frame. Atlas drives its tween from a
 * display-frame callback, which never arrives on a window that is not drawing:
 * the column would freeze halfway there.
 */
export const sidebarWidth = signal<number>(settingsMetrics.sidebarWidth);

/** Hiding runs slower than showing, as Atlas's does. */
const HIDE_MS = 150;
const OPEN_MS = 100;
const STEP_MS = 16;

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

let timer: ReturnType<typeof setInterval> | null = null;
let generation = 0;

/** Slides the column to `to` points wide, or lands there at once when there is
 * nowhere to slide from. */
export function slideSidebar(to: number) {
  generation += 1;
  const mine = generation;
  if (timer !== null) {
    clearInterval(timer);
    timer = null;
  }
  const from = sidebarWidth();
  if (from === to) {
    sidebarWidth.set(to);
    return;
  }
  const duration = to === 0 ? HIDE_MS : OPEN_MS;
  const started = Date.now();
  const step = () => {
    if (mine !== generation) return;
    const t = Math.min(1, (Date.now() - started) / duration);
    sidebarWidth.set(from + (to - from) * easeOut(t));
    if (t >= 1 && timer !== null) {
      clearInterval(timer);
      timer = null;
    }
  };
  timer = setInterval(step, STEP_MS);
}
