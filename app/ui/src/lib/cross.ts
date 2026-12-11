// Cross-chain links (ADR-0036 stage 4c): how far a transfer into a bridge is known to have
// gone, in one word per link, for the graph, the route table and the details.
//
// A link's status is read off what the report already says about the transfer (the bridge's
// record, ADR-0025, and what the chain it went to shows for it, ADR-0026/0027): nothing is
// worked out here. The words keep the three kinds of knowledge apart: the record on the chain
// the funds leave (an on-chain fact about what the bridge's contract recorded), which chain
// that bridge leads to (the contract's label, an attribution), and the delivery read on the
// other chain (a fact of that chain).

import type { AccountChain, ArrivalOutcome, BridgeOutcome, Chain } from "../api/types";
import { CHAIN_NAMES } from "./assets";
import { shortId } from "./format";
import type { Route } from "./route";

/**
 * - `arrived`: the bridge recorded the transfer for a recipient, and the chain it went to
 *   shows the delivery;
 * - `recorded`: the bridge recorded it for a recipient; the other chain was not read, or
 *   what it shows is not known;
 * - `not_delivered`: recorded, and the transaction the record leads to on the other chain
 *   is there but did not deliver the funds to the recipient;
 * - `not_known`: no record was read for the transfer, or the records that match it differ.
 */
export type CrossStatus = "arrived" | "recorded" | "not_delivered" | "not_known";

export const CROSS_ORDER: CrossStatus[] = ["arrived", "recorded", "not_delivered", "not_known"];

/** The status in a few words (headings, the route table). */
export const CROSS_NAMES: Record<CrossStatus, string> = {
  arrived: "Arrived on the other chain",
  recorded: "Recorded by the bridge",
  not_delivered: "Not delivered on the other chain",
  not_known: "Recipient not known",
};

/** The words on the line itself. */
export const CROSS_SHORT: Record<CrossStatus, string> = {
  arrived: "bridge: arrived",
  recorded: "bridge: recorded",
  not_delivered: "bridge: not delivered",
  not_known: "bridge: not known",
};

/** What each status rests on and what it leaves open. */
export const CROSS_MEANING: Record<CrossStatus, string> = {
  arrived:
    "The bridge's record names the recipient, and the chain the funds went to shows them delivered there. Both are on-chain facts, each of its own chain. Who controls the recipient address is not established by either.",
  recorded:
    "The bridge's record names the recipient: an on-chain fact about what the bridge's contract recorded. What the other chain shows for it was not read or is not known, so this is where the funds were sent, not where they were seen to arrive.",
  not_delivered:
    "The bridge's record names the recipient, and the transaction that record leads to on the other chain is there, but it did not deliver the funds to the recipient (a failed relay or call). The reason given says what that transaction shows instead.",
  not_known:
    "No single record of the bridge could be tied to this transfer, so who receives on the other chain is not known. Nothing is guessed: the funds went into the bridge, and the trail stops there.",
};

/** How the line is drawn, in words (legend, screen readers): never by colour alone. */
export const CROSS_MARKER: Record<CrossStatus, string> = {
  arrived: "filled arrow",
  recorded: "hollow arrow",
  not_delivered: "bar across the line",
  not_known: "hollow circle",
};

export interface CrossFacts {
  status: CrossStatus;
  /** Who receives on the other chain: the arrival's recipient once it arrived, else as the
   * record names it (an address there, or Wormhole's 32-byte word); null when not known. */
  recipient: string | null;
  /** The chain the funds went to, where this app read it (an arrival or a missing delivery
   * there). Null where only the bridge's label says which chain it leads to. */
  chain: Chain | null;
}

/** A transfer into a bridge: how far it is known to have gone. */
export function crossFacts(e: { outcome: BridgeOutcome; arrival: ArrivalOutcome | null }): CrossFacts {
  const o = e.outcome;
  if (o.status !== "recorded") return { status: "not_known", recipient: null, chain: null };
  const a = e.arrival;
  if (a?.status === "arrived") return { status: "arrived", recipient: a.recipient.value, chain: a.chain };
  if (a?.status === "not_delivered") return { status: "not_delivered", recipient: o.deposit.recipient, chain: a.chain };
  return { status: "recorded", recipient: o.deposit.recipient, chain: null };
}

/** The name of the point a link leads to, as lines for the graph. */
export function crossLabel(c: CrossFacts): string {
  if (c.recipient === null) return "Recipient not known";
  const who = shortId(c.recipient, 8, 6);
  switch (c.status) {
    case "arrived":
      return `${who}\non ${c.chain ? CHAIN_NAMES[c.chain] : "the other chain"}`;
    case "not_delivered":
      return `${who}\nnot delivered on ${c.chain ? CHAIN_NAMES[c.chain] : "the other chain"}`;
    default:
      return `${who}\nnamed by the bridge's record`;
  }
}

/** The same in one line (details heading, route table). */
export function crossWhere(c: CrossFacts): string {
  return crossLabel(c).replaceAll("\n", " ");
}

/** Where to carry on from an arrival: a forward trace on that chain at the recipient, with the
 * traced part of the deposit as its share. Null unless the funds arrived.
 * `mixed`: where the traced funds were first mixed with others, which the new trace keeps. */
export function continueRoute(e: { amount: bigint; arrival: ArrivalOutcome | null }, mixed: string | null): Route | null {
  const a = e.arrival;
  if (a?.status !== "arrived" || a.chain === "bitcoin") return null;
  const chain: AccountChain = a.chain;
  return {
    page: "atrace",
    chain,
    params: {
      chain,
      hash: a.tx_hash,
      to: a.recipient.value,
      token: a.asset.contract?.value,
      direction: "forward",
      share: e.amount < BigInt(a.amount) ? e.amount.toString() : undefined,
      // Not `from`: the trail names seeds on the trace's own chain.
      mixed: mixed ?? undefined,
      run: true,
    },
  };
}
