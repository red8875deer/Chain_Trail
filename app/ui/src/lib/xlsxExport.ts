// Saving Excel workbooks (ADR-0037): the report and the trace data (`workbook.ts`), written by
// `xlsx.ts`. Needs neither pdf-lib nor the fonts.

import type { CaseFile } from "../api/types";
import { type CaseReportData, loadCaseReportData, logReport, recordedFor, reportFileName, reportLogText } from "./caseReportData";
import { download, provenance, status } from "./export";
import type { AnyTrace } from "./graph";
import { toTrace } from "./model";
import type { ReportSection, TraceContext } from "./report";
import { caseWorkbook, traceWorkbook } from "./workbook";
import { XLSX_TYPE, writeXlsx } from "./xlsx";

/** Saves a workbook on one trace: its report (with its case notes when it is saved in a case)
 * and its data. `log` as for `exportTracePdf`. */
export async function exportTraceXlsx(view: AnyTrace, ctx: TraceContext = {}, log?: { case: string; trace: string }): Promise<string> {
  const t = toTrace(view);
  const recorded = log && !ctx.verification ? await recordedFor(log.case, log.trace) : {};
  const generatedAt = new Date();
  const { doc, sheets } = traceWorkbook(t, { ...ctx, ...recorded }, provenance(t, await status(), generatedAt), generatedAt);
  const seed = t.seed.split(/[^0-9a-zA-Z]+/).filter(Boolean);
  const name = reportFileName(["chaintrail-report", ...(t.chain === "bitcoin" ? [] : [t.chain]), t.direction, seed[0]?.slice(0, 16) ?? "trace"], "xlsx");
  const result = await download(name, writeXlsx(sheets, { title: doc.title, created: generatedAt }), XLSX_TYPE);
  await logReport(log?.case, `Report on saved trace ${log?.trace ?? ""} saved (Excel)`, result);
  return result;
}

/** Saves a workbook on a whole case. `data` and `sections` as for `exportCasePdf`. */
export async function exportCaseXlsx(file: CaseFile, data?: CaseReportData, sections?: ReadonlySet<ReportSection>): Promise<string> {
  const generatedAt = new Date();
  const { doc, sheets } = caseWorkbook(file, data ?? (await loadCaseReportData(file)), sections, generatedAt);
  const result = await download(reportFileName(["chaintrail-case", file.title, file.id], "xlsx"), writeXlsx(sheets, { title: doc.title, created: generatedAt }), XLSX_TYPE);
  await logReport(file.id, reportLogText("Excel", sections), result);
  return result;
}
