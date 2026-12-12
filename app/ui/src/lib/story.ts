// The story view (ADR-0041): a trace told in plain words, for someone who has never read a
// transaction graph. The short answer first (where the traced funds ended up), then the route
// to one end step by step, then what the trace establishes and what it does not.
//
// Everything here is written from the report through the same records the other views use
// (`Trace`, `routeTable`, a lead's claim): nothing is worked out that the report does not say.
// Amounts after mixing or a swap are shares under the allocation rule, and say so; a label is
// named as a label; an inference says it is one, with its confidence.

import type { Confidence } from "../api/types";
import { formatShare, formatUnitsShort, formatUtcDate, shortId } from "./format";
import { CONFIDENCE_NAMES, CRIME_CATEGORIES, describeClaim, leadKindExplanation, leadKindName } from "./meaning";
import { type MAsset, type MLead, type Trace, RULE_NAMES } from "./model";
import { type RouteEnd, type RouteRow, LONG_GAP, days, routeTable } from "./routeTable";

/** Transfers that follow each other within this many seconds are told as one step. A way of
 * telling, not a heuristic: it decides nothing, and the step says it. */
export const QUICK_STEP = 3600;
/** A rest at an address this long or longer is said before the step that ends it. */
export const REST_SAID = 86_400;

/** What an end of the trace is, for the short answer. */
export type OutcomeGroup = "exchange" | "service" | "mixer" | "flagged" | "held" | "open" | "origin";

export interface Outcome {
  group: OutcomeGroup;
  /** The leads in it, largest first (indexes into `Trace.leads`). */
  leads: number[];
  /** Their seed equivalents together. */
  equiv: bigint;
  /** One sentence: what share went where. */
  text: string;
  /** The same in a few words, without the share: "Reached exchanges". */
  label: string;
  /** The names of the ends (lead titles), each once, largest first; at most five. */
  names: string[];
}

export interface StoryAnswer {
  /** The headline: the largest group's sentence, or the exchanges' when any were reached. */
  headline: string;
  outcomes: Outcome[];
  /** Fees, and traced amounts too small to follow (small branches), together. */
  rest: bigint;
  /** The traced amount, as the report counts it. */
  total: bigint;
}

/** How a step's amount is known. */
export type StepBasis =
  | { kind: "fact" }
  | { kind: "allocation"; rule: string }
  | { kind: "inferred"; what: string; confidence: Confidence };

export interface StoryStep {
  /** Route table rows (transfers) told in this step. */
  rows: RouteRow[];
  /** The step in one or two sentences. */
  text: string;
  /** Said before the step: how long the funds sat at the address it starts from. */
  rest: string | null;
  time: number | null;
  amount: bigint;
  asset: MAsset;
  basis: StepBasis;
}

export interface StoryEnd {
  lead: number;
  /** "Endpoint", "Not followed", … */
  kind: string;
  title: string;
  /** What the end means, as the details panel says it. */
  meaning: string;
  /** How the end's verdict is known: "On-chain fact", "Inferred", "Label". */
  claimKind: string;
  claimText: string;
  confidence: Confidence;
  amount: bigint;
  asset: MAsset;
  share: string;
}

export interface StoryRoute {
  lead: number;
  intro: string;
  steps: StoryStep[];
  end: StoryEnd;
  known: string[];
  notKnown: string[];
}

const SERVICE_ORIGIN = new Set(["mined", "burned"]);

/** Which group a lead belongs to. */
export function outcomeGroup(l: MLead): OutcomeGroup {
  switch (l.kind.kind) {
    case "at_rest":
      return "held";
    case "unexplored":
      return "open";
    case "mined":
    case "burned":
      return "origin";
    case "endpoint":
      if (l.category === "exchange") return "exchange";
      if (l.category === "mixer") return "mixer";
      if (l.category === "sanctioned" || (l.category && CRIME_CATEGORIES.has(l.category))) return "flagged";
      return "service";
  }
}

function groupLabel(g: OutcomeGroup, forward: boolean): string {
  switch (g) {
    case "exchange":
      return forward ? "Reached exchanges (labelled or detected)" : "Came from exchanges (labelled or detected)";
    case "service":
      return forward ? "Reached other services (labelled or likely)" : "Came from other services (labelled or likely)";
    case "mixer":
      return forward ? "Went into a mixer" : "Came out of a mixer";
    case "flagged":
      return forward ? "Reached sanctioned or crime-linked addresses" : "Came from sanctioned or crime-linked addresses";
    case "held":
      return "Still held where it arrived";
    case "open":
      return forward ? "Not followed to its end" : "Not traced further back";
    case "origin":
      return forward ? "Destroyed (burned)" : "Newly created (mined or issued)";
  }
}

function groupText(g: OutcomeGroup, share: string, forward: boolean): string {
  switch (g) {
    case "exchange":
      return forward
        ? `${share} reached addresses labelled or detected as exchanges.`
        : `${share} came from addresses labelled or detected as exchanges.`;
    case "service":
      return forward ? `${share} reached other services, labelled or likely.` : `${share} came from other services, labelled or likely.`;
    case "mixer":
      return forward
        ? `${share} went into a mixer, where it cannot be followed reliably.`
        : `${share} came out of a mixer, which cannot be traced back reliably.`;
    case "flagged":
      return forward
        ? `${share} reached addresses on sanctions lists or linked to crime.`
        : `${share} came from addresses on sanctions lists or linked to crime.`;
    case "held":
      return `${share} is still held where it arrived.`;
    case "open":
      return forward
        ? `${share} was not followed to its end: the trace stopped at its limits.`
        : `${share} was not traced further back: the trace stopped at its limits.`;
    case "origin":
      return forward ? `${share} was destroyed (burned).` : `${share} was newly created (mined or issued).`;
  }
}

/** Where the traced funds ended up, largest share first. */
export function storyAnswer(t: Trace): StoryAnswer {
  const forward = t.direction === "forward";
  const total = t.seedAmount;
  const by = new Map<OutcomeGroup, number[]>();
  t.leads.forEach((l, i) => {
    const g = outcomeGroup(l);
    by.set(g, [...(by.get(g) ?? []), i]);
  });
  const outcomes: Outcome[] = [...by.entries()].map(([group, leads]) => {
    leads.sort((a, b) => (t.leads[b]!.equiv > t.leads[a]!.equiv ? 1 : t.leads[b]!.equiv < t.leads[a]!.equiv ? -1 : a - b));
    const equiv = leads.reduce((s, i) => s + t.leads[i]!.equiv, 0n);
    const names = [...new Set(leads.map((i) => t.leads[i]!.title))].slice(0, 5);
    return { group, leads, equiv, names, text: groupText(group, formatShare(equiv, total), forward), label: groupLabel(group, forward) };
  });
  outcomes.sort((a, b) => (b.equiv > a.equiv ? 1 : b.equiv < a.equiv ? -1 : 0));
  const inLeads = outcomes.reduce((s, o) => s + o.equiv, 0n);
  const rest = total > inLeads ? total - inLeads : 0n;
  const exchanges = outcomes.find((o) => o.group === "exchange");
  const first = exchanges ?? outcomes[0];
  return {
    headline: first ? first.text : "The trace found no end for these funds.",
    outcomes,
    rest,
    total,
  };
}

/** A point of the route in words: its name (a label or a lead's title) and short address. */
export function endName(e: RouteEnd): string {
  const short = e.address ? shortId(e.address, 8, 6) : null;
  if (!e.address) return e.name;
  if (e.name === short || e.name === e.address) return `address ${short}`;
  return `${e.name} (${short})`;
}

function amountText(amount: bigint, asset: MAsset): string {
  return `${formatUnitsShort(amount, asset.decimals)} ${asset.symbol}`;
}

/** A length of time in plain words, from minutes to months. */
export function duration(seconds: number): string {
  if (seconds < 60) return "under a minute";
  if (seconds < 3600) {
    const m = Math.round(seconds / 60);
    return m === 1 ? "1 minute" : `${m} minutes`;
  }
  if (seconds < 86_400) {
    const h = Math.round(seconds / 3600);
    return h === 1 ? "1 hour" : `${h} hours`;
  }
  return days(seconds);
}

function rowBasis(t: Trace, r: RouteRow): StepBasis {
  if (r.role.role === "change") return { kind: "inferred", what: "likely change back to the sender", confidence: r.role.confidence };
  if (r.basis === "allocation") return { kind: "allocation", rule: RULE_NAMES[t.rule].toLowerCase() };
  return { kind: "fact" };
}

/** The weaker of two ways of knowing: an inference over a share over a fact. */
function weaker(a: StepBasis, b: StepBasis): StepBasis {
  const rank = (x: StepBasis) => (x.kind === "fact" ? 0 : x.kind === "allocation" ? 1 : 2);
  return rank(b) > rank(a) ? b : a;
}

function rowText(r: RouteRow): string {
  const amount = amountText(r.amount, r.asset);
  switch (r.role.role) {
    case "bridge":
      return `${amount} was sent into a bridge to another chain.`;
    case "swap":
      return r.to.kind === "swap" ? `${amount} was given in a swap.` : `${amount} came out of a swap.`;
    case "change":
      return `${amount} went back to the sender, likely as change (inferred, ${CONFIDENCE_NAMES[r.role.confidence].toLowerCase()} confidence).`;
    default:
      return r.from.node === r.to.node
        ? `${amount} stayed at ${endName(r.to)}.`
        : `${amount} moved from ${endName(r.from)} to ${endName(r.to)}.`;
  }
}

/** The route to one lead, told step by step; null when the lead is not in the trace. */
export function storyRoute(t: Trace, leadIndex: number): StoryRoute | null {
  const lead = t.leads[leadIndex];
  const table = routeTable(t, leadIndex);
  if (!lead || !table) return null;
  const forward = t.direction === "forward";
  const rows = table.rows;

  // Group transfers that follow each other quickly; a long rest always starts a new step.
  const groups: RouteRow[][] = [];
  for (const r of rows) {
    const last = groups[groups.length - 1];
    const prev = last?.[last.length - 1];
    const quick =
      prev !== undefined &&
      r.role.role === "payment" &&
      prev.role.role === "payment" &&
      prev.to.node === r.from.node &&
      r.time !== null &&
      prev.time !== null &&
      r.time - prev.time < QUICK_STEP &&
      (r.held === null || r.held < QUICK_STEP);
    if (quick) last!.push(r);
    else groups.push([r]);
  }

  const steps: StoryStep[] = groups.map((g) => {
    const first = g[0]!;
    const last = g[g.length - 1]!;
    const basis = g.map((r) => rowBasis(t, r)).reduce(weaker);
    let text: string;
    if (g.length === 1) text = rowText(first);
    else {
      const span = first.time !== null && last.time !== null ? last.time - first.time : null;
      text = `${amountText(last.amount, last.asset)} moved through ${g.length} addresses${span !== null ? ` in ${duration(span)}` : ""}, from ${endName(first.from)} to ${endName(last.to)}.`;
    }
    const held = first.held;
    const rest =
      held !== null && held >= REST_SAID && !first.from.seed
        ? held >= LONG_GAP
          ? `The funds sat at ${endName(first.from)} for ${days(held)} before moving on.`
          : `After ${duration(held)} at ${endName(first.from)}:`
        : null;
    return { rows: g, text, rest, time: first.time, amount: last.amount, asset: last.asset, basis };
  });

  const seedText = amountText(t.seedAmount, t.seedAsset);
  const date = table.startTime !== null ? ` on ${formatUtcDate(table.startTime)}` : "";
  const intro = forward
    ? `The trace starts from ${seedText} paid${date} and follows it forward, ${rows.length === 1 ? "1 transfer" : `${rows.length} transfers`} to this end.`
    : `The trace starts from ${seedText} received${date} and follows where it came from, ${rows.length === 1 ? "1 transfer" : `${rows.length} transfers`} back to this end.`;

  const claim = describeClaim(lead.claim);
  const end: StoryEnd = {
    lead: leadIndex,
    kind: leadKindName(lead.kind, t.chain),
    title: lead.title,
    meaning: leadKindExplanation(lead.kind, lead.category, t.direction, t.chain, lead.title),
    claimKind: claim.kind,
    claimText: claim.headline,
    confidence: lead.confidence,
    amount: lead.amount,
    asset: lead.asset,
    share: formatShare(lead.equiv, t.seedAmount),
  };

  const facts = rows.filter((r) => r.basis !== "allocation" && r.role.role !== "change" && !r.cross).length;
  const known: string[] = [];
  if (facts > 0)
    known.push(
      facts === rows.length
        ? `Every amount and time on this route, read from the blockchain.`
        : `The amounts of ${facts} of the ${rows.length} transfers and every time on this route, read from the blockchain.`,
    );
  else known.push("The times of every transfer on this route, read from the blockchain.");
  if (lead.claim.kind === "fact") known.push(`${end.kind}: ${lead.title}. Read from the blockchain.`);

  const notKnown: string[] = [];
  if (table.allocatedFrom !== null)
    notKnown.push(
      `Whether these are the same coins. After the funds were mixed with others, amounts are the share the ${RULE_NAMES[t.rule].toLowerCase()} rule counts as traced.`,
    );
  if (lead.claim.kind === "attribution")
    notKnown.push(`Who controls the end for certain. “${lead.title}” is a label from the ${lead.claim.source} pack: a lead, not proof.`);
  if (lead.claim.kind === "inference" && lead.kind.kind === "endpoint")
    notKnown.push(`That the end is what it seems. “${lead.title}” is inferred from how the address behaves (${CONFIDENCE_NAMES[lead.confidence].toLowerCase()} confidence).`);
  if (lead.kind.kind === "endpoint" && !SERVICE_ORIGIN.has(lead.kind.kind) && lead.category !== "mixer" && forward)
    notKnown.push("Who the funds belong to after this point. Only the service's own records show that, usually through a legal request.");
  if (lead.kind.kind === "unexplored")
    notKnown.push("Where the funds went after this point. The trace stopped at its limits; trace onward to find out.");
  if (rows.some((r) => r.from.address && r.from.name === shortId(r.from.address, 8, 6)))
    notKnown.push("Who controls the unlabelled addresses on the way.");

  return { lead: leadIndex, intro, steps, end, known, notKnown };
}

/** The basis of a step in a few words, for its badge. */
export function basisText(b: StepBasis): string {
  switch (b.kind) {
    case "fact":
      return "On-chain fact";
    case "allocation":
      return `Share counted by the ${b.rule} rule`;
    case "inferred":
      return `Inferred: ${b.what}`;
  }
}
