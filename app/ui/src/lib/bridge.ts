// What a bridge recorded for a transfer into it (ADR-0025), in words shared by the leads
// panel, the PDF report and the CSV. The deposit record is an on-chain fact about what the
// contract recorded; which chain the bridge leads to is the recording contract's label (an
// attribution); the arrival on that chain is read there by the transaction the deposit's records
// derive (ADR-0026), a fact of that chain. A withdrawal from a rollup is recorded on the rollup and
// its arrival is the Ethereum transaction that finalizes it, found by what the portal or outbox
// knows it by (ADR-0027).
import type { ArrivalOutcome, BridgeDeposit, BridgeOutcome, Wrap } from "../api/types";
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
  synapse: "Synapse",
  synapse_and_swap: "Synapse deposit-and-swap",
  wormhole: "Wormhole",
  wormhole_with_payload: "Wormhole transfer-with-payload",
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

/** Chains Synapse deploys to, by chain id, as the directories of Synapse's deployment records
 * name them (mirrors `ct_core::SYNAPSE_CHAINS`): an attribution; the chain id is the record's fact. */
export const SYNAPSE_CHAINS: Record<number, string> = {
  10: "optimism",
  25: "cronos",
  56: "bsc",
  137: "polygon",
  250: "fantom",
  288: "boba",
  1088: "metis",
  1101: "zkevm",
  1284: "moonbeam",
  1285: "moonriver",
  2000: "dogechain",
  7700: "canto",
  8217: "klatyn",
  8453: "base",
  42161: "arbitrum",
  43114: "avalanche",
  53935: "dfk",
  59144: "linea",
  81457: "blast",
  534352: "scroll",
  1313161554: "aurora",
  1666600000: "harmony",
};

/** Chains Wormhole serves, by Wormhole's own chain ids (not EIP-155's), as Wormhole's TypeScript
 * SDK names them (mirrors `ct_core::WORMHOLE_CHAINS`): an attribution; the id is the record's fact. */
export const WORMHOLE_CHAINS: Record<number, string> = {
  1: "Solana",
  2: "Ethereum",
  4: "Bsc",
  5: "Polygon",
  6: "Avalanche",
  8: "Algorand",
  13: "Klaytn",
  14: "Celo",
  15: "Near",
  16: "Moonbeam",
  19: "Injective",
  20: "Osmosis",
  21: "Sui",
  22: "Aptos",
  23: "Arbitrum",
  24: "Optimism",
  26: "Pythnet",
  29: "Btc",
  30: "Base",
  32: "Sei",
  38: "Linea",
  39: "Berachain",
  40: "Seievm",
  44: "Unichain",
  45: "Worldchain",
  46: "Ink",
  47: "HyperEVM",
  48: "Monad",
  50: "Mezo",
  51: "Fogo",
  52: "Sonic",
  53: "Converge",
  55: "Plume",
  57: "XRPLEVM",
  58: "Plasma",
  59: "CreditCoin",
  60: "Stacks",
  63: "Moca",
  64: "MegaETH",
  66: "Xrpl",
  67: "ZeroGravity",
  68: "Tempo",
  69: "Nexus",
  71: "Arc",
  72: "Robinhood",
  73: "Hydration",
  74: "Elysium",
  3104: "Wormchain",
  4000: "Cosmoshub",
  4001: "Evmos",
  4002: "Kujira",
  4003: "Neutron",
  4004: "Celestia",
  4005: "Stargaze",
  4006: "Seda",
  4007: "Dymension",
  4008: "Provenance",
  4009: "Noble",
};

/** The name the bridge's own list gives a chain id, and whose list it is (an attribution). */
function chainName(d: BridgeDeposit, id: number): [string, string] | undefined {
  const hop = d.protocol === "hop" || d.protocol === "hop_cctp";
  const synapse = d.protocol === "synapse" || d.protocol === "synapse_and_swap";
  const [list, source] =
    d.protocol === "zksync"
      ? [ZKSYNC_CHAINS, "ZKsync's documentation"]
      : hop
        ? [HOP_CHAINS, "Hop's SDK"]
        : synapse
          ? [SYNAPSE_CHAINS, "Synapse's deployment records"]
          : isWormhole(d)
            ? [WORMHOLE_CHAINS, "Wormhole's SDK"]
            : [undefined, ""];
  const name = list?.[id];
  if (!name) return undefined;
  return [name, source];
}

/** The chain a deposit's record names by id (ADR-0030), as lines. */
function chainText(d: BridgeDeposit): string[] {
  const c = d.to_chain;
  if (!c) return [];
  const name = chainName(d, c.id);
  const id =
    c.numbering === "wormhole"
      ? `Wormhole chain id ${c.id}, as the record names it (on-chain fact; Wormhole's own numbering, not an EIP-155 chain id)`
      : `${c.id}, as the record names it (on-chain fact)`;
  const out = [`Chain: ${id}${name ? `; ${name[0]} per ${name[1]} (an attribution)` : ""}`];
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
  const chain = c.numbering === "wormhole" ? "Wormhole chain" : "chain";
  return ` into ${chain} ${c.id}${name ? ` (${name[0]})` : ""}`;
}

/** A record of Wormhole's token bridge (ADR-0033). */
function isWormhole(d: BridgeDeposit): boolean {
  return d.protocol === "wormhole" || d.protocol === "wormhole_with_payload";
}

/** What a Wormhole record states in Wormhole's own terms, how it was paired, and what its
 * design leaves to others (ADR-0033), as lines. */
function wormholeText(
  d: BridgeDeposit,
  o: Extract<BridgeOutcome, { status: "recorded" }>,
  symbol: string,
): string[] {
  const w = d.wormhole;
  if (!w) return [];
  const bridge = o.destination;
  const word = d.recipient.replace(/^0x/, "");
  const evm =
    word.length === 64 && /^0{24}/.test(word)
      ? `; if that chain is an EVM chain, the address 0x${word.slice(24)}`
      : "";
  const out = [
    `Recipient: the record's 32-byte word${evm}`,
    `In Wormhole's units: ${w.amount}${w.fee !== "0" ? `, fee ${w.fee}` : ""} (${
      w.decimals > 8
        ? `the token's base units cut to 8 decimals, times 10^${w.decimals - 8} for its ${w.decimals} decimals`
        : `the token's own base units, its ${w.decimals} decimals being at most 8`
    }; its decimals() before and after the block, on-chain fact)`,
  ];
  if (w.origin) {
    const home = WORMHOLE_CHAINS[w.origin.chain];
    out.push(
      `Token: Wormhole's wrapped version of the token ${w.origin.address} of Wormhole chain ${w.origin.chain}${home ? ` (${home} per Wormhole's SDK, an attribution)` : ""}, as the record names it, which the token bridge burned (on-chain facts)`,
    );
  }
  if (d.depositor) {
    out.push(
      `Depositor: the record names the token bridge's caller, ${d.depositor.value}; it paid the token bridge as many such amounts in the transaction as records name it, and Wormhole's contracts passed on what they took (on-chain facts)`,
    );
  } else {
    const n = o.identical + 1;
    const paired = o.wrap
      ? o.identical === 0
        ? `it wrapped the amount once and this is its only record of it`
        : `it recorded ${n} identical deposits of the amount it wrapped, as many as the transaction's transfers of that amount of WETH into ${bridge} from outside it (its wraps among them), so each of those transfers paid one of them`
      : o.identical === 0
        ? `it is this transfer's as the transaction's only transfer of this amount of ${symbol} into ${bridge} from outside it and ${bridge}'s only record of that amount`
        : `the transaction made ${n} transfers of this amount of ${symbol} into ${bridge} from outside it and ${bridge} recorded ${n} identical deposits of it, so each of those transfers paid one of them`;
    out.push(
      `Depositor: the record names none; ${paired}; ${bridge}'s contracts passed on what they took (on-chain facts; the token bridge takes each record's amount from its caller in one transfer, or, for a record of WETH, wraps it from the ether of one call, per its code)`,
    );
  }
  if (w.payload) {
    out.push(
      `Payload: ${w.payload.len} bytes for the recipient contract (keccak256 ${w.payload.keccak}); that contract's code decides what they mean`,
    );
  }
  out.push(
    "Wormhole's design (its whitepaper): its guardians, run off-chain, are to sign the message, and someone must then redeem it with Wormhole's token bridge on the other chain: nothing on Ethereum makes them, and this app does not look for it",
  );
  return out;
}

/** Wormhole's token bridge's split of the ether paid into it (ADR-0033). */
function wormholeWrapText(wrap: Wrap, symbol: string, decimals: number): string {
  const a = (v: string) => `${formatUnits(BigInt(v), decimals)} ${symbol}`;
  const back = wrap.returned ? `, sent ${a(wrap.returned)} back to the sender (the part below Wormhole's units of 10^10 wei)` : "";
  const fee = wrap.message_fee ? `, passed the core contract's message fee of ${a(wrap.message_fee)} (read from it at the block) on to it` : "";
  const oneOf =
    wrap.others > 0
      ? `; one of ${wrap.others + 1} wraps of this amount in the transaction: which one wrapped this transfer's ether is not known`
      : "";
  return `Wrap: the record is of WETH; the token bridge ${wrap.credited.value} took this ether${back}${fee} and wrapped ${back || fee ? "the rest" : "it"}, as its code does with ether paid into it, and every move of ether into or out of it in the transaction is such a split${wrap.message_fee ? " or the message fee alone, passed on to the core" : ""} (on-chain facts: WETH's Deposit event, log ${wrap.index}, contract ${wrap.weth.value}; the moves of ether as the source lists them)${oneOf}`;
}

/** The fee a deposit's record states, or says it does not (ADR-0028), in the deposited asset. */
/** The swap a record asks for there, as it states it (ADR-0032). */
function swapText(d: BridgeDeposit): string[] {
  const s = d.swap;
  if (!s) return [];
  const pool = s.indexes ? `, from token ${s.indexes[0]} to token ${s.indexes[1]} of Synapse's pool there` : "";
  return [
    `The record asks for a swap there: at least ${s.min_out} in base units of the token there, by ${s.deadline} (its deadline as recorded)${pool} (on-chain fact: what the record states, not what happens there)`,
  ];
}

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
          : isWormhole(d)
            ? ", for whoever redeems it on the other chain, none if the recipient redeems it itself (Wormhole's EVM token bridge code; other chains' code not read)"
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

/** How a record that names no depositor was paired with the transfer, by amount (ADR-0031),
 * and for ether, through the bridge's wrap into WETH (ADR-0032). */
function depositorText(symbol: string, bridge: string, identical: number, wrap: Wrap | null | undefined): string {
  const n = identical + 1;
  const paired = wrap
    ? identical === 0
      ? `it is this transfer's as the transaction's only transfer of this amount of ${symbol} into ${bridge} from outside it, wrapped in the only wrap of that amount crediting ${bridge}, and ${bridge}'s only record of that amount of WETH`
      : `the transaction made ${wrap.others + 1} transfers of this amount of ${symbol} into ${bridge} from outside it, wrapped in as many wraps crediting ${bridge}, and ${bridge} recorded ${n} identical deposits of that amount of WETH, so each of those transfers paid one of them`
    : identical === 0
      ? `it is this transfer's as the transaction's only transfer of this amount of ${symbol} into ${bridge} from outside it and ${bridge}'s only record of that amount`
      : `the transaction made ${n} transfers of this amount of ${symbol} into ${bridge} from outside it and ${bridge} recorded ${n} identical deposits of it, so each of those transfers paid one of them`;
  return `Depositor: the record names none; ${paired}; ${bridge}'s contracts passed on what they took (on-chain facts; the bridge takes each record's amount from its caller in one transfer, per its contracts)`;
}

/** The bridge's wrap of the ether into WETH before its record (ADR-0032). */
function wrapText(wrap: Wrap, bridge: string): string {
  const oneOf =
    wrap.others > 0
      ? `; one of ${wrap.others + 1} wraps of this amount in the transaction: which one wrapped this transfer's ether is not known`
      : "";
  return `Wrap: the record is of WETH; ${wrap.credited.value}, a contract of ${bridge}, wrapped the ether first (on-chain fact: WETH's Deposit event, log ${wrap.index}, contract ${wrap.weth.value})${oneOf}`;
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
            : d.wormhole
              ? `Recipient and amount: on-chain fact, the ${PROTOCOLS[d.protocol] ?? d.protocol} message of the token bridge ${d.contract.value}, published by Wormhole's core contract ${d.relay?.value ?? ""} (LogMessagePublished, log ${d.index}, sequence ${d.wormhole.sequence}); Wormhole names a message by its chain (2, Ethereum), emitter (the token bridge) and sequence (its whitepaper)`
              : `Recipient and amount: on-chain fact, the ${PROTOCOLS[d.protocol] ?? d.protocol} deposit event of contract ${d.contract.value} (log ${d.index})`,
          `Destination: the label of that contract${c.kind === "attribution" ? ` (${c.source}, ${c.confidence} confidence)` : ""}, an attribution, not an on-chain fact`,
          ...(isWormhole(d)
            ? wormholeText(d, o, e.asset.symbol)
            : d.depositor
              ? []
              : [depositorText(e.asset.symbol, o.destination, o.identical, o.wrap)]),
          ...(o.wrap
            ? [isWormhole(d) ? wormholeWrapText(o.wrap, e.asset.symbol, e.asset.decimals) : wrapText(o.wrap, o.destination)]
            : []),
          ...chainText(d),
          ...(d.remote_token ? [`Token there: ${d.remote_token}`] : []),
          ...feeText(d, e.asset),
          ...(o.identical > 0
            ? [
                `${o.identical} other identical deposit(s) in the transaction (recipient, chain, token, amount, fee, swap asked): the record shown (its log, and any withdrawal id) is one of them, which one is this transfer's is not known`,
              ]
            : []),
          ...(d.protocol === "hop"
            ? [
                "There Hop mints its own token for the recipient, swapped in Hop's pool for the chain's token when the deposit asks for a swap: what arrives can differ (Hop's contracts)",
              ]
            : []),
          ...(d.protocol === "synapse" ? ["Synapse's design (its contracts' notes): its nodes, run off-chain, are to pay the recipient there in Synapse's token for the asset, less a fee they choose: what arrives can differ, and nothing on Ethereum makes them pay"] : []),
          ...(d.protocol === "synapse_and_swap" ? ["Synapse's design (its contracts' notes): its nodes, run off-chain, are to pay the recipient there in Synapse's token for the asset, less a fee they choose, and to try the swap the record asks for: what arrives can differ, and nothing on Ethereum makes them pay"] : []),
          ...swapText(d),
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
