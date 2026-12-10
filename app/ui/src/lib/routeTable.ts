// The route to a lead as a table (ADR-0036 stage 4c): every transfer by which the traced funds
// reached it, in the order the funds moved, with how each amount is known.
//
// The rows are the lines the graph highlights for the lead (`leadPath`), one row per transfer,
// so the two views show the same thing and share their selection. Nothing is worked out here
// that the report does not say: a row's amount, time and role are the transfer's own, and
// whether an amount is an on-chain fact or an allocation is decided as everywhere else
// (`isAllocated`, `isCertain`).

import type { CrossStatus } from "./cross";
import { leadPath, nodeForLead } from "./graph";
import { CONFIDENCE_NAMES } from "./meaning";
import {
  type MAsset,
  type MCrossRef,
  type MEdge,
  type MNode,
  type MRole,
  type Trace,
  certainPart,
  isAllocated,
  isCertain,
  seedOutputTime,
} from "./model";

/** How a row's amount is known. */
export type AmountBasis =
  /** The funds were not mixed with others on the way: the amount is as on chain. */
  | "fact"
  /** Account chains: other funds reached an address on the way, but too little to replace any
   * of these: an on-chain fact under every rule. */
  | "fact_any_rule"
  /** After mixing or a swap: the share counted as traced under the trace's rule (Poison: an
   * upper bound), not the same coins. */
  | "allocation";

/** One end of a transfer: a point of the graph. */
export interface RouteEnd {
  node: string;
  kind: MNode["kind"];
  /** The point's name on the graph (a label, a lead's title, a short id), in one line. */
  name: string;
  /** An address of the trace's chain, when the point is one. */
  address: string | null;
  /** Where the trace starts. */
  seed: boolean;
}

export interface RouteRow {
  /** The graph line this row is (the two views share their selection by it). */
  edge: string;
  hop: number;
  /** When the transfer was made; for a cross-chain link, when the other chain shows the
   * arrival (null: not known, or not arrived). */
  time: number | null;
  /** The transaction of the trace's chain (a cross-chain link: the transfer into the bridge). */
  txid: string;
  from: RouteEnd;
  to: RouteEnd;
  asset: MAsset;
  /** The traced amount the transfer carried, in its own asset. */
  amount: bigint;
  /** How much of the traced amount it stands for. */
  equiv: bigint;
  role: MRole;
  peel: boolean;
  basis: AmountBasis;
  /** An allocation: the part that is traced funds whatever the rule, when there is one. */
  certain: bigint | null;
  /** Where the funds on this transfer were first mixed with others (or swapped). */
  mixedIn: string | null;
  /** Seconds from when traced funds last reached the sender on this route to this transfer
   * (a cross-chain link: from the transfer into the bridge to the arrival); null: not known. */
  held: number | null;
  /** A cross-chain link: the transfer into the bridge it stands for, and how far it is known. */
  cross: (MCrossRef & { status: CrossStatus }) | null;
}

export interface RouteTable {
  lead: number;
  rows: RouteRow[];
  /** The first row whose amount is an allocation; null when every amount is an on-chain fact. */
  allocatedFrom: number | null;
  /** Rows share a hop: the funds reached the lead by more than one route, or split on the way. */
  branches: boolean;
  /** When the trace's own start happened, if the report says. */
  startTime: number | null;
  /** Seconds from the first dated row to the last; null when fewer than two are dated. */
  span: number | null;
}

const DAY = 86_400;
/** Funds that sat at least this long before moving on are pointed out. */
export const LONG_GAP_DAYS = 30;
export const LONG_GAP = LONG_GAP_DAYS * DAY;

/** A length of time in plain words. */
export function days(seconds: number): string {
  const d = Math.round(seconds / DAY);
  return d < 1 ? "less than a day" : d === 1 ? "1 day" : d < 60 ? `${d} days` : `${Math.round(d / 30.4)} months`;
}

/** Bitcoin lines do not carry where their funds were mixed; the report's flows do. */
function mixedIn(t: Trace, e: MEdge, to: MNode | undefined): string | null {
  if (t.chain !== "bitcoin") return e.mixed_in;
  const address = to?.address ?? null;
  return t.flows.find((f) => f.txid === e.txid && f.to === address && !!f.mixed_in)?.mixed_in ?? null;
}

function end(n: MNode | undefined, id: string): RouteEnd {
  return {
    node: id,
    kind: n?.kind ?? "address",
    name: (n?.label ?? id).replace(/\n/g, " "),
    address: n?.address ?? null,
    seed: n?.seed ?? false,
  };
}

/** The route to a lead, row by row; null when the lead is not in the trace. */
export function routeTable(t: Trace, leadIndex: number): RouteTable | null {
  const lead = t.leads[leadIndex];
  const at = nodeForLead(t, leadIndex);
  if (!lead || !at) return null;
  const forward = t.direction === "forward";
  const path = leadPath(t, leadIndex);
  const byId = new Map(t.graph.nodes.map((n) => [n.id, n]));
  const edges = t.graph.edges.filter(
    (e) =>
      path.edges.has(e.id) ||
      // The lead's own transfer when it stays at the address (change back to the sender): the
      // graph draws it as a loop, which no route passes through.
      (e.source === e.target && e.target === at.id && e.txid === lead.txid),
  );
  // In the order the funds moved: away from the start when traced forward, towards it when
  // traced back (the sources first); then by time.
  const order = forward ? 1 : -1;
  edges.sort(
    (a, b) =>
      (a.hop - b.hop) * order ||
      (a.time ?? Number.MAX_SAFE_INTEGER) - (b.time ?? Number.MAX_SAFE_INTEGER) ||
      (a.id < b.id ? -1 : a.id > b.id ? 1 : 0),
  );
  const startTime = lead.path[0] ? (seedOutputTime(t, lead.path[0])?.time ?? null) : null;

  const rows: RouteRow[] = edges.map((e) => {
    const from = byId.get(e.source);
    const to = byId.get(e.target);
    if (e.cross) {
      // The traced part of the transfer into the bridge: known as the lead's amount is.
      const basis: AmountBasis = isAllocated(t, lead) ? "allocation" : lead.mixed_in && isCertain(lead) ? "fact_any_rule" : "fact";
      const deposit = t.flows.find((f) => f.txid === e.txid && f.to === lead.address && f.time !== null)?.time ?? null;
      return {
        edge: e.id,
        hop: e.hop,
        time: e.time,
        txid: e.txid,
        from: end(from, e.source),
        to: end(to, e.target),
        asset: e.asset,
        amount: e.amount,
        equiv: e.equiv,
        role: e.role,
        peel: false,
        basis,
        certain: null,
        mixedIn: lead.mixed_in,
        held: e.time !== null && deposit !== null && e.time >= deposit ? e.time - deposit : null,
        cross: { ...e.cross, status: e.role.role === "bridge" ? e.role.status : "not_known" },
      };
    }
    const mixed = mixedIn(t, e, to);
    const part = { mixed_in: mixed, asset: e.asset, amount: e.amount, certain: e.certain };
    const basis: AmountBasis = isAllocated(t, part) ? "allocation" : t.chain !== "bitcoin" && mixed && isCertain(part) ? "fact_any_rule" : "fact";
    return {
      edge: e.id,
      hop: e.hop,
      time: e.time,
      txid: e.txid,
      from: end(from, e.source),
      to: end(to, e.target),
      asset: e.asset,
      amount: e.amount,
      equiv: e.equiv,
      role: e.role,
      peel: e.peel,
      basis,
      certain: basis === "allocation" ? certainPart(part) : null,
      mixedIn: mixed,
      held: null,
      cross: null,
    };
  });

  // How long the funds sat at each sender: from the latest earlier arrival there on this
  // route (the start of the trace for its first address).
  for (const r of rows) {
    if (r.cross || r.time === null) continue;
    let arrived: number | null = r.from.seed && forward ? startTime : null;
    for (const x of rows) {
      if (x === r || x.cross || x.time === null || x.to.node !== r.from.node || x.from.node === x.to.node) continue;
      if (x.time <= r.time && (arrived === null || x.time > arrived)) arrived = x.time;
    }
    r.held = arrived !== null && arrived <= r.time ? r.time - arrived : null;
  }

  const allocatedFrom = rows.findIndex((r) => r.basis === "allocation");
  const times = rows.filter((r) => r.time !== null).map((r) => r.time!);
  const hops = new Set(rows.map((r) => r.hop));
  return {
    lead: leadIndex,
    rows,
    allocatedFrom: allocatedFrom >= 0 ? allocatedFrom : null,
    branches: hops.size < rows.length,
    startTime,
    span: times.length >= 2 ? Math.max(...times) - Math.min(...times) : null,
  };
}

/** Everything the graph has to draw for every row of a lead's route table to be a line on it:
 * the lead's whole path and the rows' own lines. */
export function routeLines(t: Trace, leadIndex: number): { nodes: Set<string>; edges: Set<string> } {
  const path = leadPath(t, leadIndex);
  const rows = routeTable(t, leadIndex)?.rows ?? [];
  return { nodes: path.nodes, edges: new Set([...path.edges, ...rows.map((r) => r.edge)]) };
}

/** What a row is, in a few words. */
export function rowWhat(r: RouteRow): string {
  switch (r.role.role) {
    case "bridge":
      return "Cross-chain link";
    case "seed":
      return "The payment traced back";
    case "swap":
      return r.to.kind === "swap" ? "Given in a swap" : "Received from a swap";
    case "change":
      return `Likely change back to the sender (inferred, ${CONFIDENCE_NAMES[r.role.confidence].toLowerCase()} confidence)`;
    case "source":
      return "Source of the funds";
    case "payment":
      return r.peel ? "Payment (a peel step)" : "Payment";
  }
}
