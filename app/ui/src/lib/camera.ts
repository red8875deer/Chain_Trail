// The graph's zoom and pan as kept with what is on screen (ADR-0036 stage 1 follow-up): the zoom
// and the point of the graph at the middle of the canvas. Kept by that point rather than by the
// pan, so a trace opened in a window of another size still shows the same place at its middle.
// UI state only: never read by the engine, never part of a finding or a report.

/** Where the graph was looked at: its zoom, and the graph's point at the canvas's middle. */
export interface Camera {
  zoom: number;
  x: number;
  y: number;
}

/** Cytoscape's own limits for the graph (the same as `GraphCanvas` gives it). */
export const CAMERA_MIN_ZOOM = 0.01;
export const CAMERA_MAX_ZOOM = 3;
/** Graph coordinates beyond this are not a place any layout draws: a damaged state. */
const MAX_COORD = 1e7;

/** A kept camera, if it has the shape and range one can have; anything else is ignored. */
export function parseCamera(v: unknown): Camera | null {
  if (!v || typeof v !== "object") return null;
  const c = v as Partial<Record<keyof Camera, unknown>>;
  const { zoom, x, y } = c;
  if (typeof zoom !== "number" || typeof x !== "number" || typeof y !== "number") return null;
  if (![zoom, x, y].every(Number.isFinite) || zoom <= 0) return null;
  if (Math.abs(x) > MAX_COORD || Math.abs(y) > MAX_COORD) return null;
  return { zoom: Math.min(CAMERA_MAX_ZOOM, Math.max(CAMERA_MIN_ZOOM, zoom)), x, y };
}

/** The camera of a viewport: `pan` as Cytoscape gives it, on a canvas `width` × `height`. */
export function cameraOf(zoom: number, pan: { x: number; y: number }, width: number, height: number): Camera {
  // Rounded: a few digits are plenty to find the place again, and the state stays small.
  const round = (n: number, by: number) => Math.round(n * by) / by;
  return { zoom: round(zoom, 10_000), x: round((width / 2 - pan.x) / zoom, 10), y: round((height / 2 - pan.y) / zoom, 10) };
}

/** The pan that puts the camera's point at the middle of a canvas `width` × `height`. */
export function panFor(c: Camera, width: number, height: number): { x: number; y: number } {
  return { x: width / 2 - c.zoom * c.x, y: height / 2 - c.zoom * c.y };
}

/** Whether two cameras show the same place (a step under a pixel apart). */
export function sameCamera(a: Camera | null | undefined, b: Camera | null | undefined): boolean {
  if (!a || !b) return !a && !b;
  return Math.abs(a.zoom - b.zoom) < 1e-4 && Math.abs(a.x - b.x) * a.zoom < 0.5 && Math.abs(a.y - b.y) * a.zoom < 0.5;
}
