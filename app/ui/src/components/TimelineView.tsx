// The timeline (ADR-0041 point 8): when the money moved on the route to the chosen lead. One
// lane per point of the route, a bar for how long the funds sat there, a mark for each transfer.
// The layout is lib/timeline.ts; this file draws it. A mark is a button that selects the transfer
// (the details panel shows it, as from the graph or the Route table).

import { useMemo } from "react";
import { formatUnitsShort, formatUtc, formatUtcDate } from "../lib/format";
import { nodeStyleKey } from "../lib/meaning";
import type { Trace } from "../lib/model";
import { storyAnswer, duration } from "../lib/story";
import { timelineLayout } from "../lib/timeline";
import { useWidth } from "./RiverView";

const NAMES = 210;
const LANE = 40;
const AXIS = 54;
const PAD_X = 18;
/** Dates on the axis closer than this are not all written: the first of them is. */
const TICK_ROOM = 120;

export function TimelineView({
  trace,
  lead: chosen,
  selected,
  onSelect,
  compact = false,
}: {
  trace: Trace;
  lead: number | null;
  selected: Set<string>;
  onSelect: (edge: string) => void;
  /** Under the graph: the explanation left out (the Timeline tab has it). */
  compact?: boolean;
}) {
  const [box, width] = useWidth(900);
  const lead = chosen ?? storyAnswer(trace).outcomes[0]?.leads[0] ?? null;
  const inner = Math.max(width - NAMES - 2 * PAD_X, 200);
  const tl = useMemo(() => (lead === null ? null : timelineLayout(trace, lead, inner)), [trace, lead, inner]);
  const byId = useMemo(() => new Map(trace.graph.nodes.map((n) => [n.id, n])), [trace]);
  if (lead === null || !tl) return <p className="timeline muted">No lead to show.</p>;
  const l = trace.leads[lead]!;
  const height = tl.lanes.length * LANE + AXIS;
  const laneY = (i: number) => i * LANE + LANE / 2;

  // Dates written on the axis, at least TICK_ROOM apart.
  const written: { time: number; x: number }[] = [];
  for (const t of tl.ticks) {
    const prev = written[written.length - 1];
    if (!prev || (t.x - prev.x >= TICK_ROOM && formatUtcDate(t.time) !== formatUtcDate(prev.time))) written.push(t);
  }

  return (
    <div className="timeline">
      <div className="timeline-head">
        <h2 className="story-kicker">When the money moved</h2>
        <p className="timeline-lead">
          On the way to <strong>{l.title}</strong>: {tl.summary}
        </p>
        {compact ? (
          <p className="muted small">Not to scale: long waits are shortened and written on the axis.</p>
        ) : (
          <p className="muted small">
            Time runs left to right but is not to scale: long waits are shortened and written on the axis. Choose another lead in
            the results to see its timeline; choose a transfer to see its details.
          </p>
        )}
      </div>
      <div className="timeline-box" ref={box}>
        <svg className="timeline-svg" width={width} height={height} viewBox={`0 0 ${width} ${height}`} role="group" aria-label="Timeline of the route">
          {tl.lanes.map((ln, i) => {
            const n = byId.get(ln.node);
            const color = n ? `var(--n-${nodeStyleKey(n)})` : "var(--muted)";
            const held = ln.arrive !== null && ln.leave !== null && ln.leave > ln.arrive ? duration(ln.leave - ln.arrive) : null;
            return (
              <g key={ln.node} className={i % 2 ? "timeline-lane odd" : "timeline-lane"}>
                <rect className="timeline-stripe" x={0} y={i * LANE} width={width} height={LANE} />
                <text x={NAMES - 10} y={laneY(i)} dy="0.35em" textAnchor="end" className="timeline-name">
                  {ln.name.length > 28 ? `${ln.name.slice(0, 27)}…` : ln.name}
                  <title>{ln.name}</title>
                </text>
                <g transform={`translate(${NAMES + PAD_X} 0)`}>
                  <rect
                    className={ln.end ? "timeline-bar end" : "timeline-bar"}
                    x={ln.x0}
                    y={laneY(i) - 5}
                    width={Math.max(ln.x1 - ln.x0, 3)}
                    height={10}
                    rx={5}
                    style={{ fill: color }}
                  >
                    <title>
                      {ln.end
                        ? `${l.title}${ln.arrive !== null ? ` since ${formatUtc(ln.arrive)}` : ""}`
                        : held
                          ? `The funds sat here ${held}`
                          : "Passed through"}
                    </title>
                  </rect>
                  {held && ln.x1 - ln.x0 > 70 && (
                    <text x={(ln.x0 + ln.x1) / 2} y={laneY(i) - 9} textAnchor="middle" className="timeline-held">
                      {held}
                    </text>
                  )}
                  {ln.end && (
                    <text
                      x={ln.x0 > inner - 160 ? ln.x0 - 10 : ln.x0 + 8}
                      y={ln.x0 > inner - 160 ? laneY(i) : laneY(i) - 9}
                      dy={ln.x0 > inner - 160 ? "0.35em" : undefined}
                      textAnchor={ln.x0 > inner - 160 ? "end" : "start"}
                      className="timeline-held"
                    >
                      {l.title}
                    </text>
                  )}
                </g>
              </g>
            );
          })}
          <g transform={`translate(${NAMES + PAD_X} 0)`}>
            {tl.marks.map((m) => {
              const on = selected.has(m.row.edge);
              const y0 = laneY(m.from);
              const y1 = laneY(m.to);
              const what = `${formatUnitsShort(m.row.amount, m.row.asset.decimals)} ${m.row.asset.symbol}, ${formatUtc(m.row.time)}`;
              return (
                <g
                  key={m.row.edge}
                  className={on ? "timeline-mark on" : "timeline-mark"}
                  role="button"
                  tabIndex={0}
                  aria-pressed={on}
                  aria-label={`Transfer of ${what}`}
                  onClick={() => onSelect(m.row.edge)}
                  onKeyDown={(e) => {
                    if (e.key === "Enter" || e.key === " ") {
                      e.preventDefault();
                      onSelect(m.row.edge);
                    }
                  }}
                >
                  <title>{what}</title>
                  <rect className="timeline-hit" x={m.x - 8} y={Math.min(y0, y1) - 8} width={16} height={Math.abs(y1 - y0) + 16} />
                  <line x1={m.x} x2={m.x} y1={y0} y2={y1} />
                  <circle cx={m.x} cy={y0} r={4} />
                  <circle cx={m.x} cy={y1} r={4} />
                </g>
              );
            })}
            <g className="timeline-axis" transform={`translate(0 ${tl.lanes.length * LANE + 14})`}>
              <line x1={0} x2={inner} y1={0} y2={0} />
              {tl.gaps.map((g) => (
                <g key={`${g.x0}-${g.x1}`}>
                  <line className="timeline-gap" x1={g.x0 + 4} x2={g.x1 - 4} y1={0} y2={0} />
                  {g.x1 - g.x0 > 50 && (
                    <text x={(g.x0 + g.x1) / 2} y={-5} textAnchor="middle" className="timeline-gap-text">
                      {g.text}
                    </text>
                  )}
                </g>
              ))}
              {tl.ticks.map((t) => (
                <line key={t.time} x1={t.x} x2={t.x} y1={-4} y2={4} />
              ))}
              {written.map((t, i) => (
                <text key={t.time} x={t.x} y={22} textAnchor={i === 0 ? "start" : t.x > inner - 40 ? "end" : "middle"} className="timeline-date">
                  {formatUtcDate(t.time)}
                </text>
              ))}
            </g>
          </g>
        </svg>
      </div>
      {tl.undated > 0 && (
        <p className="muted small">
          {tl.undated} {tl.undated === 1 ? "transfer has" : "transfers have"} no time in the report and {tl.undated === 1 ? "is" : "are"}{" "}
          not drawn; the Route table lists {tl.undated === 1 ? "it" : "them"}.
        </p>
      )}
    </div>
  );
}
