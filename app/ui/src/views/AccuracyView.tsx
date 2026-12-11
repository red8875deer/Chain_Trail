// "How accurate is ChainTrail?" (ADR-0040): facts and guesses apart, how the facts are checked,
// and how often each measured guess matched an independent source, in plain words. Every number
// comes from the tests that measured it (lib/errorRates.json, lib/factChecks.json). A link to
// one measurement (#/accuracy/<id>) opens the page at it.

import { useEffect } from "react";
import {
  type AccuracyItem,
  FACT_CHECKS,
  KINDS,
  NOT_A_PROMISE,
  NOT_MEASURED,
  accuracyItems,
  factBoundLine,
  factCheckLine,
  rateText,
} from "../lib/accuracy";
import { ruleById } from "../lib/rules";
import { href } from "../lib/route";

/** Right and wrong cases as a bar, with the counts in words beside it (never colour alone). */
export function OutcomeBar({ right, n }: { right: number; n: number }) {
  const pct = n > 0 ? (100 * right) / n : 0;
  return (
    <div className="acc-bar" role="img" aria-label={`${right} of ${n} as the source says, ${n - right} not`}>
      <span className="acc-bar-right" style={{ width: `${pct}%` }} />
      <span className="acc-bar-wrong" style={{ width: `${100 - pct}%` }} />
    </div>
  );
}

/** The measurement's own text, with its `code` spans set as code. */
function Text({ text }: { text: string }) {
  return (
    <>
      {text.split("`").map((part, i) => (i % 2 === 1 ? <code key={i}>{part}</code> : part))}
    </>
  );
}

function Measured({ item, current }: { item: AccuracyItem; current: boolean }) {
  const { row, plain, right, outcome } = item;
  const rules = plain.rules.map(ruleById).filter((r) => r !== undefined);
  return (
    <article id={`acc-${row.id}`} className={`acc-row${current ? " current" : ""}`} aria-labelledby={`acc-${row.id}-ask`} tabIndex={-1}>
      <h3 id={`acc-${row.id}-ask`}>
        <a href={href({ page: "accuracy", row: row.id })}>{plain.ask}</a>
      </h3>
      <p className="acc-cases">{plain.cases}</p>
      <div className="acc-outcome">
        <OutcomeBar right={right} n={row.n} />
        <p>
          <strong>{outcome}</strong>
        </p>
      </div>
      <dl className="acc-facts">
        <dt>If it gets this wrong</dt>
        <dd>{plain.ifWrong}</dd>
        <dt>What this test does not show</dt>
        <dd>{plain.caveat}</dd>
        <dt>Percentage</dt>
        <dd>{rateText(row)}</dd>
        {rules.length > 0 && (
          <>
            <dt>Rules it measures</dt>
            <dd>{rules.map((r) => r.name).join(", ")}</dd>
          </>
        )}
      </dl>
      <details className="acc-detail" open={current}>
        <summary>The full measurement</summary>
        <dl>
          <dt>Decision, and what an error does</dt>
          <dd>
            <Text text={row.decision} />
          </dd>
          <dt>Question</dt>
          <dd>
            <Text text={row.question} />
          </dd>
          <dt>Cases</dt>
          <dd>
            <Text text={row.cases} />
          </dd>
          <dt>Truth source and its limits</dt>
          <dd>
            <Text text={row.truth} />
          </dd>
          <dt>Result</dt>
          <dd>
            <Text text={row.result} />
          </dd>
          <dt>Rate</dt>
          <dd>
            <Text text={row.rate_text} />
          </dd>
          <dt>Not covered</dt>
          <dd>
            <Text text={row.not_covered} />
          </dd>
        </dl>
      </details>
    </article>
  );
}

export function AccuracyView({ row }: { row?: string }) {
  const items = accuracyItems();
  const known = row !== undefined && items.some((x) => x.row.id === row);
  const sampled = FACT_CHECKS.filter((s) => s.sampled);
  const total = FACT_CHECKS.reduce((a, s) => a + s.traces, 0);
  const bounds = FACT_CHECKS.map(factBoundLine).filter((x): x is string => x !== null);

  useEffect(() => {
    if (!known) return;
    const el = document.getElementById(`acc-${row}`);
    el?.scrollIntoView({ block: "start" });
    el?.focus({ preventScroll: true });
  }, [row, known]);

  return (
    <div className="page">
      <div className="page-inner accuracy">
        <header className="acc-head">
          <h1>How accurate is ChainTrail?</h1>
          <p className="muted">
            A tracing tool is only useful if you can tell what it knows from what it guesses. ChainTrail keeps the two
            apart, checks its facts against independent sources, and publishes how often its guesses matched the truth,
            including where they did not.
          </p>
          {row !== undefined && !known && (
            <p className="small" role="note">
              There is no measurement “{row}”. Everything measured is below.
            </p>
          )}
        </header>

        <section className="panel acc-section" aria-labelledby="acc-kinds">
          <h2 id="acc-kinds">Facts and guesses are marked apart</h2>
          <p>Every lead, amount and name in a trace carries one of these marks:</p>
          <ul className="acc-kinds">
            {KINDS.map((k) => (
              <li key={k.kind}>
                <span className={`basis ${k.kind}`}>{k.badge}</span>
                <span>{k.text}</span>
              </li>
            ))}
          </ul>
          <p className="small muted">
            Amounts are marked too. Where the traced funds were mixed with other money, the amount is an allocation (a
            share worked out by the trace's rule), not an on-chain fact. Under any guess, "Why am I seeing this?" shows
            the rule that made it and what it does not establish.{" "}
            <a href={href({ page: "glossary", term: "confidence" })}>What the confidence levels mean</a>.
          </p>
        </section>

        <section className="panel acc-section" aria-labelledby="acc-facts">
          <h2 id="acc-facts">Facts are checked against independent sources</h2>
          <p>
            {total} recorded traces were checked fact by fact by a separate checker with its own request and reading code,
            which reads the chain from other sources than the tracer. For Bitcoin it rebuilds each transaction from its raw data and
            checks the block's proof and two independent block explorers. For Ethereum and Tron it asks a second data
            provider. A trace with any wrong or unconfirmed fact was not let into the set.
          </p>
          <ul className="acc-sets">
            {FACT_CHECKS.map((s) => (
              <li key={s.set}>{factCheckLine(s)}</li>
            ))}
          </ul>
          <p>
            <strong>Before every release, all of them are checked again, live. One wrong fact stops the release.</strong>{" "}
            The reports these traces give are also compared with a second tracer written only from the published method,
            so a mistake in the code shows up as a disagreement.
          </p>
          {bounds.length > 0 && (
            <p className="small muted">
              What a passed check means, with 95% confidence: {bounds.join("; ")}. This covers short traces like the{" "}
              {sampled.reduce((a, s) => a + s.traces, 0)} sampled ones, with labels off; longer traces and the
              label rules are outside it.
            </p>
          )}
          <p className="small muted">
            You can run the same kind of check on your own trace: "Verify facts" on a trace asks independent sources
            about every fact in it.
          </p>
        </section>

        <section className="panel acc-section" aria-labelledby="acc-guesses">
          <h2 id="acc-guesses">How often its guesses matched the truth</h2>
          <p>
            Some decisions were tested on wallets whose owner an independent source names: a court filing, an exchange's
            own list, a mixer's source code. Each test below says what came out, what a wrong answer does to a trace,
            and what the test cannot show.
          </p>
          <p className="small acc-promise" role="note">
            {NOT_A_PROMISE}
          </p>
          {items.map((x) => (
            <Measured key={x.row.id} item={x} current={known && x.row.id === row} />
          ))}
        </section>

        <section className="panel acc-section" aria-labelledby="acc-not">
          <h2 id="acc-not">Not measured yet</h2>
          <p>
            For these decisions no allowed source was found to test against, so nothing is known about how often they
            are wrong beyond the rule itself. The app still marks every one of them as a guess.
          </p>
          <dl className="acc-not">
            {NOT_MEASURED.map((m) => (
              <div key={m.decision}>
                <dt>{m.decision}</dt>
                <dd>
                  <Text text={m.why} />
                </dd>
              </div>
            ))}
          </dl>
        </section>

        <p className="small muted">
          The full method and every case are in the ChainTrail source: docs/TRACING.md, "Measured error rates", and the
          data behind it in crates/ct-verify/tests/error_rates/. The numbers on this page are generated from the same
          tests, so they cannot drift from what was measured.
        </p>
      </div>
    </div>
  );
}
