// Saving PDF reports (ADR-0014). Loaded only when a report is made: it brings pdf-lib and the
// fonts (bundled into this chunk, so the desktop app needs no file access to read them).

import { call } from "../api/client";
import type { CaseFile, CaseTraceView } from "../api/types";
import { download } from "./export";
import type { AnyTrace } from "./graph";
import { toTrace } from "./model";
import { fontFiles } from "./fonts";
import { ACTIVITY_EVENT } from "./memory";
import { renderPdf } from "./pdf";
import { type TraceContext, caseReport, traceReport } from "./report";

function fileName(parts: string[]): string {
  return `${parts
    .join("-")
    .replace(/[^0-9A-Za-z._-]+/g, "-")
    .replace(/-+/g, "-")
    .replace(/^-|-$/g, "")
    .slice(0, 120)}.pdf`;
}

/** Notes a saved report in the case's activity (ADR-0036). A report not saved is not noted,
 * and a log that cannot be written does not undo the report. */
async function logReport(caseId: string | undefined, text: string, result: string): Promise<void> {
  if (!caseId || result.startsWith("Not saved")) return;
  const noted = await call("case_log", { id: caseId, kind: "report_made", text }).then(
    () => true,
    () => false,
  );
  if (noted) window.dispatchEvent(new Event(ACTIVITY_EVENT));
}

/** Saves a PDF report on one trace (with its case notes when it is saved in a case). `log`:
 * the case and saved trace it belongs to, to note the report in the case's activity. */
export async function exportTracePdf(view: AnyTrace, ctx: TraceContext = {}, log?: { case: string; trace: string }): Promise<string> {
  const t = toTrace(view);
  const doc = traceReport(t, ctx);
  const pdf = await renderPdf(doc, fontFiles());
  const seed = t.seed.split(/[^0-9a-zA-Z]+/).filter(Boolean);
  const name = fileName([
    "chaintrail-report",
    ...(t.chain === "bitcoin" ? [] : [t.chain]),
    t.direction,
    seed[0]?.slice(0, 16) ?? "trace",
  ]);
  // A copy in a plain ArrayBuffer, as Blob wants it.
  const result = await download(name, new Uint8Array(pdf), "application/pdf");
  await logReport(log?.case, `Report on saved trace ${log?.trace ?? ""} saved (PDF)`, result);
  return result;
}

/** Saves a PDF report on a whole case: its notes and every saved trace as it was found. */
export async function exportCasePdf(file: CaseFile): Promise<string> {
  const traces: CaseTraceView[] = [];
  for (const e of file.traces) {
    try {
      traces.push(await call("case_trace", { id: file.id, trace: e.id }));
    } catch {
      // Listed in the report as not readable, never left out silently.
    }
  }
  const pdf = await renderPdf(caseReport(file, traces), fontFiles());
  const result = await download(fileName(["chaintrail-case", file.title, file.id]), new Uint8Array(pdf), "application/pdf");
  await logReport(file.id, "Case report saved (PDF)", result);
  return result;
}
