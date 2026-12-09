// What a bridge recorded for a transfer into it (ADR-0025), in words shared by the leads
// panel, the PDF report and the CSV. The deposit record is an on-chain fact about what the
// contract recorded; which chain the bridge leads to is the recording contract's label (an
// attribution); the arrival on that chain is read there by the transaction the deposit's records
// derive (ADR-0026), a fact of that chain. A withdrawal from a rollup is recorded on the rollup and
// its arrival is the Ethereum transaction that finalizes it, found by what the portal or outbox
// knows it by (ADR-0027).
import type { ArrivalOutcome, BridgeDeposit } from "../api/types";
import { CHAIN_NAMES } from "./assets";
import { formatUnits } from "./format";
import type { MBridgeExit } from "./model";

const PROTOCOLS: Record<string, string> = {
  op_stack: "OP Stack",
  arbitrum: "Arbitrum",
  polygon_pos: "Polygon PoS",
  scroll: "Scroll",
  linea: "Linea",
  starknet: "StarkGate",
  ronin: "Ronin",
  zksync: "ZKsync",
  hop: "Hop",
  hop_cctp: "Hop CCTP",
};

/** Mainnet chains ZKsync's Bridgehub serves, by chain id, as ZKsync's documentation names them
 * (mirrors `ct_core::ZKSYNC_CHAINS`): an attribution; the chain id is the record's fact. */
export const ZKSYNC_CHAINS: Record<number, string> = {
  232: "Lens Chain",
  320: "ZKcandy",
  324: "ZKsync Era Mainnet",
  325: "GRVT Mainnet",
  375: "zkXPLA",
  388: "Cronos zkEVM Mainnet",
  1345: "OpenZK Mainnet",
  2741: "Abstract Mainnet",
  36900: "ADI Network",
  50104: "Sophon Mainnet",
  51888: "Memento ZK Chain",
  543210: "Zero Network",
};

/** Chains Hop's Ethereum bridges send to, by chain id, as Hop's SDK names them (mirrors
 * `ct_core::HOP_CHAINS`): an attribution; the chain id is the record's fact. */
export const HOP_CHAINS: Record<number, string> = {
  10: "Optimism",
  100: "Gnosis",
  137: "Polygon",
  1101: "Polygon zkEVM",
  8453: "Base",
  42161: "Arbitrum One",
  42170: "Arbitrum Nova",
  59144: "Linea",
};

/** The name the bridge's own list gives a chain id, and whose list it is (an attribution). */
function chainName(d: BridgeDeposit, id: number): [string, string] | undefined {
  const hop = d.protocol === "hop" || d.protocol === "hop_cctp";
  const name = d.protocol === "zksync" ? ZKSYNC_CHAINS[id] : hop ? HOP_CHAINS[id] : undefined;
  if (!name) return undefined;
  return [name, d.protocol === "zksync" ? "ZKsync's documentation" : "Hop's SDK"];
}

/** The chain a deposit's record names by id (ADR-0030), as lines. */
function chainText(d: BridgeDeposit): string[] {
  const c = d.to_chain;
  if (!c) return [];
  const name = chainName(d, c.id);
  const out = [
    `Chain: ${c.id}, as the record names it (on-chain fact)${name ? `; ${name[0]} per ${name[1]} (an attribution)` : ""}`,
  ];
  if (c.contract) {
    out.push(
      `Recipient and amount named by the request of ${c.contract.value}, the contract Ethereum's Bridgehub names for chain ${c.id} at that block (on-chain fact)`,
    );
  }
  return out;
}

/** Where the deposit goes, for the headline: the chain the record names, if any. */
function intoChain(d: BridgeDeposit): string {
  const c = d.to_chain;
  if (!c) return "";
  const name = chainName(d, c.id);
  return ` into chain ${c.id}${name ? ` (${name[0]})` : ""}`;
}

/** The fee a deposit's record states, or says it does not (ADR-0028), in the deposited asset. */
function feeText(d: BridgeDeposit, asset: MBridgeExit["asset"]): string[] {
  const out: string[] = [];
  const f = d.fee;
  if (f?.stated != null) {
    const refund = f.refund_to ? `; what it does not use is refunded to ${f.refund_to}` : "";
    const to =
      d.protocol === "hop"
        ? ", the relayer's on the other chain"
        : d.protocol === "hop_cctp"
          ? ", to Hop's fee collector on Ethereum"
          : "";
    out.push(
      `Fee: ${formatUnits(BigInt(f.stated), asset.decimals)} ${asset.symbol}, recorded with the deposit (on-chain fact), paid in the same transfer${to}${refund}`,
    );
  }
  if (f?.unstated) out.push("Fee: the transfer also paid a fee the record does not state");
  return out;
}

export interface BridgeExitText {
  /** "Bridge deposit", or "Bridge withdrawal" for a withdrawal from a rollup (ADR-0027). */
  kind: string;
  /** One line: where the bridge recorded the funds going, or why that is not known. */
  headline: string;
  /** How each part is known. */
  details: string[];
  /** One line: what the chain the deposit went to shows (absent when not looked up). */
  arrival?: string;
}

/** The arrival in a few words, for narrow places (the full line is `arrivalText`). */
export function arrivalShort(a: ArrivalOutcome | null): string | undefined {
  if (!a) return undefined;
  switch (a.status) {
    case "arrived":
      return `Arrived on ${CHAIN_NAMES[a.chain]}: ${formatUnits(BigInt(a.amount), a.asset.decimals)} ${a.asset.symbol} to ${a.recipient.value.slice(0, 8)}…${a.recipient.value.slice(-4)} (on-chain fact there)`;
    case "not_delivered":
      return `Not delivered on ${CHAIN_NAMES[a.chain]}`;
    case "unknown":
      return "Arrival not known";
  }
}

/** What the other chain shows for the deposit, in one line. */
export function arrivalText(a: ArrivalOutcome | null): string | undefined {
  if (!a) return undefined;
  switch (a.status) {
    case "arrived": {
      const how =
        a.event_index != null
          ? `its bridge's delivery event (log ${a.event_index})`
          : "the transaction's own transfer";
      const which = a.withdrawal
        ? `the transaction in which ${a.withdrawal.contract} finalizes withdrawal ${a.withdrawal.id}`
        : "the transaction the deposit's records derive";
      return `Arrived on ${CHAIN_NAMES[a.chain]}: ${formatUnits(BigInt(a.amount), a.asset.decimals)} ${a.asset.symbol} to ${a.recipient.value} in transaction ${a.tx_hash} (on-chain fact of ${CHAIN_NAMES[a.chain]}: ${which}, and ${how})`;
    }
    case "not_delivered":
      return `Not delivered on ${CHAIN_NAMES[a.chain]} (transaction ${a.tx_hash}): ${a.reason}`;
    case "unknown":
      return `Arrival not known: ${a.reason}`;
  }
}

function amountText(e: MBridgeExit): string {
  const a = (v: bigint) => `${formatUnits(v, e.asset.decimals)} ${e.asset.symbol}`;
  return e.amount < e.transferAmount ? `${a(e.amount)} traced of ${a(e.transferAmount)}` : a(e.amount);
}

/** How a record that names no depositor was paired with the transfer, by amount (ADR-0031). */
function depositorText(symbol: string, bridge: string, identical: number): string {
  const paired =
    identical === 0
      ? `it is this transfer's as the transaction's only transfer of this amount of ${symbol} into ${bridge} from outside it and ${bridge}'s only record of that amount`
      : `the transaction made ${identical + 1} transfers of this amount of ${symbol} into ${bridge} from outside it and ${bridge} recorded ${identical + 1} identical deposits of it, so each of those transfers paid one of them`;
  return `Depositor: the record names none; ${paired} (on-chain facts; the bridge takes each record's amount from its caller in one transfer, per its contracts)`;
}

export function bridgeExitText(e: MBridgeExit): BridgeExitText {
  const sent = `${amountText(e)} sent by ${e.from} in transaction ${e.txid}`;
  const o = e.outcome;
  switch (o.status) {
    case "recorded": {
      const c = o.destination_claim;
      const d = o.deposit;
      const w = d.withdrawal;
      return {
        kind: w ? "Bridge withdrawal" : "Bridge deposit",
        headline: w
          ? `to ${CHAIN_NAMES[w.chain]}, recorded for ${d.recipient} through ${o.destination}`
          : `recorded for ${d.recipient} through ${o.destination}${intoChain(d)}`,
        details: [
          sent,
          w
            ? `Recipient and amount: on-chain fact, the ${PROTOCOLS[d.protocol] ?? d.protocol} withdrawal event of contract ${d.contract.value} (log ${d.index}); known on ${CHAIN_NAMES[w.chain]} to ${w.contract} as ${w.id}`
            : `Recipient and amount: on-chain fact, the ${PROTOCOLS[d.protocol] ?? d.protocol} deposit event of contract ${d.contract.value} (log ${d.index})`,
          `Destination: the label of that contract${c.kind === "attribution" ? ` (${c.source}, ${c.confidence} confidence)` : ""}, an attribution, not an on-chain fact`,
          ...(d.depositor ? [] : [depositorText(e.asset.symbol, o.destination, o.identical)]),
          ...chainText(d),
          ...(d.remote_token ? [`Token there: ${d.remote_token}`] : []),
          ...feeText(d, e.asset),
          ...(o.identical > 0
            ? [
                `${o.identical} other identical deposit(s) in the transaction (recipient, chain, token, amount, fee): the record shown (its log, and any withdrawal id) is one of them, which one is this transfer's is not known`,
              ]
            : []),
          ...(d.protocol === "hop"
            ? [
                "There Hop mints its own token for the recipient, swapped in Hop's pool for the chain's token when the deposit asks for a swap: what arrives can differ (Hop's contracts)",
              ]
            : []),
          ...(d.protocol === "hop_cctp"
            ? [
                "The rest is burned through Circle's CCTP for the recipient there (Circle's DepositForBurn in the same transaction, an on-chain fact)",
              ]
            : []),
          arrivalText(e.arrival) ?? "Arrival on the other chain not checked",
        ],
        arrival: arrivalText(e.arrival),
      };
    }
    case "ambiguous":
      return {
        kind: "Bridge deposit",
        headline: "not known which: the deposit records that match it differ",
        details: [sent, `Recipients of those records: ${o.recipients.join(", ")}`],
      };
    case "not_recorded":
      return { kind: "Bridge deposit", headline: "no deposit record read for this transfer", details: [sent, o.reason] };
  }
}

/** The headline as a sentence of its own. */
export const cap = (s: string): string => s.charAt(0).toUpperCase() + s.slice(1);
