import { isEvm } from "../lib/assets";
import { useState } from "react";
import type { Verification } from "../api/types";
import { SEVERITY_NAMES, VERIFICATION_GUIDE, tallies, verdict, whenAndWhere } from "../lib/verification";
import { href } from "../lib/route";
import { Term } from "./Term";
import { KeySetup } from "./KeySetup";

/** Findings shown before "Show all". */
const SHOW = 12;

/** The outcome of "Verify facts" on a trace: the verdict first, then what was checked, the
 * gaps and every finding. */
export function VerifyPanel({ v }: { v: Verification }) {
  const [all, setAll] = useState(false);
  const d = verdict(v);
  const shown = all ? v.findings : v.findings.slice(0, SHOW);
  const noKey = isEvm(v.chain) && v.gaps.some((g) => g.includes("Alchemy key"));
  const noInfura = isEvm(v.chain) && v.gaps.some((g) => g.includes("Infura key"));
  return (
    <section className={`verify-panel verify-${d.kind}`} aria-label="Verification of the facts" role="status">
      <h3>{d.title}</h3>
      <p className="small">{d.text}</p>
      <dl className="verify-tallies small">
        {tallies(v).map((t) => (
          <div key={t.label}>
            <dt>{t.label}</dt>
            <dd>{t.text}</dd>
          </div>
        ))}
      </dl>
      {v.gaps.length > 0 && (
        <div className="small">
          <strong>Not checked yet:</strong>
          <ul className="evidence">
            {v.gaps.map((g) => (
              <li key={g}>{g}</li>
            ))}
          </ul>
          {noKey && (
            <p className="small">
              <a href={href({ page: "settings" })}>Add a free Alchemy key in Settings</a> to check Ethereum facts of any age.
            </p>
          )}
          {noInfura && (
            // The second source's key, set up in place (ADR-0042); then Verify facts again.
            <details className="key-setup-offer">
              <summary>Add the free Infura key now, then verify again</summary>
              <KeySetup which="infura" title="Set up the Infura key" />
            </details>
          )}
        </div>
      )}
      {v.findings.length > 0 && (
        <div className="small">
          <strong>Findings ({v.findings.length}):</strong>
          <ul className="verify-findings">
            {shown.map((f, i) => (
              <li key={`${f.subject}-${i}`} className={`finding-${f.severity}`}>
                <span className="finding-kind">{SEVERITY_NAMES[f.severity]}</span>{" "}
                <span className="mono">{f.subject}</span>: {f.detail}
              </li>
            ))}
          </ul>
          {v.findings.length > SHOW && (
            <button type="button" className="btn small" onClick={() => setAll(!all)}>
              {all ? "Show fewer" : `Show all ${v.findings.length}`}
            </button>
          )}
        </div>
      )}
      <p className="muted small">{whenAndWhere(v)}</p>
      <details className="small">
        <summary>What the words mean</summary>
        <p>{VERIFICATION_GUIDE}</p>
        <p>
          <Term id="verification">Verification</Term> covers the on-chain facts the trace read. It does not raise the{" "}
          <Term id="confidence">confidence</Term> of anything inferred or taken from a label.
        </p>
      </details>
    </section>
  );
}
