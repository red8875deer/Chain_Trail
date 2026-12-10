// "Why am I seeing this?" (ADR-0036 stage 4): the rule behind each verdict of a trace, with
// its thresholds, the records it rests on and what it does not establish.
//
// The rules come from the engine's own list (crates/ct-trace/src/rules.rs, written from the
// constants the code uses) through the generated rules.json; a Rust test fails when that file
// is out of date, so what is shown here is what the code does.

import type { Claim } from "../api/types";
import { nodeById } from "./graph";
import { type MEdge, type MLead, type Trace, assetKey, isAllocated, isCertain } from "./model";
import data from "./rules.json";

export interface Rule {
  /** A claim's heuristic, a family of them (`allocation` for `allocation.fifo`), or a verdict
   * without a claim of its own (`fact`, `label`, `change`, `peel`, `swap`). */
  id: string;
  name: string;
  chains: ("bitcoin" | "account")[];
  /** Section of docs/TRACING.md ("3.2"). */
  section: string;
  detects: string;
  thresholds: string[];
  limits: string;
}

export const RULES: readonly Rule[] = data.rules as Rule[];

export function ruleById(id: string): Rule | undefined {
  return RULES.find((r) => r.id === id);
}

/** The rule of a claim's heuristic: that id, else its family (`allocation.fifo` → `allocation`). */
export function ruleFor(heuristic: string): Rule | undefined {
  return ruleById(heuristic) ?? RULES.find((r) => heuristic.startsWith(`${r.id}.`));
}

/** One rule in a "Why am I seeing this?" box, with what it found here. */
export interface Reason {
  rule: Rule;
  /** What the rule found here (a flow's change signals); a lead's are shown with its claim. */
  signals?: string[];
  /** Said instead of the signals when they are not known. */
  note?: string;
  /** The id the engine wrote on the claim, when it is narrower than the rule's
   * (`allocation.fifo` for the rule `allocation`). Shown in Advanced view. */
  heuristic?: string;
}

/** A transaction a verdict rests on. */
export interface WhyRecord {
  label: string;
  id: string;
}

/** The reasons for these rules, leaving out any not found. */
export function reasons(...rules: (Rule | undefined)[]): Reason[] {
  const out: Reason[] = [];
  for (const r of rules) add(out, r);
  return out;
}

function add(out: Reason[], rule: Rule | undefined, extra: Omit<Reason, "rule"> = {}) {
  if (rule && !out.some((r) => r.rule.id === rule.id)) out.push({ rule, ...extra });
}

/** The rule behind a claim: its heuristic's, a label's, or an on-chain fact's. */
export function claimRule(claim: Claim): Rule | undefined {
  switch (claim.kind) {
    case "fact":
      return ruleById("fact");
    case "attribution":
      return ruleById("label");
    case "inference":
      return ruleFor(claim.heuristic);
  }
}

/** The id on an inferred claim, when its rule goes by a shorter one. */
export function claimHeuristic(claim: Claim): Pick<Reason, "heuristic"> {
  return claim.kind === "inference" && claimRule(claim)?.id !== claim.heuristic ? { heuristic: claim.heuristic } : {};
}

/** Why a lead says what it says: its claim's rule, and the allocation or swap its amount
 * rests on when it is not the claim's own. */
export function leadReasons(t: Trace, lead: MLead): Reason[] {
  const out: Reason[] = [];
  add(out, claimRule(lead.claim), claimHeuristic(lead.claim));
  if (t.chain !== "bitcoin" && assetKey(lead.asset) !== assetKey(t.seedAsset)) add(out, ruleById("swap"));
  if (isAllocated(t, lead)) add(out, ruleById("allocation"));
  return out;
}

/** The transactions a lead's verdict rests on (its route is listed apart). */
export function leadRecords(lead: MLead): WhyRecord[] {
  const out: WhyRecord[] = [];
  const mixed = "where the traced funds were first mixed with other funds or swapped";
  if (lead.txid)
    out.push({ label: lead.mixed_in === lead.txid ? `The transaction that reached it, and ${mixed}` : "The transaction that reached it", id: lead.txid });
  if (lead.mixed_in && lead.mixed_in !== lead.txid) out.push({ label: mixed[0]!.toUpperCase() + mixed.slice(1), id: lead.mixed_in });
  return out;
}

/** Why a flow is drawn as it is: change and peel steps (Bitcoin), swaps (account chains) and
 * amounts that are allocations. `mixed`: Bitcoin, whether the transfer's funds were mixed. */
export function edgeReasons(t: Trace, e: MEdge, mixed = false): Reason[] {
  const out: Reason[] = [];
  if (e.role.role === "change") {
    const signals = e.role.evidence ?? [];
    add(
      out,
      ruleById("change"),
      signals.length > 0
        ? { signals }
        : { note: "This trace was made before the signals for each change output were recorded. Run it again to see them." },
    );
  }
  if (e.peel) add(out, ruleById("peel"));
  if (e.role.role === "swap") add(out, ruleById("swap"));
  const allocated = t.chain === "bitcoin" ? mixed || e.mixed_in !== null : e.mixed_in !== null && !isCertain(e);
  if (allocated) add(out, ruleById("allocation"));
  return out;
}

/** Bitcoin: whether the traced funds on a transfer were mixed with other funds (its flows
 * say where). Account chains carry it on the edge. */
export function edgeMixed(t: Trace, e: MEdge): boolean {
  if (t.chain !== "bitcoin") return false;
  const to = nodeById(t, e.target)?.address ?? null;
  return t.flows.some((f) => f.txid === e.txid && f.to === to && !!f.mixed_in);
}

/** The transfers drawn as one line: each one's reasons when it is the only one, else the
 * rules behind any of them (what each found shows when it is drawn on its own). */
export function combinedReasons(t: Trace, edges: MEdge[]): Reason[] {
  if (edges.length === 1) return edgeReasons(t, edges[0]!, edgeMixed(t, edges[0]!));
  const out: Reason[] = [];
  for (const e of edges) for (const r of edgeReasons(t, e, edgeMixed(t, e))) add(out, r.rule);
  return out;
}

/** A Bitcoin transaction's page: the rules behind what it looks like (its shape, its likely
 * change, a peel step). What they found is listed on the page. */
export function txReasons(tx: { shape: { kind: string }; change: unknown; peel: boolean }): Reason[] {
  const shape: Record<string, string> = {
    coinjoin: "coinjoin",
    whirlpool_tx0: "coinjoin.whirlpool_tx0",
    consolidation: "service.tx_shape",
    batch_payout: "service.tx_shape",
  };
  return reasons(
    shape[tx.shape.kind] ? ruleById(shape[tx.shape.kind]!) : undefined,
    tx.change ? ruleById("change") : undefined,
    tx.peel ? ruleById("peel") : undefined,
  );
}

/** Where the method is written down. */
export function sectionText(rule: Rule): string {
  return `TRACING.md §${rule.section}`;
}

/** The rules are this build's list. A saved trace keeps the verdicts of the version that made
 * it, so where that is not the running version (`now`) a threshold printed here can have been
 * different when the trace was made: this says so. Null when the two are the same version. */
export function rulesVersionNote(made: string | null | undefined, now: string | null | undefined): string | null {
  if (made && now && made === now) return null;
  const by = made ? `by ChainTrail ${made}` : "by a version of ChainTrail that did not record its number";
  const as = now ? `as ChainTrail ${now} applies them` : "as the version now running applies them";
  return `This trace was made ${by}; the rules are printed ${as}. A threshold can have been different when the trace was made.`;
}
