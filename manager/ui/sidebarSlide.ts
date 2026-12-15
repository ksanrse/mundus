import { signal } from "nsh";
import { settingsMetrics } from "./nsh-ui";

/**
 * The sidebar's drawn width, walked over a couple of hundred milliseconds so
 * the store can slide the column away the way Atlas's sidebar-less layouts do.
 *
 * A CSS transition cannot do this: nsh animates paint — opacity, colours,
 * transforms, filters, clips — and a width is a frame, which the layout engine
 * owns. So the width is a signal here, and a timer steps it; each step dirties
 * the layout, which is what draws the frame. A display-frame callback would
 * stop arriving on a window that is not drawing, and the column would freeze
 * halfway.
 */
export const sidebarWidth = signal<number>(settingsMetrics.sidebarWidth);

const DURATION = 200;
const STEP_MS = 16;

/** `ease-in-out`, the curve Atlas's own slide uses. */
function easeInOut(t: number): number {
  return t < 0.5 ? 2 * t * t : 1 - (-2 * t + 2) ** 2 / 2;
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
  const started = Date.now();
  const step = () => {
    if (mine !== generation) return;
    const t = Math.min(1, (Date.now() - started) / DURATION);
    sidebarWidth.set(from + (to - from) * easeInOut(t));
    if (t >= 1 && timer !== null) {
      clearInterval(timer);
      timer = null;
    }
  };
  timer = setInterval(step, STEP_MS);
}
