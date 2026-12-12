// The timeline (ADR-0041 point 8): when the money moved on the route to a lead. One lane per
// point of the route, in the order the funds reached them; a bar for how long the traced funds
// sat there (arrival to departure on this route); a mark for each transfer at its time. Made from
// the route table (`routeTable`), so it shows the same transfers as the Route and Story views,
// with nothing worked out anew.
//
// Time runs left to right, but not to scale: the room between two moments grows with the square
// root of the time between them, so moves minutes apart stay apart while a wait of weeks does not
// push them off the screen. Each long wait is written on the axis; every date shown is exact.

import { type RouteEnd, type RouteRow, routeTable } from "./routeTable";
import { duration, endName } from "./story";
import type { Trace } from "./model";

/** A wait at least this long is written on the axis, in words. */
export const TIMELINE_GAP_SAID = 86_400;

export interface TimelineLane {
  node: string;
  name: string;
  seed: boolean;
  /** The lead's own point: where this route ends. */
  end: boolean;
  /** When traced funds first reached it on this route, and when they last left (null: not known). */
  arrive: number | null;
  leave: number | null;
  /** x of the bar (from arrival, or the first mark, to departure, or the right edge for the end). */
  x0: number;
  x1: number;
}

export interface TimelineMark {
  row: RouteRow;
  x: number;
  from: number;
  to: number;
}

export interface TimelineGap {
  x0: number;
  x1: number;
  seconds: number;
  text: string;
}

export interface Timeline {
  lead: number;
  lanes: TimelineLane[];
  marks: TimelineMark[];
  gaps: TimelineGap[];
  /** The moments drawn, left to right, with their x. */
  ticks: { time: number; x: number }[];
  /** Transfers on the route with no time (not drawn). */
  undated: number;
  first: number | null;
  last: number | null;
  /** The route in one sentence of facts: how many transfers, over how long. */
  summary: string;
}

/** Lay the route to `leadIndex` out on a time axis `width` wide; null when the lead is not in the trace. */
export function timelineLayout(t: Trace, leadIndex: number, width: number): Timeline | null {
  const table = routeTable(t, leadIndex);
  if (!table) return null;
  const rows = table.rows.filter((r) => r.from.node !== r.to.node);
  const dated = rows.filter((r) => r.time !== null);
  const forward = t.direction === "forward";
  const start = forward ? table.startTime : null;

  // The moments, and where each sits: the square root of each wait, scaled to the width.
  const times = [...new Set([...(start !== null ? [start] : []), ...dated.map((r) => r.time!)])].sort((a, b) => a - b);
  const steps = times.slice(1).map((s, i) => Math.sqrt(Math.max(0, s - times[i]!)));
  const sum = steps.reduce((a, b) => a + b, 0);
  const xOf = new Map<number, number>();
  let x = 0;
  times.forEach((s, i) => {
    if (i > 0) x += sum > 0 ? (steps[i - 1]! / sum) * width : 0;
    xOf.set(s, times.length === 1 ? width / 2 : i === times.length - 1 ? width : Math.min(x, width));
  });
  const gaps: TimelineGap[] = [];
  times.slice(1).forEach((s, i) => {
    const seconds = s - times[i]!;
    if (seconds >= TIMELINE_GAP_SAID) gaps.push({ x0: xOf.get(times[i]!)!, x1: xOf.get(s)!, seconds, text: duration(seconds) });
  });

  // Lanes in the order the funds reached the points.
  const lanes: TimelineLane[] = [];
  const laneOf = new Map<string, number>();
  const leadNode = rows.length ? rows[rows.length - 1]!.to.node : null;
  const lane = (e: RouteEnd) => {
    if (!laneOf.has(e.node)) {
      laneOf.set(e.node, lanes.length);
      lanes.push({ node: e.node, name: endName(e), seed: e.seed, end: false, arrive: null, leave: null, x0: 0, x1: 0 });
    }
    return laneOf.get(e.node)!;
  };
  for (const r of rows) {
    lane(r.from);
    lane(r.to);
  }
  for (const l of lanes) {
    const ins = dated.filter((r) => r.to.node === l.node).map((r) => r.time!);
    const outs = dated.filter((r) => r.from.node === l.node).map((r) => r.time!);
    l.arrive = ins.length ? Math.min(...ins) : l.seed && start !== null ? start : null;
    l.leave = outs.length ? Math.max(...outs) : null;
    l.end = l.node === leadNode && outs.length === 0;
    const a = l.arrive !== null ? xOf.get(l.arrive)! : l.leave !== null ? xOf.get(l.leave)! : 0;
    l.x0 = a;
    l.x1 = l.leave !== null ? xOf.get(l.leave)! : l.end ? width : a;
  }
  const marks = dated.map((r) => ({ row: r, x: xOf.get(r.time!)!, from: laneOf.get(r.from.node)!, to: laneOf.get(r.to.node)! }));

  const first = dated.length ? Math.min(...dated.map((r) => r.time!)) : null;
  const last = dated.length ? Math.max(...dated.map((r) => r.time!)) : null;
  const n = rows.length;
  const said = `${n} transfer${n === 1 ? "" : "s"}`;
  const waits = gaps.length ? `, with ${gaps.length === 1 ? "one wait" : `${gaps.length} waits`} of a day or more` : "";
  const fromStart = start !== null && first !== null && start < first;
  const span = times.length >= 2 ? times[times.length - 1]! - times[0]! : 0;
  const summary =
    first === null
      ? `${said}, none with a time.`
      : span === 0
        ? `${said}, all at the same moment.`
        : n === 1 && fromStart
          ? `${said}, ${duration(span)} after the start of the trace.`
          : `${said} over ${duration(span)}${fromStart ? " from the start of the trace" : ""}${waits}.`;
  return { lead: leadIndex, lanes, marks, gaps, ticks: times.map((time) => ({ time, x: xOf.get(time)! })), undated: rows.length - dated.length, first, last, summary };
}
