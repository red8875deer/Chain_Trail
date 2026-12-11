// The money river (ADR-0041, "The money river"): the trace as bands whose width is the share of
// the traced amount they carry, one column per hop, so where most of the money went is seen at a
// glance. A layout of the graph the board already has (`Trace.graph`): no amount here is worked
// out anew. Widths use each line's seed equivalent (`equiv`), as the graph's line widths do.
//
// Smaller points of a column are drawn together as one "smaller flows" point, so a busy trace
// stays readable; the Graph and Route views keep every point. Lines that go back to an earlier
// column (or loop to the same point) are not drawn as bands and are counted in `skipped`.

import { shortId } from "./format";
import { type NodeStyleKey, nodeStyleKey } from "./meaning";
import type { MNode, Trace } from "./model";

/** Points carrying less than this share of the traced amount (basis points) join their
 * column's "smaller flows" point. */
export const RIVER_MIN_BP = 100;
/** At most this many points of their own in one column; the rest join "smaller flows". */
export const RIVER_MAX_PER_COLUMN = 8;

export interface RiverNode {
  /** A graph node id, or `other:<column>` for a column's smaller flows. */
  id: string;
  column: number;
  /** Graph nodes drawn here (one, or every smaller one of the column). */
  members: string[];
  name: string;
  style: NodeStyleKey | "other";
  /** The lead that ends here, if one does (the largest). */
  lead: number | null;
  /** The seed equivalent the point stands for (the larger of what came in and what left). */
  value: bigint;
  x: number;
  y: number;
  h: number;
}

export interface RiverBand {
  id: string;
  source: string;
  target: string;
  /** Graph lines drawn in this band. */
  edges: string[];
  value: bigint;
  /** Top of the band where it leaves the source and where it reaches the target. */
  y0: number;
  y1: number;
  /** Thickness. */
  h: number;
  x0: number;
  x1: number;
}

export interface RiverLayout {
  width: number;
  height: number;
  nodes: RiverNode[];
  bands: RiverBand[];
  columns: number;
  /** Lines not drawn: back to an earlier column or to the same point. */
  skipped: number;
}

export interface RiverSize {
  width: number;
  height: number;
  nodeWidth?: number;
  gap?: number;
  /** The thinnest band drawn, so a tiny flow can still be seen and chosen. */
  minBand?: number;
}

const max = (a: bigint, b: bigint) => (a > b ? a : b);

function name(n: MNode): string {
  const label = n.label.split("\n")[0] ?? "";
  if (n.address && (label === n.address || label === "")) return shortId(n.address, 8, 6);
  if (n.txid && !n.address && (label === n.txid || label === "")) return shortId(n.txid, 8, 6);
  return label;
}

/** Lay the trace out as a river in a box of the given size. */
export function riverLayout(t: Trace, size: RiverSize): RiverLayout {
  const nodeWidth = size.nodeWidth ?? 12;
  const gap = size.gap ?? 14;
  const minBand = size.minBand ?? 1.5;
  const total = t.seedAmount > 0n ? t.seedAmount : 1n;
  const backward = t.direction === "backward";
  const nodes = t.graph.nodes;
  const maxHop = Math.max(0, ...nodes.map((n) => n.hop));
  // Forward: the start on the left, later hops to the right. Backward: the start on the right,
  // so the money still flows left to right, from where it came from to where it was traced.
  const column = (n: MNode) => (backward ? maxHop - n.hop : n.hop);

  // What each point stands for.
  const worth = new Map<string, bigint>();
  for (const n of nodes) worth.set(n.id, max(max(n.equivIn, n.equivOut), n.seed ? t.seedAmount : 0n));

  // Which points are drawn on their own: the start, every point carrying the minimum share, at
  // most RIVER_MAX_PER_COLUMN per column (largest first).
  const own = new Set<string>();
  const byColumn = new Map<number, MNode[]>();
  for (const n of nodes) byColumn.set(column(n), [...(byColumn.get(column(n)) ?? []), n]);
  for (const list of byColumn.values()) {
    list.sort((a, b) => (worth.get(b.id)! > worth.get(a.id)! ? 1 : worth.get(b.id)! < worth.get(a.id)! ? -1 : a.id < b.id ? -1 : 1));
    let kept = 0;
    for (const n of list) {
      const big = worth.get(n.id)! * 10_000n >= BigInt(RIVER_MIN_BP) * total;
      if (n.seed || (big && kept < RIVER_MAX_PER_COLUMN)) {
        own.add(n.id);
        if (!n.seed) kept++;
      }
    }
  }
  const at = (n: MNode) => (own.has(n.id) ? n.id : `other:${column(n)}`);
  const byId = new Map(nodes.map((n) => [n.id, n]));

  // Bands: lines between drawn points, combined.
  const bandMap = new Map<string, { source: string; target: string; edges: string[]; value: bigint }>();
  let skipped = 0;
  for (const e of t.graph.edges) {
    const s = byId.get(e.source);
    const d = byId.get(e.target);
    if (!s || !d) continue;
    // Backward the funds moved from the far hop towards the start: draw them that way.
    const [from, to] = backward ? [d, s] : [s, d];
    if (column(to) <= column(from)) {
      skipped++;
      continue;
    }
    const key = `${at(from)}>${at(to)}`;
    const b = bandMap.get(key) ?? { source: at(from), target: at(to), edges: [], value: 0n };
    b.edges.push(e.id);
    b.value += e.equiv;
    bandMap.set(key, b);
  }

  // Points, with the value they stand for: at least what their bands carry.
  const rnodes = new Map<string, RiverNode>();
  for (const n of nodes) {
    const id = at(n);
    const r =
      rnodes.get(id) ??
      ({
        id,
        column: column(n),
        members: [],
        name: own.has(n.id) ? name(n) : "Smaller flows",
        style: own.has(n.id) ? nodeStyleKey(n) : "other",
        lead: null,
        value: 0n,
        x: 0,
        y: 0,
        h: 0,
      } satisfies RiverNode);
    r.members.push(n.id);
    if (own.has(n.id)) {
      r.value = worth.get(n.id)!;
      r.lead = n.lead?.index ?? null;
    } else r.value += worth.get(n.id)!;
    rnodes.set(id, r);
  }
  const bands = [...bandMap.values()];
  for (const r of rnodes.values()) {
    const into = bands.filter((b) => b.target === r.id).reduce((s, b) => s + b.value, 0n);
    const out = bands.filter((b) => b.source === r.id).reduce((s, b) => s + b.value, 0n);
    r.value = max(r.value, max(into, out));
  }

  // Columns across the width; points stacked down each column, largest first, smaller flows last.
  const columns = Math.max(...[...rnodes.values()].map((r) => r.column), 0) + 1;
  const step = columns > 1 ? (size.width - nodeWidth) / (columns - 1) : 0;
  const stacks = new Map<number, RiverNode[]>();
  for (const r of rnodes.values()) stacks.set(r.column, [...(stacks.get(r.column) ?? []), r]);
  let scale = Infinity;
  for (const list of stacks.values()) {
    const sum = list.reduce((s, r) => s + Number(r.value), 0);
    const room = size.height - gap * (list.length - 1) - minBand * list.length;
    if (sum > 0) scale = Math.min(scale, Math.max(room, 1) / sum);
  }
  if (!Number.isFinite(scale)) scale = 0;
  for (const [c, list] of stacks) {
    list.sort((a, b) => (a.style === "other" ? 1 : b.style === "other" ? -1 : b.value > a.value ? 1 : b.value < a.value ? -1 : 0));
    let y = 0;
    for (const r of list) {
      r.x = c * step;
      r.y = y;
      r.h = Math.max(minBand, Number(r.value) * scale);
      y += r.h + gap;
    }
  }

  // Bands leave each point in the order of their targets down the next columns, and reach each
  // point in the order of their sources, so they cross as little as they can.
  const pos = (id: string) => rnodes.get(id)!;
  const laid: RiverBand[] = [];
  const outOff = new Map<string, number>();
  const inOff = new Map<string, number>();
  const ordered = [...bands].sort((a, b) => pos(a.source).y - pos(b.source).y || pos(a.target).y - pos(b.target).y);
  for (const b of [...ordered].sort((a, c) => pos(a.source).y - pos(c.source).y || pos(a.target).column - pos(c.target).column || pos(a.target).y - pos(c.target).y)) {
    const h = Math.max(minBand, Number(b.value) * scale);
    const so = outOff.get(b.source) ?? 0;
    outOff.set(b.source, so + h);
    laid.push({
      id: `${b.source}>${b.target}`,
      source: b.source,
      target: b.target,
      edges: b.edges,
      value: b.value,
      h,
      x0: pos(b.source).x + nodeWidth,
      x1: pos(b.target).x,
      y0: pos(b.source).y + so,
      y1: 0,
    });
  }
  for (const b of [...laid].sort((a, c) => pos(a.target).y - pos(c.target).y || pos(a.source).y - pos(c.source).y)) {
    const ti = inOff.get(b.target) ?? 0;
    inOff.set(b.target, ti + b.h);
    b.y1 = pos(b.target).y + ti;
  }
  const height = Math.max(0, ...[...rnodes.values()].map((r) => r.y + r.h));
  return { width: size.width, height, nodes: [...rnodes.values()], bands: laid, columns, skipped };
}

/** A band's shape: a ribbon from (x0, y0) to (x1, y1), `h` thick, curving between columns. */
export function bandPath(b: RiverBand): string {
  const mid = (b.x0 + b.x1) / 2;
  const f = (n: number) => Math.round(n * 10) / 10;
  return [
    `M${f(b.x0)} ${f(b.y0)}`,
    `C${f(mid)} ${f(b.y0)} ${f(mid)} ${f(b.y1)} ${f(b.x1)} ${f(b.y1)}`,
    `L${f(b.x1)} ${f(b.y1 + b.h)}`,
    `C${f(mid)} ${f(b.y1 + b.h)} ${f(mid)} ${f(b.y0 + b.h)} ${f(b.x0)} ${f(b.y0 + b.h)}`,
    "Z",
  ].join(" ");
}
