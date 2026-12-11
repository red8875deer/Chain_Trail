import { describe, expect, it } from "vitest";
import { LOG_TEXT_MAX, reportFileName, reportLogText } from "./caseReportData";
import { ALL_SECTIONS, REPORT_SECTIONS, type ReportSection } from "./report";

describe("a saved case report's name and log entry (ADR-0036 stage 5)", () => {
  it("names the file from the case's title and id, with nothing a file system refuses", () => {
    expect(reportFileName(["chaintrail-case", "Exchange hack: 2026/03 <draft>", "2026-12-10-a00113"], "pdf")).toBe(
      "chaintrail-case-Exchange-hack-2026-03-draft-2026-12-10-a00113.pdf",
    );
    // No separator survives, so a title cannot name a folder.
    expect(reportFileName(["chaintrail-case", "../..\\etc", "x"], "html")).toBe("chaintrail-case-..-..-etc-x.html");
    const long = reportFileName(["chaintrail-case", "a".repeat(400), "id"], "html");
    expect(long.length).toBeLessThanOrEqual(125);
    expect(long.endsWith(".html")).toBe(true);
  });

  it("says the format, and names the parts left out", () => {
    expect(reportLogText("PDF")).toBe("Case report saved (PDF)");
    expect(reportLogText("HTML", ALL_SECTIONS)).toBe("Case report saved (HTML)");
    const picked = new Set(ALL_SECTIONS);
    picked.delete("method");
    picked.delete("packs");
    expect(reportLogText("HTML", picked)).toBe("Case report saved (HTML; left out: Method, Label packs used)");
  });

  it("fits the log's limit whatever is left out, and still says how many parts were", () => {
    const ids = REPORT_SECTIONS.map((s) => s.id);
    for (let mask = 0; mask < 1 << ids.length; mask++) {
      const picked = new Set<ReportSection>(ids.filter((_, i) => mask & (1 << i)));
      for (const format of ["PDF", "HTML"] as const) {
        const text = reportLogText(format, picked);
        expect(text.length).toBeLessThanOrEqual(LOG_TEXT_MAX);
        const left = ids.length - picked.size;
        if (left > 0) expect(text.includes("left out")).toBe(true);
        else expect(text).toBe(`Case report saved (${format})`);
      }
    }
    expect(reportLogText("PDF", new Set())).toBe("Case report saved (PDF; 10 of the 10 parts that can be left out were left out)");
  });
});
