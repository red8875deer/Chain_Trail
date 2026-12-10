// The glossary (ADR-0036 stage 4): the words the app uses, in plain language. Each entry has a
// short text (the tooltip) and a longer one (the glossary page); terms the engine decides by a
// rule name that rule, and the page prints it from the engine's own list (lib/rules.ts), so a
// threshold is never written here. A test fails when an entry states a number of its own.

import { CONFIDENCE_MEANING, CONFIDENCE_NAMES } from "./meaning";
import { RULE_HELP, RULE_NAMES } from "./model";
import { type Rule, RULES, ruleById } from "./rules";

export type GlossaryGroup = "basis" | "trace" | "bitcoin" | "account" | "labels" | "cases";

export const GROUP_NAMES: Record<GlossaryGroup, string> = {
  basis: "How something is known",
  trace: "A trace and its results",
  bitcoin: "Bitcoin",
  account: "Ethereum, Tron and the rollups",
  labels: "Labels",
  cases: "Cases and records",
};

export const GROUP_ORDER: readonly GlossaryGroup[] = ["basis", "trace", "bitcoin", "account", "labels", "cases"];

export interface GlossaryEntry {
  /** In links: #/glossary/<id>. */
  id: string;
  term: string;
  group: GlossaryGroup;
  /** One or two sentences: the tooltip, and the entry's first paragraph. */
  short: string;
  /** More, on the glossary page. */
  long?: string[];
  /** The engine's rules behind it (ids of lib/rules.json), printed under the entry. */
  rules?: string[];
  /** Related entries. */
  see?: string[];
  /** How the term is written in running text, lower case, when it is not the term itself. */
  words?: string[];
}

/** The allocation rules as the trace form explains them (one wording for both). */
const ALLOCATION_RULES = (["pro_rata", "fifo", "lifo", "libr", "poison"] as const).map((r) => `${RULE_NAMES[r]}. ${RULE_HELP[r]}`);

const CONFIDENCE_LEVELS = (["certain", "high", "medium", "low"] as const).map((c) => `${CONFIDENCE_NAMES[c]}: ${CONFIDENCE_MEANING[c]}.`);

export const GLOSSARY: readonly GlossaryEntry[] = [
  // ---- how something is known -----------------------------------------------------------
  {
    id: "fact",
    term: "On-chain fact",
    group: "basis",
    short: "Read directly from the blockchain: a transaction, an amount, an address, a time. It says what the chain recorded, not who was behind it.",
    long: [
      "Facts are marked “On-chain fact” and have the confidence Certain. They are what “Verify facts” checks against independent sources.",
      "Who controls an address is never an on-chain fact: that comes from a label or from an inference, and is marked as such.",
    ],
    rules: ["fact"],
    see: ["inference", "label", "verification"],
    words: ["on-chain fact", "on-chain facts"],
  },
  {
    id: "inference",
    term: "Inferred",
    group: "basis",
    short: "Worked out by one of the app's rules from what the chain shows, with a confidence. A lead to check, not proof.",
    long: [
      "Every inference names the rule that made it and lists what the rule found. “Why am I seeing this?” under it shows how that rule decides and what it does not establish.",
      "An identification made by inference is worded as “likely” and drawn with a dashed outline, so it is not mistaken for a fact.",
    ],
    see: ["rule", "confidence", "fact"],
    words: ["inferred", "inference"],
  },
  {
    id: "label",
    term: "Label",
    group: "basis",
    short: "A name for an address taken from a list, with its source. A lead, not proof of who controls the address.",
    long: [
      "Labels come from published lists (the OFAC sanctions list, open tag collections, protocols' own contract lists) and from labels you add yourself. Each has a source, a category and a confidence.",
      "A label can be out of date or wrong, and an address can change hands. Check the source before relying on it.",
    ],
    rules: ["label", "label.same_wallet"],
    see: ["label-pack", "category", "stop-level", "passed-through"],
    words: ["label", "labels"],
  },
  {
    id: "confidence",
    term: "Confidence",
    group: "basis",
    short: "How strong the basis of a statement is: Certain, High, Medium or Low. It is not a probability and not a risk score.",
    long: [
      ...CONFIDENCE_LEVELS,
      "A route's confidence is the lowest confidence of any step on it.",
      "Confidence is about the reasoning behind a statement. Whether the chain data itself is right is a separate question: see Verification.",
    ],
    see: ["verification", "fact", "inference"],
  },
  {
    id: "verification",
    term: "Verification (“Verify facts”)",
    group: "basis",
    short: "A separate check of the on-chain facts a trace read, against independent sources. It says nothing about inferences or labels.",
    long: [
      "Proved: the chain's own data shows it. Confirmed: independent sources say the same and none disagrees. Wrong: the sources contradict the data the trace used. Not verified: no source could check it, or they disagree. Changed since: true when the trace ran, different now.",
      "A verified trace has correct facts. Its inferences and labels keep the confidence they had: verification does not make a “likely exchange” certain.",
    ],
    see: ["confidence", "fact", "data-record"],
    words: ["verify facts", "verification"],
  },
  {
    id: "rule",
    term: "Rule (method)",
    group: "basis",
    short: "One of the engine's fixed tests that turn what the chain shows into a verdict. “Why am I seeing this?” shows the rule behind a verdict with its thresholds.",
    long: [
      "The rules are listed in this glossary under the terms they decide, printed from the engine's own list: the numbers shown are the ones the code applies. The method document (TRACING.md) explains the reasons for each.",
      "Advanced view also shows each rule's id, as it is written in the JSON export.",
    ],
    see: ["inference", "level"],
  },
  {
    id: "level",
    term: "Standard and Advanced view",
    group: "basis",
    short: "Advanced adds technical detail to the same results: rule ids, raw fields, the data source and times. It changes only what is shown, never a trace or what is saved.",
    see: ["rule", "data-record"],
    words: ["advanced view"],
  },

  // ---- a trace and its results -----------------------------------------------------------
  {
    id: "trace",
    term: "Trace",
    group: "trace",
    short: "Following funds from a starting payment through later transactions (forward) or earlier ones (backward), until they reach an endpoint, come to rest or a limit stops the trace.",
    see: ["seed", "direction", "lead", "limits"],
  },
  {
    id: "seed",
    term: "Start of the trace (seed)",
    group: "trace",
    short: "The payment a trace starts from: a Bitcoin transaction or one of its outputs, or one transfer on an account chain.",
    long: [
      "The start address is followed even when it is labelled or busy, because you chose to trace from it. The exception is a start address that is a contract (other than a contract wallet) on an account chain: funds sent to a contract are pooled, so the trace ends there.",
    ],
    see: ["traced-amount", "continuation"],
    words: ["start of the trace", "seed"],
  },
  {
    id: "direction",
    term: "Forward and backward",
    group: "trace",
    short: "Forward asks where the funds went. Backward asks where they came from.",
    see: ["trace", "origin"],
    words: ["traced forward", "traced back", "backward", "forward"],
  },
  {
    id: "traced-amount",
    term: "Traced amount",
    group: "trace",
    short: "The amount the trace starts with. The percentages on leads and flows are shares of it.",
    see: ["accounting", "seed-equivalent"],
  },
  {
    id: "hop",
    term: "Hop",
    group: "trace",
    short: "One step away from the start: a transaction on Bitcoin, a transfer on an account chain.",
    long: [
      "The hop limit is the most steps a trace goes from its start. On Bitcoin, steps along the change side of a peel chain do not count towards the limit, so a long chain is followed as one flow; a lead still shows the real number of transactions.",
    ],
    see: ["limits", "peel-chain", "route"],
    words: ["hops", "hop"],
  },
  {
    id: "route",
    term: "Route (path)",
    group: "trace",
    short: "The transactions by which the traced funds reached a lead from the start.",
    long: [
      "Funds can reach one address by several routes. One is highlighted on the graph, and the details say how much of the lead's amount it carried.",
      "The Route view lists a lead's route as a table: every transfer in the order the funds moved, with its time, its amount and whether that amount is an on-chain fact or an allocation. Where the funds were first mixed with others, a line across the table says so. Choosing a row selects the same transfer on the graph.",
    ],
    see: ["hop", "lead"],
    words: ["route", "routes"],
  },
  {
    id: "lead",
    term: "Lead",
    group: "trace",
    short: "A place the traced funds reached or, traced back, came from, with what is known about it. Something to follow up, not a finding of fact.",
    long: [
      "A lead is an endpoint, funds at rest, an origin, destroyed funds or a branch not followed. Each has an amount, its share of the traced amount, the route the funds took, a basis (fact, inferred or label) and a confidence.",
    ],
    see: ["endpoint", "at-rest", "not-followed", "origin", "confidence"],
    words: ["leads", "lead"],
  },
  {
    id: "endpoint",
    term: "Endpoint",
    group: "trace",
    short: "Where the trace stops because the funds reached something that can be named or asked: an exchange or other service, a mixer, a bridge, a contract, a sanctioned entity.",
    long: [
      "An endpoint found by a label has the label's confidence. An endpoint found by behaviour (a busy address, a deposit address, a transaction's shape) is an inference and is worded as “likely”.",
      "A service such as an exchange keeps records of its customers and can be asked for them. A mixer usually has no operator to ask.",
      "Wallets labelled as a perpetrator's or an individual's are not endpoints: the trace goes on through them.",
    ],
    see: ["lead", "unidentified-service", "passed-through", "perpetrator"],
    words: ["endpoint", "endpoints"],
  },
  {
    id: "at-rest",
    term: "Funds at rest",
    group: "trace",
    short: "Traced funds that had not moved on when the trace ran: an unspent Bitcoin output, or what an address on an account chain still holds of them under the allocation rule.",
    long: [
      "They are possible freeze or watch targets. Run the trace again to see whether they have moved since.",
      "The amount is a fact when the funds were never mixed with others on the way; after mixing it is an allocation. On Bitcoin, funds at rest in an unconfirmed transaction are an inference.",
    ],
    rules: ["unconfirmed"],
    see: ["allocation", "mixed", "as-of"],
    words: ["funds at rest", "at rest"],
  },
  {
    id: "not-followed",
    term: "Not followed",
    group: "trace",
    short: "A branch the trace stopped following: a limit was reached, the data source gave an error, or you stopped the trace. It is a limit of the trace, not an endpoint.",
    long: ["Each one says why it stopped. Raise the limits and run the trace again, or continue a trace from that branch."],
    see: ["limits", "continuation", "small-branches", "unlisted-ether"],
    words: ["not followed"],
  },
  {
    id: "origin",
    term: "Origin (newly mined, newly issued, credited)",
    group: "trace",
    short: "Traced back, the place where funds were created or credited rather than received in a transfer: newly mined bitcoin, newly issued tokens, or a credit an address's history does not show as a transfer.",
    rules: ["account.unexplained_credit"],
    see: ["direction", "unexplained-credit", "mining", "token-issuer"],
    words: ["newly mined", "newly issued", "origin"],
  },
  {
    id: "burned",
    term: "Destroyed (burned)",
    group: "trace",
    short: "Sent to the zero address, which nobody controls. Tokens are burned when they are redeemed or bridged, so the issuer or the bridge may hold records of who burned them.",
    see: ["token-issuer", "bridge-deposit"],
    words: ["destroyed", "burned"],
  },
  {
    id: "mixed",
    term: "Mixed with other funds",
    group: "trace",
    short: "Traced funds were spent together with, or held alongside, funds that are not part of the trace. From there on amounts are worked out by an allocation rule and are no longer facts.",
    long: [
      "The lead records the transaction where this first happened. Mixing here means only that funds were combined: it is not the same as a mixer or a CoinJoin, which are services and transactions built to hide the link.",
    ],
    rules: ["allocation"],
    see: ["allocation", "lower-bound", "coinjoin"],
    words: ["mixed with other funds", "first mixed", "mixed in", "mixed"],
  },
  {
    id: "allocation",
    term: "Allocation",
    group: "trace",
    short: "An amount worked out by a rule after traced funds were mixed with other funds: a share of a payment, not the same coins and not an on-chain fact.",
    long: [
      ...ALLOCATION_RULES,
      "Bitcoin traces use pro-rata. On Ethereum, Tron and the rollups you choose the rule when starting the trace, and it is recorded with the trace.",
    ],
    rules: ["allocation"],
    see: ["mixed", "lower-bound", "accounting"],
    words: ["allocation", "allocations", "pro-rata share", "upper bound"],
  },
  {
    id: "lower-bound",
    term: "At least (whatever the rule)",
    group: "trace",
    short: "On account chains: the part of an allocated amount that is traced funds under every allocation rule, because the other funds the address held could not have covered more of the payment.",
    long: [
      "When that part is the whole amount, the amount is a fact again. This is the usual case after dust from look-alike addresses.",
    ],
    see: ["allocation", "dust"],
    words: ["whatever the rule", "at least"],
  },
  {
    id: "seed-equivalent",
    term: "Share of the traced amount",
    group: "trace",
    short: "How much of the traced amount a lead stands for. It equals the lead's own amount unless the funds were swapped into another asset on the way.",
    see: ["swap", "accounting", "traced-amount"],
    words: ["of the traced amount"],
  },
  {
    id: "small-branches",
    term: "Small branches",
    group: "trace",
    short: "Branches smaller than the trace's minimum amount. They are counted, and the largest are listed, but they are not followed.",
    long: ["Lower the minimum under “Limits and options” and run the trace again to follow them."],
    see: ["limits", "accounting"],
    words: ["small branches"],
  },
  {
    id: "accounting",
    term: "Accounting",
    group: "trace",
    short: "The check that a trace adds up: leads, fees and small branches together equal the traced amount.",
    long: [
      "On Bitcoin, shares of mixed funds are rounded down, and the few satoshis rounding leaves are counted with fees.",
      "Under the Poison rule the lead amounts are upper bounds and can add up to more than the traced amount; the accounting then counts the share of the traced amount each lead stands for.",
    ],
    see: ["traced-amount", "small-branches", "allocation"],
  },
  {
    id: "limits",
    term: "Limits",
    group: "trace",
    short: "How far a trace goes: the most hops from the start, the most transactions (Bitcoin) or address histories (account chains) it reads, and the smallest branch it follows.",
    long: [
      "On account chains there is also a limit on how much of one address's history is read.",
      "A trace that reaches a limit says so: the branches it left are listed as “Not followed” or “Small branches”, never silently dropped. The trace form shows the limits and lets you change them.",
    ],
    see: ["hop", "not-followed", "small-branches"],
    words: ["limits"],
  },
  {
    id: "continuation",
    term: "Continuing a trace",
    group: "trace",
    short: "A new trace that starts where an earlier one stopped and follows only the share the earlier trace carried there.",
    long: ["It keeps the record of where the funds were first mixed and of the earlier trace's start, so a report can be followed back."],
    see: ["not-followed", "at-rest"],
    words: ["continued from an earlier trace", "continue"],
  },
  {
    id: "as-of",
    term: "As of a block",
    group: "trace",
    short: "A trace run as the chain stood at a chosen block: later transactions are ignored.",
    long: [
      "Not everything is historical: how busy an address is, whether it is a contract, and the labels are those current when the trace runs.",
    ],
    see: ["chain-tip", "saved-trace"],
    words: ["as the chain stood at block"],
  },
  {
    id: "busy",
    term: "Busy address, busy wallet",
    group: "trace",
    short: "An address with so much activity that it is more likely a service's than one person's. The trace stops there as a “likely service”; who runs it is not known.",
    rules: ["service.busy_address", "service.busy_wallet"],
    see: ["unidentified-service", "endpoint"],
    words: ["busy address", "busy wallet", "busy"],
  },

  // ---- Bitcoin --------------------------------------------------------------------------
  {
    id: "utxo",
    term: "Coin (unspent output, UTXO)",
    group: "bitcoin",
    short: "Bitcoin has no balances. Each transaction spends earlier outputs whole and creates new ones; an output not yet spent is a coin.",
    long: [
      "An address's balance is the sum of its unspent outputs. Funds at rest and branches not followed are listed coin by coin, so each can be continued or frozen exactly.",
    ],
    see: ["change", "at-rest"],
    words: ["unspent output", "utxo"],
  },
  {
    id: "change",
    term: "Change",
    group: "bitcoin",
    short: "The output of a Bitcoin payment that returns the rest to the sender. The chain does not say which output it is: the app infers it from signals.",
    rules: ["change"],
    see: ["utxo", "peel-chain", "inference"],
    words: ["likely change", "change"],
  },
  {
    id: "peel-chain",
    term: "Peel chain",
    group: "bitcoin",
    short: "A large amount that repeatedly pays out a small part and moves the rest on as change. The trace follows the change side as one flow.",
    rules: ["peel"],
    see: ["change", "hop"],
    words: ["peel chain"],
  },
  {
    id: "coinjoin",
    term: "CoinJoin",
    group: "bitcoin",
    short: "A transaction in which several people combine their coins so that inputs cannot be matched to outputs. The trace stops there: following further would be unreliable.",
    long: [
      "CoinJoins are found by their shape, so this is an inference. A known coordinator's address in the transaction names the service.",
    ],
    rules: ["coinjoin", "coinjoin.whirlpool_tx0"],
    see: ["mixed", "common-input"],
    words: ["coinjoin"],
  },
  {
    id: "common-input",
    term: "Common-input ownership",
    group: "bitcoin",
    short: "The assumption that inputs spent together in one transaction belong to one wallet. It is not applied to CoinJoins, where it would merge unrelated people.",
    long: ["The app uses it to name a detected service from a label on another address of the same wallet."],
    rules: ["label.same_wallet"],
    see: ["coinjoin", "label"],
    words: ["same wallet"],
  },
  {
    id: "tx-shape",
    term: "Consolidation and batch payout",
    group: "bitcoin",
    short: "Transaction shapes typical of services: many deposits swept into one output, or one wallet paying many recipients at once.",
    rules: ["service.tx_shape"],
    see: ["unidentified-service", "busy"],
    words: ["consolidation", "batch payout"],
  },
  {
    id: "unconfirmed",
    term: "Unconfirmed transaction",
    group: "bitcoin",
    short: "A transaction not yet in a block. It can still be replaced or dropped, so nothing that rests on it is treated as a fact.",
    rules: ["unconfirmed"],
    see: ["fact", "at-rest"],
    words: ["unconfirmed"],
  },
  {
    id: "mining",
    term: "Newly mined and mining payouts",
    group: "bitcoin",
    short: "Bitcoin is created in the first transaction of each block (the coinbase). Mining pools then pay their miners in large payout transactions.",
    long: [
      "Traced back, funds that came out of a coinbase end as “Newly mined”, a fact. A batch payout funded by newly mined coins ends as a mining pool's payout, an inference.",
    ],
    rules: ["service.mining_payout"],
    see: ["origin"],
    words: ["coinbase", "mining"],
  },

  // ---- account chains -------------------------------------------------------------------
  {
    id: "account-chain",
    term: "Account chains",
    group: "account",
    short: "Ethereum, Tron, Arbitrum One, OP Mainnet and Base. Addresses hold balances instead of coins, so the trace replays each address's history to see which payments carried the traced funds.",
    see: ["allocation", "utxo"],
    words: ["account chain", "account chains"],
  },
  {
    id: "deposit-address",
    term: "Deposit address",
    group: "account",
    short: "An address a service gives to one customer, which forwards everything it receives to the service's own wallet. The service can be asked whose it is.",
    rules: ["account.deposit_address"],
    see: ["endpoint", "busy"],
    words: ["deposit address"],
  },
  {
    id: "contract",
    term: "Contract",
    group: "account",
    short: "A program at an address. Funds sent to one are pooled with other users', so which later payment carried them cannot be told and the trace stops there.",
    long: [
      "Exceptions: contract wallets, which are followed through, and swaps and bridge deposits the app can decode.",
      "A verified contract name is a fact about the code, not about who runs it.",
    ],
    rules: ["account.contract"],
    see: ["contract-wallet", "swap", "bridge-deposit"],
    words: ["sent to a contract", "contract"],
  },
  {
    id: "contract-wallet",
    term: "Contract wallet",
    group: "account",
    short: "A contract that holds its owners' funds like an ordinary address, such as a Safe multisig. The trace follows through it.",
    see: ["contract"],
    words: ["contract wallet", "contract wallets"],
  },
  {
    id: "swap",
    term: "Swap",
    group: "account",
    short: "Traced funds exchanged for another asset in one transaction, at a decentralised exchange or by wrapping ether. The trace continues in the asset received, as an allocation.",
    rules: ["swap"],
    see: ["seed-equivalent", "allocation", "contract"],
    words: ["swap", "swapped"],
  },
  {
    id: "bridge-deposit",
    term: "Bridge deposit",
    group: "account",
    short: "Funds paid into a bridge to move them to another chain. The app reads the bridge's own record of the deposit: the recipient and amount it names.",
    long: [
      "The recipient and amount in the bridge's record are on-chain facts. Which bridge the contract belongs to comes from its label. Where no matching record is read, or several differ, the lead says so instead of guessing.",
    ],
    see: ["bridge-arrival", "bridge-withdrawal", "label"],
    words: ["bridge deposit"],
  },
  {
    id: "bridge-arrival",
    term: "Arrival on the other chain",
    group: "account",
    short: "For a recorded bridge deposit, what the chain it went to shows: arrived (with the transaction, a fact of that chain), not delivered, or not known.",
    long: [
      "From an arrival a new trace can be started on that chain. Arrivals are looked up on Arbitrum One, OP Mainnet and Base, and on Ethereum for withdrawals from them.",
    ],
    see: ["bridge-deposit", "continuation"],
    words: ["arrived on", "arrival"],
  },
  {
    id: "bridge-withdrawal",
    term: "Bridge withdrawal",
    group: "account",
    short: "Funds leaving a rollup (Arbitrum One, OP Mainnet or Base) for Ethereum through its bridge. The app reads the withdrawal's record and looks for the transaction that finalizes it on Ethereum.",
    see: ["bridge-deposit", "bridge-arrival"],
    words: ["bridge withdrawal"],
  },
  {
    id: "cross-chain-link",
    term: "Cross-chain link",
    group: "account",
    short: "A line from a bridge to who receives on the other chain, as the bridge's record names them. Its marker and its words say how far that is known: arrived, recorded, not delivered or not known.",
    long: [
      "Arrived: the bridge's record names the recipient and the other chain shows the funds delivered there. Both are on-chain facts, each of its own chain.",
      "Recorded: the bridge's record names the recipient, and the other chain was not read or what it shows is not known. This is where the funds were sent, not where they were seen to arrive.",
      "Not delivered: the transaction the record leads to on the other chain is there, but it did not deliver the funds to the recipient.",
      "Not known: no single record could be tied to the transfer, so no recipient is named. Nothing is guessed.",
      "The line is drawn dash-dot, and the point it leads to is filled only when the funds were seen to arrive. That point is an address on the other chain: an address written the same way on this chain is not shown to have the same owner.",
    ],
    see: ["bridge-deposit", "bridge-arrival", "bridge-withdrawal", "continuation"],
    words: ["cross-chain link", "cross-chain links"],
  },
  {
    id: "unexplained-credit",
    term: "Credited without a transfer",
    group: "account",
    short: "An address paid out more than its history shows it received. The rest came from credits that are not transfers, such as rewards or staking withdrawals, and cannot be traced further back.",
    rules: ["account.unexplained_credit"],
    see: ["origin"],
    words: ["credited without a transfer", "credits that are not transfers"],
  },
  {
    id: "token-issuer",
    term: "Token issuer",
    group: "account",
    short: "The organisation that issues and redeems a token, such as a stablecoin. Tokens it issues are paid out from its wallet and redeemed tokens return to it, so it keeps records of who received or redeemed them.",
    see: ["origin", "burned"],
    words: ["token's issuer", "issuer"],
  },
  {
    id: "dust",
    term: "Dust and address poisoning",
    group: "account",
    short: "Tiny amounts sent to a wallet from look-alike addresses, to trick its owner into copying the wrong address later. They mix other funds in, but usually far too little to replace any of the traced funds, so the amounts stay facts.",
    see: ["lower-bound", "mixed"],
    words: ["address poisoning", "dust"],
  },
  {
    id: "unlisted-ether",
    term: "Ether the data source does not list",
    group: "account",
    short: "On Arbitrum One and OP Mainnet the free data source does not list ether moved by contracts. The app places it by the address's balance at blocks, and stops the branch where that cannot be done.",
    see: ["not-followed", "data-record"],
    words: ["does not list"],
  },

  // ---- labels -----------------------------------------------------------------------------
  {
    id: "label-pack",
    term: "Label pack",
    group: "labels",
    short: "A file of labels from one source. The built-in packs and their sources are listed on the Labels page; you can add labels of your own.",
    long: ["A trace records exactly which label data it was made with."],
    see: ["label", "data-record"],
    words: ["label pack", "packs"],
  },
  {
    id: "category",
    term: "Category",
    group: "labels",
    short: "The kind of entity a label names: exchange, mixer, bridge, sanctioned, scam and so on. The category decides whether a trace stops at the address or goes on through it.",
    see: ["label", "endpoint", "perpetrator"],
    words: ["category"],
  },
  {
    id: "stop-level",
    term: "Stop level",
    group: "labels",
    short: "The confidence a label needs to end a trace at its address. Weaker labels are listed as passed through and the trace continues.",
    rules: ["label"],
    see: ["passed-through", "confidence"],
    words: ["stop level"],
  },
  {
    id: "passed-through",
    term: "Labelled addresses passed through",
    group: "labels",
    short: "Labelled addresses the trace went on past: wallets of perpetrators and individuals, and labels too weak to stop it.",
    see: ["perpetrator", "stop-level"],
    words: ["passed through"],
  },
  {
    id: "perpetrator",
    term: "Perpetrator's wallet",
    group: "labels",
    short: "An address labelled as a scam, ransomware, hack or terrorist-financing wallet. The trace follows through it to where the funds went next, and lists the label.",
    see: ["passed-through", "endpoint"],
    words: ["perpetrators", "perpetrator"],
  },
  {
    id: "sanctioned",
    term: "Sanctioned",
    group: "labels",
    short: "On a sanctions list (the OFAC SDN list). A sanctioned entity ends the trace; a sanctioned individual's wallet is followed through and shown as exposure.",
    long: ["The label says the address is on the list as of the list's date. It is a label, with its source, not an on-chain fact."],
    see: ["label", "perpetrator"],
    words: ["sanctions list", "sanctioned"],
  },
  {
    id: "unidentified-service",
    term: "Unidentified service",
    group: "labels",
    short: "A service detected by its behaviour, with no label saying who runs it. Always an inference, worded as “likely”.",
    rules: ["service.busy_address", "service.busy_wallet", "service.tx_shape"],
    see: ["busy", "tx-shape", "endpoint"],
    words: ["unidentified service", "likely service"],
  },

  // ---- cases and records ------------------------------------------------------------------
  {
    id: "case",
    term: "Case",
    group: "cases",
    short: "An investigation kept as a folder on this computer: its saved traces, notes, findings, bookmarks and activity log.",
    see: ["saved-trace", "finding", "bookmark", "activity-log"],
    words: ["case"],
  },
  {
    id: "saved-trace",
    term: "Saved trace",
    group: "cases",
    short: "A trace kept in a case exactly as it was found. It never changes; run it again to see the chain as it is now.",
    see: ["data-record", "as-of", "case"],
    words: ["saved trace", "saved traces"],
  },
  {
    id: "finding",
    term: "Finding",
    group: "cases",
    short: "A statement you record in a case, linked to the records it rests on. The observation says what the records show; the assessment is your conclusion from them.",
    long: [
      "ChainTrail never writes an assessment for you and never presents one as a fact. A finding also has room for its limitations and for open questions.",
    ],
    see: ["case", "bookmark"],
    words: ["finding", "findings"],
  },
  {
    id: "bookmark",
    term: "Bookmark",
    group: "cases",
    short: "A named pin in a case on an address, a transaction, a saved trace, a lead or a finding, to come back to.",
    see: ["case", "finding"],
    words: ["bookmark", "bookmarks"],
  },
  {
    id: "activity-log",
    term: "Activity log",
    group: "cases",
    short: "The case's list of what was done and when: traces saved, findings and bookmarks added or changed. Entries are only ever added.",
    see: ["case"],
    words: ["activity log", "activity"],
  },
  {
    id: "data-record",
    term: "Data record",
    group: "cases",
    short: "What a trace was made with: the app version, the data source, whether the local cache was used, the chain tip when it finished and the label data. Kept with every saved trace and written into every export.",
    long: ["Advanced view shows it on a trace as soon as it has run."],
    see: ["chain-tip", "label-pack", "verification", "level"],
    words: ["data record"],
  },
  {
    id: "chain-tip",
    term: "Chain tip",
    group: "cases",
    short: "The newest block when a trace finished. Nothing later is in the trace.",
    see: ["data-record", "as-of"],
    words: ["chain tip"],
  },
];

const BY_ID = new Map(GLOSSARY.map((e) => [e.id, e]));

export function entry(id: string): GlossaryEntry | undefined {
  return BY_ID.get(id);
}

/** An entry's rules, as the engine lists them. */
export function entryRules(e: GlossaryEntry): Rule[] {
  return (e.rules ?? []).map(ruleById).filter((r): r is Rule => r !== undefined);
}

/** The entry that explains a rule: the first that names it. */
export function entryForRule(ruleId: string): GlossaryEntry | undefined {
  return GLOSSARY.find((e) => e.rules?.includes(ruleId));
}

/** Rules no entry names (none: a test checks it). */
export function rulesWithoutEntry(): Rule[] {
  return RULES.filter((r) => !entryForRule(r.id));
}

/** Entries matching what was typed: every word must be in the term, its texts or its rules' names. */
export function searchGlossary(query: string): GlossaryEntry[] {
  const words = query.toLowerCase().split(/\s+/).filter(Boolean);
  if (words.length === 0) return [...GLOSSARY];
  return GLOSSARY.filter((e) => {
    const text = [e.term, e.short, ...(e.long ?? []), ...(e.words ?? []), ...entryRules(e).map((r) => `${r.name} ${r.id}`)].join(" ").toLowerCase();
    return words.every((w) => text.includes(w));
  });
}

/** A piece of running text: plain, or a term of the glossary. */
export interface Glossed {
  text: string;
  /** The glossary entry this piece names. */
  id?: string;
}

function isWordChar(c: string | undefined): boolean {
  return c !== undefined && /[\p{L}\p{N}]/u.test(c);
}

/** Where `phrase` stands as whole words in `lower` (already lower case), from `from` on. */
function findPhrase(lower: string, phrase: string, from: number): number {
  for (let at = lower.indexOf(phrase, from); at !== -1; at = lower.indexOf(phrase, at + 1)) {
    if (!isWordChar(lower[at - 1]) && !isWordChar(lower[at + phrase.length])) return at;
  }
  return -1;
}

/**
 * Running text with the first mention of each of these terms marked, so it can be shown with
 * its tooltip. A term is found by its entry's `words` (longest first), else its name, as whole
 * words in any case; mentions never overlap, and the text itself is unchanged.
 */
export function glossText(text: string, ids: readonly string[]): Glossed[] {
  const lower = text.toLowerCase();
  const marks: { at: number; end: number; id: string }[] = [];
  for (const id of ids) {
    const e = entry(id);
    if (!e) continue;
    const phrases = [...(e.words ?? [e.term.toLowerCase()])].sort((a, b) => b.length - a.length);
    let best: { at: number; end: number } | null = null;
    for (const p of phrases) {
      for (let at = findPhrase(lower, p, 0); at !== -1; at = findPhrase(lower, p, at + 1)) {
        const end = at + p.length;
        if (marks.some((m) => at < m.end && end > m.at)) continue;
        // The earliest mention; of two phrases starting at one place, the longer (tried first).
        if (!best || at < best.at) best = { at, end };
        break;
      }
    }
    if (best) marks.push({ ...best, id });
  }
  marks.sort((a, b) => a.at - b.at);
  const out: Glossed[] = [];
  let pos = 0;
  for (const m of marks) {
    if (m.at > pos) out.push({ text: text.slice(pos, m.at) });
    out.push({ text: text.slice(m.at, m.end), id: m.id });
    pos = m.end;
  }
  if (pos < text.length) out.push({ text: text.slice(pos) });
  return out;
}
