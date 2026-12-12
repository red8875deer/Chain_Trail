// The details of a cross-chain link (ADR-0036 stage 4c): a transfer into a bridge, who the
// bridge's record names on the other chain, and what that chain shows for it. Shown for the
// link's line and for the point it leads to.
//
// Everything here is what the report says about the transfer (lib/bridge.ts has the words for
// each part and how it is known); the status only sums it up.

import { rawExit } from "../lib/advanced";
import { CHAIN_NAMES } from "../lib/assets";
import { bridgeExitText, cap } from "../lib/bridge";
import { CROSS_MARKER, CROSS_MEANING, CROSS_NAMES, type CrossStatus, continueRoute } from "../lib/cross";
import { type MCrossRef, type MNode, type Trace, txHref } from "../lib/model";
import { href } from "../lib/route";
import { RawFields } from "./Advanced";
import { Amount, Id } from "./bits";
import { Term } from "./Term";

/** The marker a link's line carries, as a small picture (the same shapes as on the graph). */
export function CrossMark({ status }: { status: CrossStatus }) {
  const stroke = "var(--trail)";
  return (
    <svg width="34" height="14" viewBox="0 0 34 14" aria-hidden="true" className="cross-mark">
      <line x1="1" y1="7" x2="33" y2="7" stroke={stroke} strokeWidth="2" strokeDasharray="8 3 2 3" />
      {status === "arrived" && <polygon points="13,2 23,7 13,12" fill={stroke} stroke={stroke} strokeWidth="1" />}
      {status === "recorded" && <polygon points="13,2 23,7 13,12" fill="var(--surface)" stroke={stroke} strokeWidth="1.5" />}
      {status === "not_delivered" && <line x1="18" y1="1" x2="18" y2="13" stroke={stroke} strokeWidth="3" />}
      {status === "not_known" && <circle cx="18" cy="7" r="4.5" fill="var(--surface)" stroke={stroke} strokeWidth="1.5" />}
    </svg>
  );
}

export function CrossDetails({
  trace,
  node,
  only,
  onClose,
}: {
  trace: Trace;
  /** The point the link leads to. */
  node: MNode;
  /** One transfer's link (its line was selected); all of the point's otherwise. */
  only?: MCrossRef;
  onClose: () => void;
}) {
  const t = trace;
  const c = node.cross;
  if (!c) return null;
  const links = only ? [only] : c.links;
  const exits = links.flatMap((ref) => {
    const lead = t.leads[ref.lead];
    const exit = lead?.bridgeExits?.[ref.exit];
    return lead && exit ? [{ ref, lead, exit }] : [];
  });
  const first = exits[0];
  if (!first) return null;
  const total = exits.reduce((s, x) => s + x.exit.amount, 0n);
  return (
    <section className="details" aria-label="Selected cross-chain link">
      <div className="details-head">
        <h2>{CROSS_NAMES[c.status]}</h2>
        <button type="button" className="btn subtle" onClick={onClose}>
          Close
        </button>
      </div>
      {c.recipient && <Id value={c.recipient} />}
      <div className="lead-meta">
        <span className="cross-tag" title={`Drawn as a dash-dot line with a ${CROSS_MARKER[c.status]}`}>
          <CrossMark status={c.status} /> <Term id="cross-chain-link">Cross-chain link</Term>
        </span>
        {c.chain && <span>{CHAIN_NAMES[c.chain]}</span>}
      </div>
      <p>
        <Amount units={total} asset={first.exit.asset} />{" "}
        <span className="muted small">
          traced funds paid into {first.lead.title}
          {exits.length > 1 ? ` in ${exits.length} transfers` : ""}
        </span>
      </p>
      <p className="small">{CROSS_MEANING[c.status]}</p>
      {c.recipient && (
        <p className="small muted">
          The recipient is an address on the other chain, not on {CHAIN_NAMES[t.chain]}: an address written the same way here
          is not shown to have the same owner.
          {c.status === "recorded" && " Which chain the bridge leads to is the bridge contract's label, not an on-chain fact."}
        </p>
      )}
      {exits.map(({ ref, lead, exit }) => {
        const x = bridgeExitText(exit);
        const next = continueRoute(exit, lead.mixed_in);
        return (
          <div key={`${ref.lead}-${ref.exit}`} className="cross-exit">
            <p className="small">
              <strong>{x.kind}:</strong> {cap(x.headline)}
            </p>
            {next && exit.arrival?.status === "arrived" && (
              <div className="actions">
                <a
                  className="btn"
                  href={href(next)}
                  title="Start a forward trace on that chain at the recipient, with the traced part of the deposit"
                >
                  Continue on {CHAIN_NAMES[exit.arrival.chain]}
                </a>
              </div>
            )}
            <p className="small">
              Transfer into the bridge: <Amount units={exit.amount} asset={exit.asset} />
              {exit.amount < exit.transferAmount && (
                <>
                  {" "}
                  traced of <Amount units={exit.transferAmount} asset={exit.asset} />
                </>
              )}
              , transaction <Id value={exit.txid} short href={txHref(t, exit.txid)} />
            </p>
            <details className="cross-how" open={exits.length === 1}>
              <summary className="small">How each part is known</summary>
              <ul className="evidence">
                {x.details.map((d, i) => (
                  <li key={i}>{d}</li>
                ))}
              </ul>
            </details>
            <RawFields
              what="this transfer into the bridge"
              where={`report.leads[${ref.lead}].bridge_exits[${ref.exit}]`}
              value={rawExit(t, ref.lead, ref.exit)}
            />
          </div>
        );
      })}
    </section>
  );
}
