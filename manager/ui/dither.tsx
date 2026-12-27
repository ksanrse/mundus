// A port of monocode's dithered donut: `crates/monocode-gpui/src/visuals/charts.rs`
// (`donut`) and `visuals/dither.rs` (`inked`), branch `mc/migrate-monocode-to-gpui`.
//
// The shape is monocode's exactly: a 4×4 Bayer matrix over 3px cells, each cell
// inked at the tone its depth in the ring earns (solid at the rim, a haze at the
// hole), the rim and the edge either side of a slice boundary inked whatever the
// tone, and a hole's width of nothing between neighbouring slices.
//
// What differs is only how it reaches the screen. monocode paints a gpui canvas
// and gets the pointer from it; here the ring is one SVG raster, so the caller
// says which slice is under the pointer and the others dim, as monocode dims
// them. Colours are the scheme's greys, one per rank, so a slice and its row are
// the same tone — monocode takes a token per slice, which a scheme without hues
// does not have.
import { Image, Text, View } from "nsh";

/** Cell side in points, as `dither.rs`'s `CELL`. */
export const CELL = 3;
/** The box the ring fills: 240 points, 80 whole cells of it. */
const SIZE = 240;
const COLS = Math.floor(SIZE / CELL);
const HALF = (COLS * CELL) / 2;
/** The rim, two cells in from the box; the ring is 17% of the box thick. */
const OUTER = HALF - 2 * CELL;
const INNER = OUTER - Math.round((SIZE * 0.17) / CELL) * CELL;
/** The harest tone a ring reaches, at its inner edge. */
const FLOOR = 3 / 16;
const TURN = Math.PI * 2;
/** Ordered 4×4 Bayer thresholds, as `dither.rs`'s `BAYER4`. */
export const BAYER = [0, 8, 2, 10, 12, 4, 14, 6, 3, 11, 1, 9, 15, 7, 13, 5];

export type DonutPart = { id: string; label: string; size: string; bytes: number };

/** A frame in the parent's coordinates, as `onLayout` reports it. */
export type Frame = { origin: { x: number; y: number }; size: { width: number; height: number } };

/**
 * Whether the cell is inked at `tone` (`dither.rs`'s `inked`): thresholds sit
 * halfway between steps, so a tone of 0.25 inks exactly a quarter of the matrix.
 */
export function inked(col: number, row: number, tone: number): boolean {
  return tone > (BAYER[(row & 3) * 4 + (col & 3)] + 0.5) / 16;
}

/** Minimum visual share a non-zero slice receives on a multi-slice ring so
 * grouped small items ("Другое") stay clearly visible and hoverable. */
const MIN_SLICE_SHARE = 0.035;

/** Where each slice starts, in radians from twelve o'clock, clockwise. */
function edgesOf(parts: DonutPart[]): number[] {
  const positive = parts.map((part) => Math.max(part.bytes, 0));
  const total = positive.reduce((sum, value) => sum + value, 0);
  const shown = positive.filter((value) => value > 0).length;
  const floor = shown > 1 && total > 0 ? total * MIN_SLICE_SHARE : 0;
  const weights = positive.map((value) => (value > 0 ? Math.max(value, floor) : 0));
  const weightTotal = weights.reduce((sum, value) => sum + value, 0);
  let running = 0;
  return weights.map((weight) => {
    const edge = weightTotal > 0 ? (running / weightTotal) * TURN : 0;
    running += weight;
    return edge;
  });
}

/** The same colour at a share of its alpha, as CSS takes it. */
export function faint(color: string, alpha: number): string {
  return `${color}${Math.round(alpha * 255)
    .toString(16)
    .padStart(2, "0")}`;
}

/**
 * The ring as an SVG data URI, cells merged into runs of one colour the way
 * `dither.rs`'s `Grid::paint` merges them into quads.
 */
export function ringSvg(parts: DonutPart[], inks: string[], hovered: string | null): string {
  const edges = edgesOf(parts);
  const shown = parts.filter((part) => part.bytes > 0).length;
  const colors = parts.map((part, rank) => {
    const ink = inks[Math.min(rank, inks.length - 1)] ?? inks[0] ?? "#ffffff";
    return hovered === null || hovered === part.id ? ink : faint(ink, 0.25);
  });
  const colorOf = (col: number, row: number): string | null => {
    const dx = (col + 0.5) * CELL - HALF;
    const dy = (row + 0.5) * CELL - HALF;
    const radius = Math.hypot(dx, dy);
    if (radius < INNER || radius > OUTER) return null;
    const angle = (() => {
      const sweep = Math.atan2(dx, -dy);
      return sweep < 0 ? sweep + TURN : sweep;
    })();
    let slice = -1;
    for (let index = edges.length - 1; index >= 0; index -= 1) {
      if (angle >= edges[index]) {
        slice = index;
        break;
      }
    }
    if (slice < 0) return null;
    let outline = radius > OUTER - CELL || radius < INNER + CELL;
    if (shown > 1) {
      // The distance to the nearest slice edge, in cells: a gap under a cell,
      // an inked line under two (`donut`'s `near`).
      let near = Infinity;
      for (let index = 0; index < edges.length; index += 1) {
        if (parts[index].bytes <= 0) continue;
        const apart = Math.abs(angle - edges[index]);
        const short = Math.min(apart, TURN - apart);
        if (short <= Math.PI / 2) near = Math.min(near, (radius * Math.sin(short)) / CELL);
      }
      if (near < 0.75) return null;
      outline = outline || near < 1.75;
    }
    const depth = (OUTER - radius) / (OUTER - INNER);
    const tone = FLOOR + (1 - FLOOR) * Math.pow(1 - depth, 1.4);
    return outline || inked(col, row, tone) ? colors[slice] : null;
  };
  const rects: string[] = [];
  for (let row = 0; row < COLS; row += 1) {
    let start = -1;
    let color: string | null = null;
    for (let col = 0; col <= COLS; col += 1) {
      const next = col < COLS ? colorOf(col, row) : null;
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
    `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 ${COLS} ${COLS}" ` +
    `width="${COLS * CELL}" height="${COLS * CELL}" shape-rendering="crispEdges">` +
    rects.join("") +
    "</svg>";
  return `data:image/svg+xml,${encodeURIComponent(svg)}`;
}

/** The legend's mark: a 10 point square with a solid bar along its top, as monocode's `swatch`. */
export function DitherSwatch(props: { color: string }) {
  return (
    <View
      style={{ width: 10, height: 10, backgroundColor: faint(props.color, 0.4), flexShrink: 0 }}
    >
      <View style={{ height: 2, width: "100%", backgroundColor: props.color }} />
    </View>
  );
}

/**
 * The pointer's position in the view, as a mouse event reports it. The types
 * wrap it in `position`; the runtime hands the point itself.
 */
export function pointOf(event: unknown): { x: number; y: number } {
  const raw = event as { position?: { x: number; y: number }; x?: number; y?: number };
  return raw.position ?? { x: raw.x ?? 0, y: raw.y ?? 0 };
}

/**
 * The slice a press lands on, in the ring's own coordinates: nothing in the hole,
 * past the rim or between two slices, as monocode's pointer finds no row there.
 */
export function sliceAt(parts: DonutPart[], point: { x: number; y: number }): string | null {
  const dx = point.x - HALF;
  const dy = point.y - HALF;
  const radius = Math.hypot(dx, dy);
  if (radius < INNER || radius > OUTER) return null;
  const sweep = Math.atan2(dx, -dy);
  const angle = sweep < 0 ? sweep + TURN : sweep;
  const edges = edgesOf(parts);
  for (let index = edges.length - 1; index >= 0; index -= 1) {
    if (angle >= edges[index]) return parts[index].bytes > 0 ? parts[index].id : null;
  }
  return null;
}

/** The figure's size in the hole: as wide as the hole allows, cut off at 26 points. */
export function holeFit(figure: string): number {
  return Math.min(Math.floor((INNER * 2 - 16) / (Math.max(figure.length, 1) * 0.62)), 26);
}

/** What the hole says: the figure, or the slice that is open — its label, its size and its share. */
function holeOf(props: { parts: DonutPart[]; active: string | null; figure: string }) {
  const part = props.parts.find((entry) => entry.id === props.active) ?? null;
  const total = props.parts.reduce((sum, entry) => sum + Math.max(entry.bytes, 0), 0);
  const share = part && total > 0 ? Math.round((part.bytes / total) * 100) : null;
  const shareLabel =
    share === null ? "" : share === 0 && part && part.bytes > 0 ? "< 1%" : `${share}%`;
  return {
    caption: part ? part.label.toUpperCase().slice(0, 18) : "",
    figure: part ? part.size : props.figure,
    share: shareLabel,
  };
}

/**
 * The ring with the figure in its hole. The slice whose row is open stays bright,
 * the others dim, and the hole names it the way monocode's does — its label, its
 * size and its share. A press on a slice opens its row.
 *
 * nsh tracks what the JSX reads, not what the body computes: every value here is
 * derived inside the JSX it feeds, or a new `active` would leave the hole saying
 * what it said on the first frame.
 */
export function DitherDonut(props: {
  parts: DonutPart[];
  inks: string[];
  active: string | null;
  ink: string;
  muted: string;
  figure: string;
  onPress?: (id: string) => void;
  testID?: string;
  /** The ring's frame in its parent, as its `onLayout` reports it — for a pointer
   * move outside the ring to clear the hover. */
  onFrame?: (bounds: Frame) => void;
}) {
  const size = COLS * CELL;
  return (
    <View
      class="relative"
      style={{ width: size, height: size }}
      onLayout={(event) => {
        if (!props.onFrame) return;
        // The type says `{ bounds }`, the runtime hands over the bounds itself.
        const bounds =
          (event as unknown as { bounds?: Frame }).bounds ?? (event as unknown as Frame);
        props.onFrame(bounds);
      }}
    >
      <View
        testID={props.testID}
        style={{ width: size, height: size }}
        onPress={(event) => {
          const id = sliceAt(props.parts, pointOf(event));
          if (id && props.onPress) props.onPress(id);
        }}
      >
        <Image
          src={ringSvg(props.parts, props.inks, props.active)}
          style={{ width: size, height: size }}
        />
      </View>
      <View
        class="absolute items-center justify-center"
        style={{ left: 0, top: 0, width: size, height: size }}
      >
        <Text style={{ fontSize: 10.5, lineHeight: 14, color: props.muted }}>
          {holeOf(props).caption}
        </Text>
        <Text
          style={{
            fontSize: holeFit(holeOf(props).figure),
            lineHeight: holeFit(holeOf(props).figure) + 4,
            fontWeight: "600",
            color: props.ink,
          }}
        >
          {holeOf(props).figure}
        </Text>
        <Text style={{ fontSize: 10.5, lineHeight: 14, color: props.muted }}>
          {holeOf(props).share}
        </Text>
      </View>
    </View>
  );
}
