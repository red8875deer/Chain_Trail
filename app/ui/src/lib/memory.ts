// The investigation's memory around its traces (ADR-0036, stage 2): findings, bookmarks and
// the records they point to, in words and as links. Findings and bookmarks are the
// investigator's own; ChainTrail never writes, scores or upgrades them.

import type { ActivityKind, CaseFile, CaseFinding, Chain, FindingConfidence, RecordRef } from "../api/types";
import { CHAIN_NAMES } from "./assets";
import { shortId } from "./format";
import type { Route } from "./route";

export const CONFIDENCE_NAMES: Record<FindingConfidence, string> = { low: "Low", moderate: "Moderate", high: "High" };

/** Where a record opens. Addresses and transactions open on their chain; saved traces and
 * leads in the case. A finding has no page of its own (it is shown on the case page). */
export function recordRoute(caseId: string, r: RecordRef): Route | null {
  switch (r.kind) {
    case "address":
      return r.chain === "bitcoin"
        ? { page: "address", address: r.address }
        : { page: "aaddress", chain: r.chain, address: r.address };
    case "transaction":
      return r.chain === "bitcoin" ? { page: "tx", txid: r.txid } : { page: "atx", chain: r.chain, hash: r.txid };
    case "trace":
      return { page: "ctrace", id: caseId, trace: r.trace };
    case "lead":
      return { page: "ctrace", id: caseId, trace: r.trace, lead: r.lead };
    case "finding":
      return { page: "case", id: caseId };
  }
}

/** Whether what a record points to is gone from the case (a saved trace or finding removed).
 * Addresses and transactions are on the chain, never gone. */
export function isGone(file: Pick<CaseFile, "traces" | "findings">, r: RecordRef): boolean {
  switch (r.kind) {
    case "trace":
      return !file.traces.some((t) => t.id === r.trace);
    case "lead": {
      const t = file.traces.find((e) => e.id === r.trace);
      return !t || r.lead >= t.leads;
    }
    case "finding":
      return !file.findings.some((f) => f.id === r.finding);
    default:
      return false;
  }
}

/** A record in words: "Address bc1q…xyz on Bitcoin", "Lead 3 of “Forward from …” (t2)".
 * Whether it is still in the case is `isGone`'s to say (`recordLine` says both). */
export function recordText(file: Pick<CaseFile, "traces" | "findings">, r: RecordRef): string {
  const trace = (id: string) => {
    const t = file.traces.find((e) => e.id === id);
    return t ? `“${t.title}” (${id})` : id;
  };
  switch (r.kind) {
    case "address":
      return `Address ${shortId(r.address, 10, 8)} on ${CHAIN_NAMES[r.chain]}`;
    case "transaction":
      return `Transaction ${shortId(r.txid, 10, 8)} on ${CHAIN_NAMES[r.chain]}`;
    case "trace":
      return `Saved trace ${trace(r.trace)}`;
    case "lead":
      return `Lead ${r.lead + 1} of ${trace(r.trace)}`;
    case "finding": {
      const f = file.findings.find((x) => x.id === r.finding);
      return f ? `Finding ${f.id}: ${f.title}` : `Finding ${r.finding}`;
    }
  }
}

/** A record in words, marked when what it points to is no longer in the case. */
export function recordLine(file: Pick<CaseFile, "traces" | "findings">, r: RecordRef): string {
  return `${recordText(file, r)}${isGone(file, r) ? " (no longer in the case)" : ""}`;
}

export function sameRecord(a: RecordRef, b: RecordRef): boolean {
  return JSON.stringify(a) === JSON.stringify(b);
}

/** The record for an address or transaction as a trace shows it. */
export function itemRecord(chain: Chain, target: "address" | "transaction", item: string): RecordRef {
  return target === "address" ? { kind: "address", chain, address: item } : { kind: "transaction", chain, txid: item };
}

/** The activity log's subject for an address or transaction note. */
export function noteSubject(chain: Chain, target: "address" | "transaction", item: string): string {
  return `note:${chain}:${target}:${item}`;
}

/** Where an activity entry's subject opens, if anywhere. */
export function subjectRoute(caseId: string, subject: string): Route | null {
  const [kind, ...rest] = subject.split(":");
  if (kind === "trace" && rest[0]) return { page: "ctrace", id: caseId, trace: rest[0] };
  if (kind === "note" && rest.length >= 3) {
    const [chain, target, ...item] = rest;
    const r = itemRecord(chain as Chain, target === "address" ? "address" : "transaction", item.join(":"));
    return chain && chain in CHAIN_NAMES ? recordRoute(caseId, r) : null;
  }
  return null;
}

/** Sent on `window` when something was noted in a case's activity without changing the case
 * file (a report made), so an open activity list reads it again. */
export const ACTIVITY_EVENT = "chaintrail-activity";

/** Activity kinds by what the investigator filters on. */
export const ACTIVITY_GROUPS: { name: string; kinds: ActivityKind[] }[] = [
  { name: "Traces", kinds: ["trace_saved", "trace_renamed", "trace_note_changed", "trace_removed", "facts_verified"] },
  { name: "Notes", kinds: ["case_notes_changed", "note_written", "note_changed", "note_removed"] },
  {
    name: "Findings and bookmarks",
    kinds: ["finding_added", "finding_changed", "finding_removed", "bookmark_added", "bookmark_removed"],
  },
  { name: "Case", kinds: ["case_created", "case_imported", "case_renamed", "case_exported", "report_made", "other"] },
];

/** A finding read from the log (the version an edit replaced), if it has the expected shape. */
export function asFinding(v: unknown): CaseFinding | null {
  const f = v as Partial<CaseFinding> | null;
  if (!f || typeof f !== "object" || typeof f.id !== "string" || typeof f.title !== "string") return null;
  const text = (x: unknown) => (typeof x === "string" ? x : "");
  return {
    id: f.id,
    title: f.title,
    observation: text(f.observation),
    records: Array.isArray(f.records) ? f.records : [],
    assessment: text(f.assessment),
    confidence: f.confidence === "low" || f.confidence === "moderate" || f.confidence === "high" ? f.confidence : null,
    limitations: text(f.limitations),
    questions: text(f.questions),
    created_at: typeof f.created_at === "number" ? f.created_at : 0,
    updated_at: typeof f.updated_at === "number" ? f.updated_at : 0,
  };
}
