// The money river (ADR-0041, "The money river"): the trace as bands as wide as the share of the
// traced amount they carry, so where most of the money went is seen at a glance. The layout is
// lib/river.ts; this file draws it. A point where a lead ends is a button that chooses the lead;
// the chosen lead's way is drawn in amber.

import { useEffect, useMemo, useRef, useState } from "react";
import { formatShare, formatUnits } from "../lib/format";
import { leadPath } from "../lib/graph";
import { NODE_STYLES, leadKindName } from "../lib/meaning";
import { type Trace, isAllocated } from "../lib/model";
import { type RiverNode, bandPath, riverLayout } from "../lib/river";

/** Room for the names beside the points: left of the first column, right of the last. */
const LEFT_ROOM = 190;
const RIGHT_ROOM = 200;
/** Roughly the width of one character of a label, to shorten names to the room between columns. */
const CHAR = 7;
const NODE_WIDTH = 12;
const PAD_Y = 16;

/** The width of the element `ref` is put on, followed as it changes. */
export function useWidth(fallback: number) {
  const ref = useRef<HTMLDivElement>(null);
  const [width, setWidth] = useState(fallback);
  useEffect(() => {
    const el = ref.current;
    if (!el || typeof ResizeObserver === "undefined") return;
    const ro = new ResizeObserver(([entry]) => {
      if (entry) setWidth(Math.round(entry.contentRect.width));
    });
    ro.observe(el);
    return () => ro.disconnect();
  }, []);
  return [ref, width] as const;
}

export function RiverView({ trace, lead, onChooseLead }: { trace: Trace; lead: number | null; onChooseLead: (i: number) => void }) {
  const [box, width] = useWidth(900);
  const inner = Math.max(width - LEFT_ROOM - RIGHT_ROOM, 240);
  const height = Math.max(280, Math.min(640, 70 * Math.max(...countPerColumn(trace))));
  const river = useMemo(() => riverLayout(trace, { width: inner, height, nodeWidth: NODE_WIDTH }), [trace, inner, height]);
  const path = useMemo(() => (lead === null ? null : leadPath(trace, lead)), [trace, lead]);
  const total = trace.seedAmount;
  const asset = trace.seedAsset;
  const amount = (v: bigint) => `${formatUnits(v, asset.decimals)} ${asset.symbol}`;
  const onPath = (edges: string[]) => !!path && edges.some((e) => path.edges.has(e));
  const nodeOnPath = (n: RiverNode) => !!path && n.members.some((m) => path.nodes.has(m));
  const merged = river.nodes.filter((n) => n.style === "other").reduce((s, n) => s + n.members.length, 0);
  const allocated = trace.leads.some((l) => isAllocated(trace, l));
  const styles = [...new Set(river.nodes.map((n) => n.style))].filter((s) => s !== "other");
  const last = river.columns - 1;
  // Between columns a label has the room up to the next column; the first and last have their margins.
  const between = last > 0 ? inner / last - NODE_WIDTH - 12 : RIGHT_ROOM;
  const room = (n: RiverNode) => (n.column === last ? RIGHT_ROOM - 12 : n.column === 0 && last > 0 ? LEFT_ROOM - 12 : between);

  const describe = (n: RiverNode) => {
    const share = formatShare(n.value, total);
    if (n.style === "other") return `Smaller flows: ${n.members.length} points, ${share} of the traced amount together`;
    const l = n.lead !== null ? trace.leads[n.lead] : undefined;
    const kind = l ? `, ${leadKindName(l.kind).toLowerCase()}` : "";
    return `${n.name}${kind}: ${share} of the traced amount (${amount(n.value)})`;
  };

  return (
    <div className="river">
      <p className="river-intro">
        Each band is as wide as the share of the traced {asset.symbol} it carries. The money flows from left to right
        {trace.direction === "backward" ? ", from where it came from to the start of the trace" : ", from the start of the trace"}
        . Choose a point where a lead ends to follow it.
      </p>
      <div className="river-box" ref={box}>
        <svg
          className="river-svg"
          width={width}
          height={river.height + 2 * PAD_Y}
          viewBox={`0 0 ${width} ${river.height + 2 * PAD_Y}`}
          role="group"
          aria-label="Money river"
        >
          <g transform={`translate(${LEFT_ROOM} ${PAD_Y})`}>
            <g className="river-bands">
              {river.bands.map((b) => (
                <path key={b.id} d={bandPath(b)} className={onPath(b.edges) ? "river-band on" : "river-band"}>
                  <title>{`${formatShare(b.value, total)} of the traced amount (${amount(b.value)})`}</title>
                </path>
              ))}
            </g>
            {river.nodes.map((n) => {
              const chosen = n.lead !== null && n.lead === lead;
              const left = n.column === 0 && last > 0;
              const cls = ["river-node", n.style === "other" ? "other" : "", nodeOnPath(n) ? "on" : "", chosen ? "chosen" : ""].join(" ").trim();
              const label = (
                <text
                  x={left ? n.x - 6 : n.x + NODE_WIDTH + 6}
                  y={n.y + n.h / 2}
                  dy="0.35em"
                  textAnchor={left ? "end" : "start"}
                  className="river-label"
                >
                  {labelText(n, room(n), formatShare(n.value, total))}
                </text>
              );
              const rect = (
                <rect
                  x={n.x}
                  y={n.y}
                  width={NODE_WIDTH}
                  height={Math.max(n.h, 2)}
                  rx={2}
                  style={{ fill: n.style === "other" ? "var(--muted)" : `var(--n-${n.style})` }}
                />
              );
              if (n.lead === null)
                return (
                  <g key={n.id} className={cls}>
                    <title>{describe(n)}</title>
                    {rect}
                    {label}
                  </g>
                );
              const i = n.lead;
              return (
                <g
                  key={n.id}
                  className={`${cls} river-choose`}
                  role="button"
                  tabIndex={0}
                  aria-pressed={chosen}
                  aria-label={describe(n)}
                  onClick={() => onChooseLead(i)}
                  onKeyDown={(e) => {
                    if (e.key === "Enter" || e.key === " ") {
                      e.preventDefault();
                      onChooseLead(i);
                    }
                  }}
                >
                  <title>{describe(n)}</title>
                  <rect className="river-hit" x={n.x - 4} y={n.y - 4} width={NODE_WIDTH + 8} height={Math.max(n.h, 2) + 8} />
                  {rect}
                  {label}
                </g>
              );
            })}
          </g>
        </svg>
      </div>
      <ul className="river-legend" aria-label="Kinds of points">
        {styles.map((s) => (
          <li key={s}>
            <span className="swatch" style={{ background: `var(--n-${s})` }} aria-hidden="true" />
            {NODE_STYLES[s].name}
          </li>
        ))}
        {merged > 0 && (
          <li>
            <span className="swatch" style={{ background: "var(--muted)" }} aria-hidden="true" />
            Smaller flows
          </li>
        )}
        {path && (
          <li>
            <span className="swatch" style={{ background: "var(--amber)" }} aria-hidden="true" />
            The chosen lead's way
          </li>
        )}
      </ul>
      {(merged > 0 || river.skipped > 0 || allocated) && (
        <ul className="river-notes muted small">
          {merged > 0 && (
            <li>
              {merged} smaller {merged === 1 ? "point is" : "points are"} drawn together as "Smaller flows"; the Graph and Route
              views show each one.
            </li>
          )}
          {river.skipped > 0 && (
            <li>
              {river.skipped} {river.skipped === 1 ? "transfer goes" : "transfers go"} back to an earlier step and{" "}
              {river.skipped === 1 ? "is" : "are"} not drawn here; the Graph shows {river.skipped === 1 ? "it" : "them"}.
            </li>
          )}
          {allocated && (
            <li>
              Some widths come after mixing or a swap: they are the share the allocation rule gives, not coins known to be the
              same.
            </li>
          )}
        </ul>
      )}
    </div>
  );
}

/** The name and the share, shortened to the room there is: the share goes first when both do not fit. */
function labelText(n: RiverNode, room: number, share: string) {
  const chars = Math.floor(room / CHAR);
  const name = n.name.length > chars - share.length - 2 ? clip(n.name, chars - share.length - 2) : n.name;
  if (name.length < 4) return <tspan className="river-share">{chars >= share.length ? share : ""}</tspan>;
  return (
    <>
      {name}
      <tspan className="river-share">{`  ${share}`}</tspan>
    </>
  );
}

function clip(s: string, n: number) {
  return s.length > n ? `${s.slice(0, Math.max(n - 1, 0))}…` : s;
}

function countPerColumn(t: Trace): number[] {
  const c = new Map<number, number>();
  for (const n of t.graph.nodes) c.set(n.hop, (c.get(n.hop) ?? 0) + 1);
  return [...c.values()].map((v) => Math.min(v, 9));
}
