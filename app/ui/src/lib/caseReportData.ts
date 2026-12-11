// What a case report is made from (ADR-0036 stage 5), read once for the check before the
// report and for the report itself: the saved traces that can be read, and what the case's
// activity log records of the checks of their facts.

import { call } from "../api/client";
import type { ActivityView, CaseFile, CaseTraceView } from "../api/types";
import { type CaseCheck, type CaseVerifications, type VerificationRecord, caseChecks, latestVerification } from "./caseChecks";
import { ACTIVITY_EVENT } from "./memory";
import { type CaseReportOptions, type ReportDoc, type ReportSection, REPORT_SECTIONS, caseReport } from "./report";

export interface CaseReportData {
  /** The saved traces that could be read (one that could not is said so in the report). */
  traces: CaseTraceView[];
  /** Null: the activity log could not be read for any trace. */
  verifications: CaseVerifications | null;
  checks: CaseCheck[];
  /** The ChainTrail that is running (the report's Method prints its rules); null: not read. */
  appVersion: string | null;
}

const PAGE = 500;

/** A saved trace's latest recorded check: its newest "facts verified" entry (the log answers
 * newest first, a page at a time). */
async function recordedCheck(caseId: string, trace: string): Promise<{ record: VerificationRecord | null; damaged: number }> {
  let damaged = 0;
  for (let skip = 0; ; skip += PAGE) {
    const page = await call("case_activity", { id: caseId, subject: `trace:${trace}`, limit: PAGE, skip });
    damaged = Math.max(damaged, page.damaged);
    const found = latestVerification(page.entries as ActivityView[]);
    if (found || page.entries.length === 0 || skip + page.entries.length >= page.total) return { record: found, damaged };
  }
}

/** A saved trace's latest recorded check, for a report on that trace alone: null when none is
 * recorded, "unknown" when the log could not be read; with the log's unreadable lines. */
export async function recordedFor(caseId: string, trace: string): Promise<{ recorded: VerificationRecord | null | "unknown"; logDamaged: number }> {
  try {
    const r = await recordedCheck(caseId, trace);
    return { recorded: r.record, logDamaged: r.damaged };
  } catch {
    return { recorded: "unknown", logDamaged: 0 };
  }
}

/** Reads what the report needs and runs the check. Nothing here fails the report: what cannot
 * be read is pointed out by the check and said in the report. */
export async function loadCaseReportData(file: CaseFile): Promise<CaseReportData> {
  const traces: CaseTraceView[] = [];
  const byTrace = new Map<string, VerificationRecord | null>();
  let damaged = 0;
  for (const e of file.traces) {
    try {
      traces.push(await call("case_trace", { id: file.id, trace: e.id }));
    } catch {
      // Listed in the report as not readable, never left out silently.
    }
    try {
      const r = await recordedCheck(file.id, e.id);
      byTrace.set(e.id, r.record);
      damaged = Math.max(damaged, r.damaged);
    } catch {
      // Not in the map: the check and the report say its verification is not known.
    }
  }
  const verifications = file.traces.length > 0 && byTrace.size === 0 ? null : { byTrace, damaged };
  const appVersion = await call("status", {}).then(
    (s) => s.version,
    () => null,
  );
  return { traces, verifications, checks: caseChecks(file, traces, verifications), appVersion };
}

/** The report on the case from what was read, with the parts picked. */
export function caseReportDoc(file: CaseFile, data: CaseReportData, sections?: ReadonlySet<ReportSection>, generatedAt = new Date()): ReportDoc {
  const options: CaseReportOptions = { sections, checks: data.checks, verifications: data.verifications, appVersion: data.appVersion };
  return caseReport(file, data.traces, generatedAt, options);
}

/** A file name from words: "chaintrail-case-exchange-hack-2026-….pdf". */
export function reportFileName(parts: string[], extension: "pdf" | "html" | "xlsx"): string {
  return `${parts
    .join("-")
    .replace(/[^0-9A-Za-z._-]+/g, "-")
    .replace(/-+/g, "-")
    .replace(/^-|-$/g, "")
    .slice(0, 120)}.${extension}`;
}

/** The longest text the case's activity log takes for an entry (`MAX_TITLE` in the service's `cases.rs`). */
export const LOG_TEXT_MAX = 200;

/** What the activity log says of a case report that was saved: its format, and the parts left
 * out, by name where the entry has room for the names and by their number where it has not. */
export function reportLogText(format: "PDF" | "HTML" | "Excel", sections?: ReadonlySet<ReportSection>): string {
  const left = sections ? REPORT_SECTIONS.filter((s) => !sections.has(s.id)).map((s) => s.name) : [];
  if (left.length === 0) return `Case report saved (${format})`;
  const named = `Case report saved (${format}; left out: ${left.join(", ")})`;
  if (named.length <= LOG_TEXT_MAX) return named;
  return `Case report saved (${format}; ${left.length} of the ${REPORT_SECTIONS.length} parts that can be left out were left out)`;
}

/** Notes a saved report in the case's activity (ADR-0036). A report not saved is not noted,
 * and a log that cannot be written does not undo the report. */
export async function logReport(caseId: string | undefined, text: string, result: string): Promise<void> {
  if (!caseId || result.startsWith("Not saved")) return;
  const noted = await call("case_log", { id: caseId, kind: "report_made", text }).then(
    () => true,
    () => false,
  );
  if (noted) window.dispatchEvent(new Event(ACTIVITY_EVENT));
}
