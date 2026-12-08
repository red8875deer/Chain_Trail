// What a bridge recorded for a transfer into it (ADR-0025), in words shared by the leads
// panel, the PDF report and the CSV. The deposit record is an on-chain fact about what the
// contract recorded; which chain the bridge leads to is the recording contract's label (an
// attribution); the arrival on that chain is not checked.
import { formatUnits } from "./format";
import type { MBridgeExit } from "./model";

const PROTOCOLS: Record<string, string> = {
  op_stack: "OP Stack",
  arbitrum: "Arbitrum",
  polygon_pos: "Polygon PoS",
};

export interface BridgeExitText {
  /** One line: where the bridge recorded the funds going, or why that is not known. */
  headline: string;
  /** How each part is known. */
  details: string[];
}

function amountText(e: MBridgeExit): string {
  const a = (v: bigint) => `${formatUnits(v, e.asset.decimals)} ${e.asset.symbol}`;
  return e.amount < e.transferAmount ? `${a(e.amount)} traced of ${a(e.transferAmount)}` : a(e.amount);
}

export function bridgeExitText(e: MBridgeExit): BridgeExitText {
  const sent = `${amountText(e)} sent by ${e.from} in transaction ${e.txid}`;
  const o = e.outcome;
  switch (o.status) {
    case "recorded": {
      const c = o.destination_claim;
      const d = o.deposit;
      return {
        headline: `recorded for ${d.recipient} through ${o.destination}`,
        details: [
          sent,
          `Recipient and amount: on-chain fact, the ${PROTOCOLS[d.protocol] ?? d.protocol} deposit event of contract ${d.contract.value} (log ${d.index})`,
          `Destination: the label of that contract${c.kind === "attribution" ? ` (${c.source}, ${c.confidence} confidence)` : ""}, an attribution, not an on-chain fact`,
          ...(d.remote_token ? [`Token there: ${d.remote_token}`] : []),
          ...(o.identical > 0 ? [`${o.identical} identical deposit(s) to the same recipient in the transaction`] : []),
          "Arrival on the other chain not checked",
        ],
      };
    }
    case "ambiguous":
      return {
        headline: `not known which: ${o.recipients.length} deposit records match, to different recipients`,
        details: [sent, `Recipients: ${o.recipients.join(", ")}`],
      };
    case "not_recorded":
      return { headline: "no deposit record read for this transfer", details: [sent, o.reason] };
  }
}

/** The headline as a sentence of its own. */
export const cap = (s: string): string => s.charAt(0).toUpperCase() + s.slice(1);
