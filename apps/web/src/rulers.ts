/**
 * Ruler ticks: where to mark document units along a screen edge, so the
 * numbers stay readable at any zoom. Display maths over the core's view
 * (zoom and pan), like `handles.ts`; the guides themselves are the core's.
 */

/** The rulers' thickness, in screen px. */
export const RULER = 20;
/** Labelled ticks are at least this far apart on screen. */
const MIN_LABEL_GAP = 60;
/** The grid's spacing in document units, and how often a line is a major one. */
export const GRID = 10;
export const GRID_MAJOR = 10;

export type Tick = { at: number; value: number; major: boolean };

/**
 * Ticks along `length` screen px of a ruler whose document origin is at
 * `origin` px, at `zoom` px per unit: majors labelled at a 1, 2 or 5 times
 * a power of ten far enough apart to read, minors between them.
 */
export function rulerTicks(zoom: number, origin: number, length: number): Tick[] {
  if (!(zoom > 0) || length <= 0) return [];
  const raw = MIN_LABEL_GAP / zoom;
  const power = 10 ** Math.floor(Math.log10(raw));
  const step = [1, 2, 5, 10].map((m) => m * power).find((s) => s >= raw) ?? 10 * power;
  const minor = step / 5;
  const first = Math.ceil(-origin / zoom / minor);
  const last = Math.floor((length - origin) / zoom / minor);
  const ticks: Tick[] = [];
  for (let i = first; i <= last && ticks.length < 1000; i++) {
    const value = i * minor;
    ticks.push({ at: origin + value * zoom, value: Number(value.toPrecision(12)), major: i % 5 === 0 });
  }
  return ticks;
}
