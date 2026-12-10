// Saving PDF reports (ADR-0014). Loaded only when a report is made: it brings pdf-lib and the
// fonts (bundled into this chunk, so the desktop app needs no file access to read them).

import type { CaseFile } from "../api/types";
import { type CaseReportData, caseReportDoc, loadCaseReportData, logReport, recordedFor, reportFileName, reportLogText } from "./caseReportData";
import { download } from "./export";
import type { AnyTrace } from "./graph";
import { toTrace } from "./model";
import { fontFiles } from "./fonts";
import { renderPdf } from "./pdf";
import { type ReportSection, type TraceContext, traceReport } from "./report";

/** Saves a PDF report on one trace (with its case notes when it is saved in a case). `log`:
 * the case and saved trace it belongs to, to note the report in the case's activity, and to
 * say how the trace's latest recorded check came out when none was run just now. */
export async function exportTracePdf(view: AnyTrace, ctx: TraceContext = {}, log?: { case: string; trace: string }): Promise<string> {
  const t = toTrace(view);
  const recorded = log && !ctx.verification ? await recordedFor(log.case, log.trace) : {};
  const doc = traceReport(t, { ...ctx, ...recorded });
  const pdf = await renderPdf(doc, fontFiles());
  const seed = t.seed.split(/[^0-9a-zA-Z]+/).filter(Boolean);
  const name = reportFileName(["chaintrail-report", ...(t.chain === "bitcoin" ? [] : [t.chain]), t.direction, seed[0]?.slice(0, 16) ?? "trace"], "pdf");
  // A copy in a plain ArrayBuffer, as Blob wants it.
  const result = await download(name, new Uint8Array(pdf), "application/pdf");
  await logReport(log?.case, `Report on saved trace ${log?.trace ?? ""} saved (PDF)`, result);
  return result;
}

/** Saves a PDF report on a whole case: its notes and findings, and every saved trace as it was
 * found. `data`: what the check before the report already read (read here when absent);
 * `sections`: the parts to print (all when absent). */
export async function exportCasePdf(file: CaseFile, data?: CaseReportData, sections?: ReadonlySet<ReportSection>): Promise<string> {
  const doc = caseReportDoc(file, data ?? (await loadCaseReportData(file)), sections);
  const pdf = await renderPdf(doc, fontFiles());
  const result = await download(reportFileName(["chaintrail-case", file.title, file.id], "pdf"), new Uint8Array(pdf), "application/pdf");
  await logReport(file.id, reportLogText("PDF", sections), result);
  return result;
}
