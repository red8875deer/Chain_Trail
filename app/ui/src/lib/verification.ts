// What a verification of a trace's facts says (ADR-0015/0016), in the words the screen and
// the PDF report both use: never a pass while anything is wrong, unverified or not checked.

import type { Severity, Tally, Verification } from "../api/types";
import { isEvm } from "./assets";
import { formatInt, formatUtc } from "./format";

export type VerdictKind = "passed" | "wrong" | "unverified" | "incomplete";

export interface Verdict {
  kind: VerdictKind;
  title: string;
  text: string;
}

export function count(v: Verification, s: Severity): number {
  return v.findings.filter((f) => f.severity === s).length;
}

export function verdict(v: Verification): Verdict {
  const wrong = count(v, "mismatch");
  const unverified = count(v, "unverified");
  if (wrong > 0)
    return {
      kind: "wrong",
      title: `${formatInt(wrong)} fact${wrong === 1 ? "" : "s"} the trace used ${wrong === 1 ? "is" : "are"} wrong`,
      text: "The data this trace was built on does not match the chain. Do not rely on this trace: run it again, and report the findings below if they persist.",
    };
  if (unverified > 0)
    return {
      kind: "unverified",
      title: `${formatInt(unverified)} fact${unverified === 1 ? "" : "s"} could not be verified`,
      text: "Nothing checked was wrong, but these could not be checked (a source could not answer, or the sources disagree). Treat them as unconfirmed.",
    };
  if (v.gaps.length > 0)
    return {
      kind: "incomplete",
      title: "No wrong fact found, but not everything could be checked",
      text: "Every fact that was checked is right. Some kinds of fact cannot be checked yet (listed below), so this is not a full verification.",
    };
  return {
    kind: "passed",
    title: "Every fact this trace read was checked: none is wrong",
    text: "Checked live against independent sources, not the app's cache.",
  };
}

export const SEVERITY_NAMES: Record<Severity, string> = {
  mismatch: "Wrong",
  unverified: "Not verified",
  note: "Changed since",
};

/** "27 checked: 27 proved" style summary of one kind of fact. */
export function tallyText(t: Tally): string {
  const parts = [
    t.proved > 0 ? `${formatInt(t.proved)} proved from the chain's own data` : "",
    t.agreed > 0 ? `${formatInt(t.agreed)} confirmed by independent sources` : "",
    t.mismatched > 0 ? `${formatInt(t.mismatched)} wrong` : "",
    t.unverified > 0 ? `${formatInt(t.unverified)} not verified` : "",
  ].filter(Boolean);
  return `${formatInt(t.checked)} checked${parts.length ? `: ${parts.join(", ")}` : ""}`;
}

/** The kinds of fact checked, with their tallies (kinds not in this trace left out). */
export function tallies(v: Verification): { label: string; text: string }[] {
  return [
    { label: "Transactions", t: v.transactions },
    { label: "Spends (where outputs went)", t: v.spends },
    { label: "Addresses (activity, contract or not)", t: v.addresses },
    { label: "Address histories (none missing)", t: v.histories ?? { checked: 0, proved: 0, agreed: 0, mismatched: 0, unverified: 0 } },
  ]
    .filter((x) => x.t.checked > 0)
    .map((x) => ({ label: x.label, text: tallyText(x.t) }));
}

/** The keys Settings takes that a verification's gaps say would check more, in the order the screen offers
 * them: Infura, Ethereum's and the rollups' second source (ADR-0023, ADR-0026), then Alchemy, which checks
 * traces read before ADR-0023. Only the gaps' own words count: nothing is offered that no gap asks for. */
export function keysAskedFor(v: Verification): ("Infura" | "Alchemy")[] {
  if (!isEvm(v.chain)) return [];
  return (["Infura", "Alchemy"] as const).filter((k) => v.gaps.some((g) => g.includes(`${k} key`)));
}

export function whenAndWhere(v: Verification): string {
  return `Checked ${formatUtc(v.verified_at)} against ${v.sources.join(", ")} (read live, not the app's cache)${
    v.trace_tip !== null ? `; the trace's chain tip was block ${formatInt(v.trace_tip)}` : ""
  }.`;
}

/** What each word means, for the reader. */
export const VERIFICATION_GUIDE =
  "Proved: the chain's own data shows it (Bitcoin: the transaction hashes to its id, a Merkle proof places it in a block whose proof of work is valid, and both sources name that block). Confirmed: independent sources say the same and none disagrees. Wrong: the sources contradict the data the trace used. Not verified: no source could check it, or they disagree. Changed since: true when the trace ran, different now (for example, spent since).";
