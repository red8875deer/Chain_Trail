// Saving a case report as an HTML file (ADR-0036 stage 5): the same report as the PDF
// (`pdfExport.ts`), written by `html.ts`. Needs neither pdf-lib nor the fonts.

import type { CaseFile } from "../api/types";
import { type CaseReportData, caseReportDoc, loadCaseReportData, logReport, reportFileName, reportLogText } from "./caseReportData";
import { download } from "./export";
import { renderHtml } from "./html";
import type { ReportSection } from "./report";

/** Saves an HTML report on a whole case. `data` and `sections` as for `exportCasePdf`. */
export async function exportCaseHtml(file: CaseFile, data?: CaseReportData, sections?: ReadonlySet<ReportSection>): Promise<string> {
  const doc = caseReportDoc(file, data ?? (await loadCaseReportData(file)), sections);
  const result = await download(reportFileName(["chaintrail-case", file.title, file.id], "html"), renderHtml(doc), "text/html;charset=utf-8");
  await logReport(file.id, reportLogText("HTML", sections), result);
  return result;
}
