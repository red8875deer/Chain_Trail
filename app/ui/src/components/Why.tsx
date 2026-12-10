// "Why am I seeing this?" (ADR-0036 stage 4): a closed box under a verdict that says which
// rule made it, how that rule decides (its thresholds, as the code has them), what it found
// here, the records it rests on, and what it does not establish.

import { type Trace, txHref } from "../lib/model";
import { type Reason, type WhyRecord, sectionText } from "../lib/rules";
import { Id } from "./bits";

export function Why({
  trace,
  reasons,
  records = [],
  route = 0,
}: {
  /** The trace the records are in (their links open its chain's transaction pages). */
  trace?: Trace;
  reasons: Reason[];
  records?: WhyRecord[];
  /** Transactions on the lead's route, listed under "Route in time". */
  route?: number;
}) {
  if (reasons.length === 0) return null;
  return (
    <details className="why">
      <summary>Why am I seeing this?</summary>
      {reasons.map(({ rule, signals, note }) => (
        <section key={rule.id} className="why-rule" aria-label={rule.name}>
          <h4>
            {rule.name} <span className="muted small">· method: {sectionText(rule)}</span>
          </h4>
          <p>{rule.detects}</p>
          {signals && signals.length > 0 && (
            <>
              <p className="why-label">What it found here</p>
              <ul className="evidence">
                {signals.map((s, i) => (
                  <li key={i}>{s}</li>
                ))}
              </ul>
            </>
          )}
          {note && <p className="muted">{note}</p>}
          <p className="why-label">How it decides</p>
          <ul className="evidence">
            {rule.thresholds.map((s, i) => (
              <li key={i}>{s}</li>
            ))}
          </ul>
          <p className="why-label">What it does not establish</p>
          <p>{rule.limits}</p>
        </section>
      ))}
      {(records.length > 0 || route > 1) && (
        <section className="why-rule" aria-label="Records">
          <p className="why-label">Records it rests on</p>
          <ul className="evidence">
            {records.map((r) => (
              <li key={`${r.label}-${r.id}`}>
                {r.label}: <Id value={r.id} short href={trace ? txHref(trace, r.id) : undefined} copy={false} />
              </li>
            ))}
            {route > 1 && <li>The {route} transactions from the start, listed under "Route in time".</li>}
          </ul>
        </section>
      )}
    </details>
  );
}
