// The Route view (ADR-0036 stage 4c): the selected lead's route as a table, one row per
// transfer in the order the funds moved, saying for each amount whether it is an on-chain fact
// or an allocation, and where on the way that changes.
//
// The rows are the lines the graph highlights for the lead (lib/routeTable.ts): choosing a
// row selects its line, and a line chosen on the graph marks its row.

import { useId } from "react";
import { CHAIN_NAMES } from "../lib/assets";
import { CROSS_NAMES, crossLabel } from "../lib/cross";
import { formatShare, formatUtc, shortId } from "../lib/format";
import { type Trace, RULE_NAMES, addressHref, allocationTag, assetKey, txHref } from "../lib/model";
import { type RouteEnd, type RouteRow, LONG_GAP, days, routeTable, rowWhat } from "../lib/routeTable";
import { Amount, Id } from "./bits";
import { CrossMark } from "./CrossDetails";
import { Term } from "./Term";

function End({ trace, end }: { trace: Trace; end: RouteEnd }) {
  // Who receives on another chain: the recipient in one piece (in full on hover; not linked,
  // it is not an address of this chain), then how far that is known.
  const cross = end.kind === "remote" ? trace.graph.nodes.find((n) => n.id === end.node)?.cross : undefined;
  if (cross?.recipient) {
    return (
      <>
        <Id value={cross.recipient} short copy={false} /> <span className="route-name">{crossLabel(cross).split("\n")[1]}</span>
      </>
    );
  }
  // An unlabelled address is named by its own short form: the linked id says it once.
  const plain = end.address !== null && end.name === shortId(end.address, 8, 6);
  return (
    <>
      {!plain && <span className="route-name">{end.name}</span>}
      {end.address && (
        <>
          {!plain && " "}
          <Id value={end.address} short href={addressHref(trace, end.address)} copy={false} />
        </>
      )}
      {end.seed && (
        <>
          {" "}
          <span className="route-start">start of the trace</span>
        </>
      )}
    </>
  );
}

/** How a row's amount is known, in words. */
function basisText(t: Trace, r: RouteRow): string {
  switch (r.basis) {
    case "fact":
      return "On-chain fact";
    case "fact_any_rule":
      return "On-chain fact whatever the rule";
    case "allocation": {
      const tag = allocationTag(t);
      return tag.charAt(0).toUpperCase() + tag.slice(1);
    }
  }
}

function When({ trace, row }: { trace: Trace; row: RouteRow }) {
  if (row.cross) {
    if (row.time === null) return <span className="muted">{row.cross.status === "arrived" ? "time not recorded" : "no arrival read"}</span>;
    return (
      <>
        {formatUtc(row.time)}
        <span className="route-held">arrived on the other chain{row.held !== null ? `, ${days(row.held)} after it was paid into the bridge` : ""}</span>
      </>
    );
  }
  if (row.time === null) return <span className="muted">{trace.chain === "bitcoin" ? "unconfirmed or not fetched" : "time not recorded"}</span>;
  return (
    <>
      {formatUtc(row.time)}
      {row.held !== null && row.held >= LONG_GAP && <strong className="route-held">after {days(row.held)} at the sender</strong>}
    </>
  );
}

export function RouteView({
  trace,
  lead: leadIndex,
  selected,
  onSelect,
}: {
  trace: Trace;
  /** The lead whose route is shown (null: none selected). */
  lead: number | null;
  /** The graph lines selected now: their rows are marked. */
  selected: ReadonlySet<string>;
  /** A row was chosen: its graph line. */
  onSelect: (edge: string) => void;
}) {
  const t = trace;
  const heading = useId();
  const table = leadIndex !== null ? routeTable(t, leadIndex) : null;
  const lead = leadIndex !== null ? t.leads[leadIndex] : undefined;
  if (!table || !lead) {
    return (
      <section className="route-view" aria-labelledby={heading}>
        <h3 id={heading}>Route to a lead</h3>
        <p className="muted">
          {t.leads.length === 0
            ? "This trace has no leads."
            : "Choose a lead in the list to see its route here: every transfer by which the traced funds reached it, in order, with how each amount is known."}
        </p>
      </section>
    );
  }
  const account = t.chain !== "bitcoin";
  const forward = t.direction === "forward";
  const transfers = table.rows.filter((r) => !r.cross).length;
  const first = table.allocatedFrom !== null ? table.rows[table.allocatedFrom]! : null;
  const start = lead.path[0];
  // One chain unless a cross-chain link is on the route: then each row says its chain.
  const crossing = table.rows.some((r) => r.cross);
  const columns = crossing ? 8 : 7;
  return (
    <section className="route-view" aria-labelledby={heading}>
      <div className="route-head">
        <h3 id={heading}>Route to: {lead.title}</h3>
        <p className="small">
          <Amount units={lead.amount} asset={lead.asset} /> <span className="muted">{formatShare(lead.equiv, t.seedAmount)}</span>{" "}
          {forward ? "reached it" : "came from it"}
          {lead.hops > 0 ? (
            <>
              {" "}
              after{" "}
              <Term id="hop">
                {lead.hops} hop{lead.hops === 1 ? "" : "s"}
              </Term>
            </>
          ) : (
            " at the start of the trace"
          )}
          . {transfers === 1 ? "1 transfer" : `${transfers} transfers`} on the way
          {table.span !== null && table.span > 0 ? `, over ${days(table.span)}` : ""}.
          {start && (
            <>
              {" "}
              The trace starts at transaction <Id value={start} short href={txHref(t, start)} copy={false} />
              {table.startTime !== null ? ` (${formatUtc(table.startTime)})` : ""}.
            </>
          )}
        </p>
        {table.rows.length > 0 && (
          <p className="small muted">
            Each row is one transfer on the <Term id="route">route</Term>, in the order the funds moved
            {forward ? "" : " (traced back: the sources first, the payment traced last)"}, with the traced amount it carried. Funds
            split and join on the way, so a row can carry more than {forward ? "reached" : "came from"} this lead.
            {table.branches && " Rows with the same hop number are side by side: the funds took more than one way."}
            {!crossing && ` Every row is on ${CHAIN_NAMES[t.chain]}.`}
          </p>
        )}
      </div>
      {table.rows.length === 0 ? (
        <p className="muted">No transfer lies between the start of the trace and this lead: the funds are where the trace starts.</p>
      ) : (
        <div className="route-scroll" role="region" aria-label="Route table" tabIndex={0}>
          <table className={`ledger route-table${crossing ? " route-crossing" : ""}`}>
            <thead>
              <tr>
                <th scope="col" title="Transfers from the start of the trace, as the trace counts them">
                  Hop
                </th>
                <th scope="col">When, and the transaction</th>
                <th scope="col">From</th>
                <th scope="col">To</th>
                <th scope="col">What</th>
                <th scope="col" className="num">
                  Traced amount
                </th>
                <th scope="col">How the amount is known</th>
                {crossing && <th scope="col">Chain</th>}
              </tr>
            </thead>
            <tbody>
              {table.rows.flatMap((r, i) => {
                const on = selected.has(r.edge);
                const what = rowWhat(r);
                const out = [];
                if (first && i === table.allocatedFrom) {
                  out.push(
                    <tr key="allocated" className="route-note">
                      <td colSpan={columns}>
                        {/* As wide as the visible table, not the whole of a wide one: read without scrolling sideways. */}
                        <div className="route-note-text">
                          <strong>
                            From here on, amounts can be <Term id="allocation">allocations</Term>.
                          </strong>{" "}
                          {first.mixedIn ? (
                            <>
                              The traced funds were mixed with other funds{account ? " or swapped" : ""} in transaction{" "}
                              <Id value={first.mixedIn} short href={txHref(t, first.mixedIn)} copy={false} />.{" "}
                            </>
                          ) : (
                            // No mixing is recorded: only say what is (another asset; else the rule alone).
                            assetKey(first.asset) !== assetKey(t.seedAsset) && "The traced funds were swapped for another asset. "
                          )}
                          {account && t.rule === "poison"
                            ? "Under the Poison rule every payment made while traced funds were held counts as fully traced, so an amount from here on is an upper bound"
                            : `An amount from here on is what the ${RULE_NAMES[t.rule]} rule counts as traced in a payment`}
                          : it does not say these are the same coins. Each row says which it is.
                        </div>
                      </td>
                    </tr>,
                  );
                }
                out.push(
                  <tr
                    key={r.edge}
                    className={`clickable${on ? " selected" : ""}${r.cross ? " route-cross" : ""}`}
                    aria-current={on ? "true" : undefined}
                    data-edge={r.edge}
                    onClick={(e) => {
                      // Links and buttons in the row do their own thing.
                      if ((e.target as HTMLElement).closest("a, button")) return;
                      onSelect(r.edge);
                    }}
                  >
                    <td>
                      <button
                        type="button"
                        className="linklike route-pick"
                        aria-label={`Hop ${r.hop}: ${what}. Show its details`}
                        aria-pressed={on}
                        onClick={() => onSelect(r.edge)}
                      >
                        {r.hop}
                      </button>
                    </td>
                    <td>
                      <When trace={t} row={r} />
                      <div>
                        <Id value={r.txid} short href={txHref(t, r.txid)} copy={false} />
                      </div>
                    </td>
                    <td>
                      <End trace={t} end={r.from} />
                    </td>
                    <td>
                      <End trace={t} end={r.to} />
                    </td>
                    <td>
                      {r.cross ? (
                        <>
                          <CrossMark status={r.cross.status} /> <Term id="cross-chain-link">Cross-chain link</Term>
                          <div className="small">{CROSS_NAMES[r.cross.status]}</div>
                        </>
                      ) : (
                        what
                      )}
                    </td>
                    <td className="num">
                      <Amount units={r.amount} asset={r.asset} />
                      <div className="small muted">
                        {assetKey(r.asset) !== assetKey(t.seedAsset) ? (
                          <>
                            stands for <Amount units={r.equiv} asset={t.seedAsset} />
                          </>
                        ) : (
                          formatShare(r.equiv, t.seedAmount)
                        )}
                      </div>
                    </td>
                    <td>
                      <span className={r.basis === "allocation" ? "tag-allocated" : "route-fact"}>{basisText(t, r)}</span>
                      {r.certain !== null && (
                        <div className="small muted">
                          at least <Amount units={r.certain} asset={r.asset} /> whatever the rule
                        </div>
                      )}
                      {r.cross && <div className="small muted">the traced part of the transfer into the bridge</div>}
                    </td>
                    {crossing && (
                      <td>
                        {CHAIN_NAMES[t.chain]}
                        {r.cross && ` to ${crossChain(t, r)}`}
                      </td>
                    )}
                  </tr>,
                );
                return out;
              })}
            </tbody>
          </table>
        </div>
      )}
    </section>
  );
}

/** The chain a link leads to, where this app read it; else said to be the bridge's label. */
function crossChain(t: Trace, r: RouteRow): string {
  const chain = t.graph.nodes.find((n) => n.id === r.to.node)?.cross?.chain;
  return chain ? CHAIN_NAMES[chain] : "another chain (per the bridge's label)";
}
