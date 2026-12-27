// A port of monocode's dithered bar chart and area chart:
// `crates/monocode-gpui/src/visuals/charts.rs` (`bar_marks`, line 362, and
// `trend`, line 440) with `dither.rs`'s `Scale::nice`, branch
// `mc/migrate-monocode-to-gpui`. Like the ring in `dither.tsx`, the picture is
// one SVG raster of 3px cells on a 4×4 Bayer matrix, cells merged into runs;
// what differs is only the geometry — columns rising from the baseline, or a
// cumulative area under a ridge.
//
// Bars are two series side by side in one band, as `bar_marks` groups them:
// active time in the ink, idle as a fainter bar beside it. The column under
// the pointer is the drilldown: it turns into one stack of the apps that held
// it, each in its own ink, and the other columns dim, as monocode dims what is
// not hovered. The area is «всё время»: the running total of the period's
// columns, drawn as a mountain with `trend`'s stepped tones below its ridge.
import { Image, signal, View } from "nsh";
import { CELL, faint, inked, pointOf } from "@/dither";
import type { Frame } from "@/dither";
import type { ActivityBucket, ActivityPeriod } from "@/state";

/** `charts.rs`'s bar shading: solid-ish at the top, fading to the floor. */
const BAR_LEVEL = 0.75;
const BAR_FLOOR = 0.125;
const BAR_FADE = 0.7;
const MAX_BAR = 36;
/** `trend`'s area: four tones stepping lighter with the depth under the curve. */
const LEVELS = [10 / 16, 6 / 16, 3 / 16, 1 / 16];
const AREA_DEPTH = 7;
/** How many apps a hovered column stacks before the rest fold away. */
const STACK_APPS = 6;

/** monocode's accent hues (`visuals.rs`'s `color`), one per app by a stable
 * hash of its id — the app's own colour the way monocode takes a token per
 * app, which a scheme without hues does not have. */
const APP_INKS = [
  "#4da3f5",
  "#4fd57f",
  "#b77df8",
  "#fea247",
  "#fa78b2",
  "#3faff3",
  "#2dd4bf",
  "#e2c541",
  "#fc5855",
];

/** The ink one app wears in the chart: stable per id, so a bar's stack and the
 * app's row below the chart are the same colour. */
export function appInk(id: string): string {
  let hash = 0;
  for (let i = 0; i < id.length; i += 1) hash = (hash * 31 + id.charCodeAt(i)) | 0;
  return APP_INKS[Math.abs(hash) % APP_INKS.length];
}

/** `Scale::nice` with zero pinned at the bottom, as a bar chart wants: a round
 * step that covers every value, so a quiet week still has a scale. */
function niceScale(values: number[]): { min: number; max: number } {
  let high = 0;
  for (const value of values) if (value > high) high = value;
  const raw = (high > 0 ? high : 1) / 4;
  const magnitude = Math.pow(10, Math.floor(Math.log10(raw)));
  const step = [1, 2, 2.5, 5, 10].find((c) => c * magnitude >= raw)! * magnitude;
  const max = Math.max(Math.ceil(high / step) * step, step);
  return { min: 0, max };
}

/** The columns a period draws: a week is the last seven days, a month the
 * last thirty; a year and all time are folded into months here, so the demo's
 * day columns and the Engine's month columns draw the same twelve-ish bars. */
export function columnsFor(period: ActivityPeriod, buckets: ActivityBucket[]): ActivityBucket[] {
  if (period === "week") return buckets.slice(-7);
  if (period === "month") return buckets.slice(-30);
  if (period !== "year" && period !== "all") return buckets;
  const months = new Map<string, ActivityBucket>();
  for (const bucket of buckets) {
    const date = new Date(bucket.startMs);
    const key = `${date.getFullYear()}-${date.getMonth()}`;
    const monthStart = new Date(date.getFullYear(), date.getMonth(), 1).getTime();
    const column = months.get(key);
    if (column) {
      column.activeMs += bucket.activeMs;
      column.idleMs += bucket.idleMs;
      for (const app of bucket.apps ?? []) {
        const mine = (column.apps ??= []).find((entry) => entry.id === app.id);
        if (mine) mine.activeMs += app.activeMs;
        else column.apps!.push({ id: app.id, activeMs: app.activeMs });
      }
    } else {
      months.set(key, {
        startMs: monthStart,
        activeMs: bucket.activeMs,
        idleMs: bucket.idleMs,
        apps: (bucket.apps ?? []).map((app) => ({ ...app })),
      });
    }
  }
  return [...months.values()].sort((a, b) => a.startMs - b.startMs);
}

/** One raster of dithered cells, cells of one colour merged into runs the way
 * `dither.rs`'s `Grid::paint` merges them into quads. `paint(col, row)` says
 * the cell's colour, or null for empty. */
function raster(
  cols: number,
  rows: number,
  paint: (col: number, row: number) => string | null,
): string {
  const rects: string[] = [];
  for (let row = 0; row < rows; row += 1) {
    let start = -1;
    let color: string | null = null;
    for (let col = 0; col <= cols; col += 1) {
      const next = col < cols ? paint(col, row) : null;
      if (next === color) continue;
      if (color !== null) {
        rects.push(
          `<rect x="${start}" y="${row}" width="${col - start}" height="1" fill="${color}"/>`,
        );
      }
      start = col;
      color = next;
    }
  }
  const svg =
    `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 ${cols} ${rows}" ` +
    `width="${cols * CELL}" height="${rows * CELL}" shape-rendering="crispEdges">` +
    rects.join("") +
    "</svg>";
  return `data:image/svg+xml,${encodeURIComponent(svg)}`;
}

/** The grid width for a bar chart: about twenty cells per column, clamped to a
 * card's width, so a week still fills a good share of it. */
export function barsWidth(count: number): number {
  return Math.max(56, Math.min(200, Math.round(count * 20))) * CELL;
}

/**
 * Dithered columns, as `bar_marks` draws them: one band per bucket, active and
 * idle as two bars in it, each bar shaded from `BAR_LEVEL` at its top to
 * `BAR_FLOOR` over the lower 70% of the plot, top row always inked. The
 * `hovered` column, when it names apps, is redrawn as one stack of them —
 * biggest at the bottom, idle as a faint cap — and the rest dim.
 */
export function barsSvg(
  columns: ActivityBucket[],
  opts: { ink: string; idleInk: string; hovered: number; colorOf: (id: string) => string },
  height = 200,
): string {
  const count = columns.length;
  if (!count) return raster(1, 1, () => null);
  const cols = barsWidth(count) / CELL;
  const rows = Math.max(8, Math.round(height / CELL));
  const plotW = cols * CELL;
  const plotH = rows * CELL;
  const scale = niceScale(columns.map((c) => c.activeMs + c.idleMs));
  const depth = (value: number) => (scale.max - value) / (scale.max - scale.min);
  const rowOf = (value: number) => Math.round((depth(value) * plotH) / CELL);
  const zero = Math.min(Math.max(rowOf(0), 0), rows);
  const band = plotW / count;
  const series = [columns.map((c) => c.activeMs), columns.map((c) => c.idleMs)];
  const colors = [opts.ink, opts.idleInk];
  const n = series.length;
  const widthPx = Math.min((band * 0.7 - CELL * (n - 1)) / n, MAX_BAR);
  const wide = Math.max(1, Math.round(widthPx / CELL));
  const group = wide * n + (n - 1);
  const fade = Math.max(1, rows * BAR_FADE);
  const dim = opts.hovered >= 0;
  // Each grid column's bar, if any: (top row, bottom row, color, stack?).
  type Cell = {
    top: number;
    bottom: number;
    color: string;
    stack?: { top: number; color: string }[];
  };
  const bars: (Cell | null)[] = new Array(cols).fill(null);
  for (let i = 0; i < count; i += 1) {
    const value = series[0][i] + series[1][i];
    const end = zero + (rowOf(value) - zero);
    const top = Math.min(end, zero);
    const bottom = Math.max(end, zero);
    const start = Math.round((band * (i + 0.5)) / CELL - group / 2);
    const apps = columns[i].apps ?? [];
    if (i === opts.hovered && apps.length) {
      // The drilldown: one bar the group's full width, stacked by app from the
      // bottom, biggest first, idle as a faint cap on top.
      const total = Math.max(value, 1);
      const stack: { top: number; color: string }[] = [];
      let running = 0;
      const named = [...apps].sort((a, b) => b.activeMs - a.activeMs).slice(0, STACK_APPS);
      for (const app of named) {
        const next = running + Math.min(app.activeMs, total - running);
        if (next <= running) continue;
        stack.push({
          top: Math.min(zero + (rowOf(next) - zero), zero),
          color: opts.colorOf(app.id),
        });
        running = next;
      }
      if (columns[i].idleMs > 0 && running < total) {
        stack.push({ top: Math.min(zero + (rowOf(total) - zero), zero), color: opts.idleInk });
      }
      for (let col = start; col < start + group && col < cols; col += 1) {
        if (col >= 0) bars[col] = { top, bottom, color: opts.ink, stack };
      }
      continue;
    }
    for (let j = 0; j < n; j += 1) {
      const v = series[j][i];
      const e = zero + (rowOf(v) - zero);
      const t = Math.min(e, zero);
      const b = Math.max(e, zero);
      const first = start + j * (wide + 1);
      let color = colors[j];
      if (dim) color = faint(color, 0.3);
      for (let col = first; col < first + wide && col < cols; col += 1) {
        if (col >= 0) bars[col] = { top: t, bottom: b, color };
      }
    }
  }
  return raster(cols, rows, (col, row) => {
    const bar = bars[col];
    if (!bar || row < bar.top || row >= bar.bottom) return null;
    if (bar.stack) {
      // The segment whose top edge is above this row owns it; the top row of
      // the whole bar and of each segment is inked whatever the tone.
      let color = bar.color;
      for (const segment of bar.stack) {
        if (row >= segment.top) {
          color = segment.color;
          break;
        }
      }
      const segment = bar.stack.find((s) => row >= s.top);
      const tone =
        row === bar.top || (segment && row === segment.top)
          ? 1
          : BAR_LEVEL - (BAR_LEVEL - BAR_FLOOR) * Math.min((row - bar.top) / fade, 1);
      return inked(col, row, tone) ? color : null;
    }
    const tone =
      row === bar.top
        ? 1
        : BAR_LEVEL - (BAR_LEVEL - BAR_FLOOR) * Math.min((row - bar.top) / fade, 1);
    return inked(col, row, tone) ? bar.color : null;
  });
}

/**
 * The cumulative mountain of «всё время», as `trend` draws an area: the running
 * total of the columns, a ridge along its top, and `LEVELS` stepping lighter
 * with the depth below it.
 */
export function areaSvg(columns: ActivityBucket[], ink: string, height = 220): string {
  const count = columns.length;
  const cols = 200;
  const rows = Math.max(8, Math.round(height / CELL));
  if (count < 2) return raster(cols, rows, () => null);
  const plotW = cols * CELL;
  const plotH = rows * CELL;
  const totals: number[] = [];
  let running = 0;
  for (const column of columns) {
    running += column.activeMs + column.idleMs;
    totals.push(running);
  }
  const low = totals[0];
  const high = totals[count - 1];
  const range = high > low ? high - low : 1;
  const top = 6;
  const floor = plotH * 0.3;
  const yOf = (i: number) => top + (1 - (totals[i] - low) / range) * (plotH - top - floor);
  // The ridge's height at a cell's centre, interpolated between columns.
  const curveAt = (x: number) => {
    const at = (x / plotW) * (count - 1);
    const i = Math.min(count - 2, Math.floor(at));
    const t = at - i;
    return yOf(i) * (1 - t) + yOf(i + 1) * t;
  };
  return raster(cols, rows, (col, row) => {
    const y = (row + 0.5) * CELL;
    const depth = y - curveAt((col + 0.5) * CELL);
    if (depth < 0) return null;
    const tone =
      depth < CELL ? 1 : LEVELS[Math.min(LEVELS.length - 1, Math.floor(depth / AREA_DEPTH))];
    return inked(col, row, tone) ? ink : null;
  });
}

/** The column under the pointer, module-level: the chart is a plain function
 * called inline, so its hover state lives beside it, not in a component. */
const hovered = signal(-1);
/** The chart's frame in the page, as its `onLayout` reports it — for a pointer
 * move outside the chart to clear the hover. */
const chartFrame = signal<Frame | null>(null);

/**
 * The chart for one period, as a plain function the page calls inline — nsh
 * tracks what the JSX reads, and a component's props are read once, so the
 * chart must be built where the signals are read. Bars for a week, a month and
 * a year; the mountain for all time. Hovering a bar stacks it by app.
 */
export function ActivityChart(props: {
  period: ActivityPeriod;
  buckets: ActivityBucket[];
  ink: string;
  testID?: string;
}) {
  const columns = columnsFor(props.period, props.buckets);
  const all = props.period === "all";
  const height = all ? 220 : 200;
  const width = all ? 200 * CELL : barsWidth(columns.length);
  const src = all
    ? areaSvg(columns, props.ink, height)
    : barsSvg(
        columns,
        { ink: props.ink, idleInk: faint(props.ink, 0.35), hovered: hovered(), colorOf: appInk },
        height,
      );
  const pointAt = (event: unknown) => {
    if (all || !columns.length) return;
    const point = pointOf(event);
    const index = Math.min(
      columns.length - 1,
      Math.max(0, Math.floor((point.x / width) * columns.length)),
    );
    if (index !== hovered()) hovered.set(index);
  };
  return (
    <View
      testID={props.testID}
      style={{ width, height, alignSelf: "center" }}
      onLayout={(event) => {
        const bounds =
          (event as unknown as { bounds?: Frame }).bounds ?? (event as unknown as Frame);
        chartFrame.set(bounds);
      }}
      onMouseMove={pointAt}
    >
      <Image src={src} style={{ width, height }} />
    </View>
  );
}

/** Clears the hover when the pointer is outside the chart's frame — the card
 * around the chart reports moves the chart itself never sees. */
export function chartLeft(point: { x: number; y: number }): boolean {
  const frame = chartFrame();
  if (!frame?.origin || !frame?.size || hovered() < 0) return false;
  const inside =
    point.x >= frame.origin.x &&
    point.x <= frame.origin.x + frame.size.width &&
    point.y >= frame.origin.y &&
    point.y <= frame.origin.y + frame.size.height;
  if (!inside) {
    hovered.set(-1);
    return true;
  }
  return false;
}
