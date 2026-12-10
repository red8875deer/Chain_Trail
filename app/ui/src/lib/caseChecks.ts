// The check before a case report (ADR-0036 stage 5): what a reader of the report should know
// is incomplete, unverified or no longer there. It points out and lists; it never changes or
// leaves out anything, and it does not judge what the investigator wrote.
//
// Everything it says rests on the case's own records: the case file (saved traces, findings,
// notes), the saved traces that could be read, and the case's activity log, where "Verify
// facts" on a saved trace records its outcome. What it looked at is in `CHECKED`, so a clean
// result says no more than that.

import type { ActivityView, CaseFile, CaseTraceEntry, CaseTraceView } from "../api/types";
import { CHAIN_NAMES } from "./assets";
import { formatInt, formatUtc, shortId } from "./format";
import { isGone, recordText } from "./memory";
import { itemsOf, toTrace } from "./model";

/** `stop`: do not rely on it as it stands; `attention`: incomplete or not verified; `note`:
 * worth a look, nothing wrong with the report. */
export type CheckLevel = "stop" | "attention" | "note";

export type CheckKind =
  | "trace_wrong"
  | "trace_unreadable"
  | "trace_partial"
  | "trace_unverified"
  | "trace_part_verified"
  | "trace_check_unclear"
  | "log_damaged"
  | "log_unread"
  | "finding_no_records"
  | "finding_gone"
  | "finding_empty"
  | "finding_questions"
  | "note_unlinked"
  | "trace_no_record"
  | "no_traces";

/** What a check is about, for a link to it. */
export type CheckSubject = { kind: "trace"; trace: string } | { kind: "finding"; finding: string } | { kind: "case" };

export interface CaseCheck {
  kind: CheckKind;
  level: CheckLevel;
  subject: CheckSubject;
  /** What it is about, in words ("Saved trace t1 “Forward from …”"). */
  about: string;
  /** What is the matter, as a sentence that follows `about`. */
  text: string;
}

export const LEVEL_NAMES: Record<CheckLevel, string> = {
  stop: "Do not rely on these as they stand",
  attention: "Incomplete or not verified",
  note: "Worth a look",
};

export const LEVEL_ORDER: CheckLevel[] = ["stop", "attention", "note"];

/** What the check looks at: said with every result, so "nothing pointed out" claims no more. */
export const CHECKED =
  "The check looks at: whether each saved trace can be read, is complete, has a record of what it was made with, and has a check of its facts recorded in this case's activity log, with that check's outcome; whether each finding has an observation or an assessment, and rests on records that are still in the case; open questions listed in findings; and notes on addresses or transactions that no saved trace shows. It does not check the findings themselves, the investigator's notes, or anything on the chain.";

/** How a check of a saved trace's facts came out, as the case's activity log records it. */
export interface VerificationRecord {
  /** When the check ran. */
  at: number;
  /** `unclear`: an entry this version cannot read the outcome of. */
  outcome: "passed" | "wrong" | "incomplete" | "unclear";
  wrong: number;
  unverified: number;
  /** Kinds of fact that could not be checked yet. */
  gaps: number;
}

/** What is known about the checks of the case's saved traces. */
export interface CaseVerifications {
  /** Per saved trace: its latest recorded check; null when none is recorded. A trace that is
   * not in the map could not be looked up. */
  byTrace: Map<string, VerificationRecord | null>;
  /** Lines of the log that could not be read: a check may be missing from it. */
  damaged: number;
}

const count = (x: unknown): number => (typeof x === "number" && Number.isFinite(x) && x >= 0 ? Math.floor(x) : NaN);

/** A "facts verified" entry of the activity log as a record; null for any other entry. */
export function verificationRecord(e: ActivityView): VerificationRecord | null {
  if (e.kind !== "facts_verified") return null;
  const d = (e.data ?? {}) as { passed?: unknown; wrong?: unknown; unverified?: unknown; gaps?: unknown; verified_at?: unknown };
  const wrong = count(d.wrong);
  const unverified = count(d.unverified);
  const gaps = count(d.gaps);
  const at = count(d.verified_at);
  const when = Number.isNaN(at) || at === 0 ? e.at : at;
  if (Number.isNaN(wrong) || Number.isNaN(unverified) || Number.isNaN(gaps) || typeof d.passed !== "boolean")
    return { at: when, outcome: "unclear", wrong: 0, unverified: 0, gaps: 0 };
  // Never a pass while anything is wrong, unverified or not checked, whatever the flag says.
  const outcome = wrong > 0 ? "wrong" : d.passed && unverified === 0 && gaps === 0 ? "passed" : "incomplete";
  return { at: when, outcome, wrong, unverified, gaps };
}

/** The latest check among a saved trace's activity entries (any order); null when none. */
export function latestVerification(entries: ActivityView[]): VerificationRecord | null {
  let best: VerificationRecord | null = null;
  for (const e of entries) {
    const r = verificationRecord(e);
    if (r && (!best || r.at > best.at)) best = r;
  }
  return best;
}

/** A recorded check in a sentence, as the check before a report and the report itself say it. */
export function verificationText(r: VerificationRecord | null): string {
  if (!r)
    return 'No check of its facts is recorded in this case\'s activity log ("Verify facts" on the saved trace does this; a case imported from a file starts a new log, so a check made before is not recorded here).';
  const when = `Its facts were checked ${formatUtc(r.at)}`;
  switch (r.outcome) {
    case "wrong":
      return `${when}: ${formatInt(r.wrong)} fact${r.wrong === 1 ? "" : "s"} the trace used ${r.wrong === 1 ? "was" : "were"} wrong. Do not rely on this trace: run it again, and verify the new one.`;
    case "passed":
      return `${when}: every fact it read was checked against independent sources, and none was wrong.`;
    case "incomplete": {
      const parts = [
        r.unverified > 0 ? `${formatInt(r.unverified)} could not be verified` : "",
        r.gaps > 0 ? `${formatInt(r.gaps)} kind${r.gaps === 1 ? "" : "s"} of fact cannot be checked yet` : "",
      ].filter(Boolean);
      return `${when}: none was wrong, but not everything could be checked${parts.length ? ` (${parts.join("; ")})` : ""}. This is not a full verification.`;
    }
    case "unclear":
      return `A check of its facts is recorded ${formatUtc(r.at)}, but this version of ChainTrail cannot read how it came out. Treat its facts as not verified.`;
  }
}

function traceName(e: Pick<CaseTraceEntry, "id" | "title">): string {
  return `Saved trace ${e.id} “${e.title}”`;
}

/**
 * Everything to point out before a report on the case.
 * `traces`: the saved traces that could be read. `verifications`: null when the activity log
 * could not be read at all.
 */
export function caseChecks(file: CaseFile, traces: CaseTraceView[], verifications: CaseVerifications | null): CaseCheck[] {
  const out: CaseCheck[] = [];
  const findings = file.findings ?? [];
  const read = new Map(traces.map((t) => [t.entry.id, t]));

  if (file.traces.length === 0)
    out.push({
      kind: "no_traces",
      level: "note",
      subject: { kind: "case" },
      about: "The case",
      text: "has no saved traces: the report will hold only the notes and findings.",
    });

  for (const e of file.traces) {
    const subject: CheckSubject = { kind: "trace", trace: e.id };
    const about = traceName(e);
    const saved = read.get(e.id);
    if (!saved) {
      out.push({ kind: "trace_unreadable", level: "stop", subject, about, text: "could not be read. The report says so in its place; nothing of the trace is in it." });
      continue;
    }
    if (e.partial)
      out.push({
        kind: "trace_partial",
        level: "attention",
        subject,
        about,
        text: "is incomplete: it stopped early or lost branches to data errors, so funds can have gone where it does not show. The report marks it as partial.",
      });
    if (!saved.view.data)
      out.push({
        kind: "trace_no_record",
        level: "note",
        subject,
        about,
        text: "has no record of the data source, chain height and label data it was made with (made by an older ChainTrail).",
      });
    if (!verifications) continue;
    if (!verifications.byTrace.has(e.id)) continue;
    const v = verifications.byTrace.get(e.id) ?? null;
    if (v?.outcome === "passed") continue;
    out.push({
      kind: !v ? "trace_unverified" : v.outcome === "wrong" ? "trace_wrong" : v.outcome === "unclear" ? "trace_check_unclear" : "trace_part_verified",
      level: v?.outcome === "wrong" ? "stop" : "attention",
      subject,
      about,
      text: verificationText(v),
    });
  }

  if (!verifications) {
    if (file.traces.length > 0)
      out.push({
        kind: "log_unread",
        level: "attention",
        subject: { kind: "case" },
        about: "The case's activity log",
        text: "could not be read, so this check cannot say whether the facts of the saved traces were verified. The report says the same under each trace.",
      });
  } else {
    const missing = file.traces.filter((e) => read.has(e.id) && !verifications.byTrace.has(e.id));
    if (missing.length > 0)
      out.push({
        kind: "log_unread",
        level: "attention",
        subject: { kind: "case" },
        about: "The case's activity log",
        text: `could not be read for ${missing.map((e) => e.id).join(", ")}, so this check cannot say whether ${missing.length === 1 ? "its" : "their"} facts were verified.`,
      });
    if (verifications.damaged > 0)
      out.push({
        kind: "log_damaged",
        level: "attention",
        subject: { kind: "case" },
        about: "The case's activity log",
        text: `has ${formatInt(verifications.damaged)} line${verifications.damaged === 1 ? "" : "s"} that could not be read. A check of a trace's facts recorded there would be missing here.`,
      });
  }

  for (const f of findings) {
    const subject: CheckSubject = { kind: "finding", finding: f.id };
    const about = `Finding ${f.id} “${f.title}”`;
    if (!f.observation.trim() && !f.assessment.trim())
      out.push({ kind: "finding_empty", level: "attention", subject, about, text: "has neither an observation nor an assessment: the report prints its title only." });
    if (f.records.length === 0)
      out.push({
        kind: "finding_no_records",
        level: "attention",
        subject,
        about,
        text: "has no records linked to it, so a reader cannot check what it rests on. The report says so under it.",
      });
    const gone = f.records.filter((r) => isGone(file, r));
    if (gone.length > 0)
      out.push({
        kind: "finding_gone",
        level: "attention",
        subject,
        about,
        text: `rests on ${gone.length === 1 ? "a record" : `${formatInt(gone.length)} records`} no longer in the case (${gone.map((r) => recordText(file, r)).join("; ")}). The report lists ${gone.length === 1 ? "it" : "them"} as such.`,
      });
    if (f.questions.trim())
      out.push({ kind: "finding_questions", level: "note", subject, about, text: "lists open questions. The report prints them under the finding." });
  }

  // A note on something no saved trace shows. Only said when every saved trace of that chain
  // could be read: otherwise this check cannot tell.
  const shown = new Map<string, Set<string>>();
  for (const t of traces) {
    const m = toTrace(t.view);
    const set = shown.get(m.chain) ?? new Set<string>();
    itemsOf(m).forEach((x) => set.add(x));
    shown.set(m.chain, set);
  }
  for (const a of file.annotations) {
    if (file.traces.some((e) => e.chain === a.chain && !read.has(e.id))) continue;
    if (shown.get(a.chain)?.has(a.item)) continue;
    out.push({
      kind: "note_unlinked",
      level: "note",
      subject: { kind: "case" },
      about: `The note on ${a.target === "address" ? "address" : "transaction"} ${shortId(a.item, 10, 8)} (${CHAIN_NAMES[a.chain]})`,
      text: "is about something no saved trace of the case shows. The report prints it with the other notes.",
    });
  }

  return out.sort((a, b) => LEVEL_ORDER.indexOf(a.level) - LEVEL_ORDER.indexOf(b.level));
}

/** The checks of one level, in the order found. */
export function byLevel(checks: CaseCheck[]): { level: CheckLevel; checks: CaseCheck[] }[] {
  return LEVEL_ORDER.map((level) => ({ level, checks: checks.filter((c) => c.level === level) })).filter((g) => g.checks.length > 0);
}

/** One check as a line of text ("Saved trace t1 “…” is incomplete: …"). */
export function checkLine(c: CaseCheck): string {
  // A sentence of its own after the name where the text starts one.
  return /^[a-z]/.test(c.text) ? `${c.about} ${c.text}` : `${c.about}: ${c.text}`;
}
