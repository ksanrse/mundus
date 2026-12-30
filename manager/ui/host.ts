/**
 * A press on the window's own bar or sidebar moves the window: NSH owns the
 * window, so the view only has to say it is a drag area.
 */
export function dragBinding(): { desktop?: object } {
  return { desktop: { windowDrag: true } };
}
