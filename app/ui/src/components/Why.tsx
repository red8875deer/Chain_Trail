// "Why am I seeing this?" (ADR-0036 stage 4): a closed box under a verdict that says which
// rule made it, how that rule decides (its thresholds, as the code has them), what it found
// here, the records it rests on, and what it does not establish.

import { useContext } from "react";
import { entryForRule } from "../lib/glossary";
import { useAdvanced } from "../lib/level";
import { type Trace, txHref } from "../lib/model";
import { type Reason, type Rule, type WhyRecord, rulesVersionNote, sectionText } from "../lib/rules";
import { StatusContext } from "./Advanced";
import { Id } from "./bits";
import { Term } from "./Term";
import { Tested } from "./Tested";

/** A rule's heading: its name and where its method is written down; in Advanced view its id
 * (and the narrower id the engine wrote on the claim, when there is one). */
export function RuleHeading({ rule, heuristic, as: H = "h4" }: { rule: Rule; heuristic?: string; as?: "h3" | "h4" }) {
  const advanced = useAdvanced();
  return (
    <H>
      {rule.name}{" "}
      <span className="muted small">
        · method: {sectionText(rule)}
        {advanced && (
          <>
            {" "}
            · rule id <code className="rule-id">{rule.id}</code>
            {heuristic && (
              <>
                {" "}
                (written as <code className="rule-id">{heuristic}</code>)
              </>
            )}
          </>
        )}
      </span>
    </H>
  );
}

/** How a rule decides and what it does not establish, as the engine's list has them. */
export function RuleMethod({ rule }: { rule: Rule }) {
  return (
    <>
      <p className="why-label">How it decides</p>
      <ul className="evidence">
        {rule.thresholds.map((s, i) => (
          <li key={i}>{s}</li>
        ))}
      </ul>
      <p className="why-label">What it does not establish</p>
      <p>{rule.limits}</p>
    </>
  );
}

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
  const status = useContext(StatusContext);
  if (reasons.length === 0) return null;
  const terms = reasons.map((r) => entryForRule(r.rule.id)).filter((e, i, all) => e && all.indexOf(e) === i);
  // A trace made by another version (a saved one, reopened later) was decided by that version's rules.
  const version = trace && status ? rulesVersionNote(trace.source.view.data?.app_version, status.version) : null;
  return (
    <details className="why">
      <summary>Why am I seeing this?</summary>
      {reasons.map(({ rule, signals, note, heuristic }) => (
        <section key={rule.id} className="why-rule" aria-label={rule.name}>
          <RuleHeading rule={rule} heuristic={heuristic} />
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
          <RuleMethod rule={rule} />
          <Tested rule={rule} />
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
      {version && <p className="muted small why-version">{version}</p>}
      {terms.length > 0 && (
        <p className="why-terms">
          In the glossary:{" "}
          {terms.map((e, i) => (
            <span key={e!.id}>
              {i > 0 && ", "}
              <Term id={e!.id} />
            </span>
          ))}
        </p>
      )}
    </details>
  );
}
