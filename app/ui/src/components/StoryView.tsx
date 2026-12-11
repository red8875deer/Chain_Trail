// The story view (ADR-0041): the trace told in plain words. The short answer (where the traced
// funds ended up), the route to the chosen end step by step with how each step is known, the end
// and what can be done next, and what the trace establishes and what it does not. The words come
// from lib/story.ts; this file only lays them out.

import { useId } from "react";
import { formatShare, formatUnits, formatUtcDate } from "../lib/format";
import { nodeForLead } from "../lib/graph";
import { type Trace, txHref } from "../lib/model";
import { href } from "../lib/route";
import { type StepBasis, type StoryStep, basisText, storyAnswer, storyRoute } from "../lib/story";
import { Amount, Basis, Id, Meter } from "./bits";
import { nextTrace } from "./DetailsPanel";

function StepBadge({ basis }: { basis: StepBasis }) {
  const cls = basis.kind === "fact" ? "fact" : "inference";
  return (
    <span className="story-badges">
      <span className={`basis ${cls}`}>{basisText(basis)}</span>
      {basis.kind === "inferred" && <Meter confidence={basis.confidence} />}
    </span>
  );
}

function Step({ trace, step, index }: { trace: Trace; step: StoryStep; index: number }) {
  const exact = `${formatUnits(step.amount, step.asset.decimals)} ${step.asset.symbol}`;
  return (
    <li className="story-step">
      <span className="story-num" aria-hidden="true">
        {index + 1}
      </span>
      <div className="story-step-body">
        {step.rest && <p className="story-rest">{step.rest}</p>}
        <p className="story-text" title={`Exact amount: ${exact}`}>
          {step.text}
        </p>
        <div className="story-meta">
          {step.time !== null && <span className="muted small">{formatUtcDate(step.time)}</span>}
          <StepBadge basis={step.basis} />
          {step.rows.length === 1 ? (
            <span className="small">
              Transaction <Id value={step.rows[0]!.txid} short href={txHref(trace, step.rows[0]!.txid)} copy={false} />
            </span>
          ) : (
            <details className="story-transfers">
              <summary className="small">The {step.rows.length} transfers</summary>
              <ol>
                {step.rows.map((r) => (
                  <li key={r.edge} className="small">
                    {r.time !== null ? `${formatUtcDate(r.time)}: ` : ""}
                    <Amount units={r.amount} asset={r.asset} />{" "}
                    in <Id value={r.txid} short href={txHref(trace, r.txid)} copy={false} />
                  </li>
                ))}
              </ol>
            </details>
          )}
        </div>
      </div>
    </li>
  );
}

export function StoryView({
  trace,
  lead: chosen,
  onChooseLead,
  onShowRoute,
}: {
  trace: Trace;
  /** The lead whose route is told (null: the first of the short answer). */
  lead: number | null;
  onChooseLead: (lead: number) => void;
  /** Absent at the Standard level, which has no Route tab. */
  onShowRoute?: () => void;
}) {
  const t = trace;
  const answerHead = useId();
  const routeHead = useId();
  const answer = storyAnswer(t);
  const leadIndex = chosen ?? answer.outcomes[0]?.leads[0] ?? null;
  const story = leadIndex !== null ? storyRoute(t, leadIndex) : null;
  const lead = leadIndex !== null ? t.leads[leadIndex] : undefined;
  const node = leadIndex !== null ? nodeForLead(t, leadIndex) : undefined;
  const next = node && lead ? nextTrace(t, node, lead) : null;
  const forward = t.direction === "forward";

  return (
    <div className="story-view">
      <section className="story-answer" aria-labelledby={answerHead}>
        <h2 id={answerHead} className="story-kicker">
          The short answer
        </h2>
        <p className="story-headline">{answer.headline}</p>
        <ul className="story-outcomes">
          {answer.outcomes.map((o) => {
            const on = leadIndex !== null && o.leads.includes(leadIndex);
            return (
              <li key={o.group}>
                <button
                  type="button"
                  className={`story-outcome${on ? " on" : ""}`}
                  aria-pressed={on}
                  onClick={() => onChooseLead(o.leads[0]!)}
                  title={`Tell the route to the largest of these ${o.leads.length === 1 ? "ends" : `${o.leads.length} ends`}`}
                >
                  <span className="story-share">{formatShare(o.equiv, answer.total)}</span>
                  <span className="story-outcome-text">
                    <strong>{o.label}</strong>
                    <span className="muted small">
                      {" · "}
                      {o.names.join("; ")}
                      {o.leads.length > o.names.length ? ` (${o.leads.length} ends)` : ""}
                    </span>
                  </span>
                </button>
              </li>
            );
          })}
          {answer.rest > 0n && (
            <li className="story-outcome story-outcome-rest">
              <span className="story-share">{formatShare(answer.rest, answer.total)}</span>
              <span className="story-outcome-text muted">Fees and amounts too small to follow.</span>
            </li>
          )}
        </ul>
      </section>

      {story && lead && (
        <section className="story-route" aria-labelledby={routeHead}>
          <div className="story-route-main">
            <h2 id={routeHead} className="story-kicker">
              {forward ? "How the funds got to this end" : "Where these funds came from"}
            </h2>
            <p className="muted">{story.intro}</p>
            <ol className="story-steps">
              {story.steps.map((s, i) => (
                <Step key={s.rows[0]!.edge} trace={t} step={s} index={i} />
              ))}
              <li className="story-step story-end">
                <span className="story-num" aria-hidden="true">
                  <svg width="14" height="14" viewBox="0 0 14 14">
                    <path d="M3 2 V12 M3 2 H11 L9 5 L11 8 H3" fill="none" stroke="currentColor" strokeWidth="1.6" />
                  </svg>
                </span>
                <div className="story-step-body">
                  <p className="story-text">
                    <strong>
                      {story.end.kind}: {story.end.title}
                    </strong>
                  </p>
                  <p className="story-end-amount">
                    <Amount units={story.end.amount} asset={story.end.asset} /> <span className="muted">· {story.end.share} of the traced amount</span>
                  </p>
                  <div className="story-meta">
                    <Basis claim={lead.claim} term />
                    <Meter confidence={story.end.confidence} term />
                  </div>
                  <p>{story.end.meaning}</p>
                  <div className="story-actions">
                    {next && (
                      <a className="btn primary" href={href(next.route)} title={next.caution}>
                        {next.label}
                      </a>
                    )}
                    {onShowRoute && (
                      <button type="button" className="btn" onClick={onShowRoute}>
                        See every transfer in the Route table
                      </button>
                    )}
                  </div>
                </div>
              </li>
            </ol>
          </div>
          <aside className="story-knowledge" aria-label="What this establishes">
            <div className="story-known">
              <h3>Known from the blockchain</h3>
              <ul>
                {story.known.map((k) => (
                  <li key={k}>{k}</li>
                ))}
              </ul>
            </div>
            <div className="story-unknown">
              <h3>Not known from this trace</h3>
              <ul>
                {story.notKnown.map((k) => (
                  <li key={k}>{k}</li>
                ))}
              </ul>
            </div>
          </aside>
        </section>
      )}
    </div>
  );
}
