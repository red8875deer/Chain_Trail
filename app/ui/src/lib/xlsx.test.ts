import { describe, expect, it } from "vitest";
import { CELL_MAX, columnName, crc32, fitCell, safeSheetName, workbookFiles, writeXlsx, xmlText } from "./xlsx";
import { sheetRows, unzip } from "./xlsxRead.test-util";

const meta = { title: "Test & <book>", created: new Date(Date.UTC(2026, 11, 11, 12, 0, 0)) };

describe("the xlsx writer", () => {
  it("computes the standard CRC-32", () => {
    expect(crc32(new TextEncoder().encode("123456789"))).toBe(0xcbf43926);
    expect(crc32(new Uint8Array())).toBe(0);
  });

  it("names columns as a spreadsheet does", () => {
    expect([0, 25, 26, 27, 51, 52, 701, 702, 16383].map(columnName)).toEqual(["A", "Z", "AA", "AB", "AZ", "BA", "ZZ", "AAA", "XFD"]);
  });

  it("escapes text, keeps Excel's escapes literal and writes what XML cannot hold as code points", () => {
    expect(xmlText(`a<b>&"c"`)).toBe("a&lt;b&gt;&amp;&quot;c&quot;");
    expect(xmlText("x\u0001y\u001fz")).toBe("xU+0001yU+001Fz");
    expect(xmlText("tab\tand\nline")).toBe("tab\tand\nline");
    expect(xmlText("_x0041_")).toBe("_x005F_x0041_");
    expect(xmlText("😀 \ud800")).toBe("😀 U+D800");
  });

  it("cuts a text longer than a cell takes and says so", () => {
    const long = "a".repeat(CELL_MAX + 500);
    const cut = fitCell(long);
    expect(cut.length).toBeLessThanOrEqual(CELL_MAX);
    expect(cut).toMatch(/cut here: \d+ more characters/);
    expect(fitCell("short")).toBe("short");
  });

  it("makes sheet names Excel accepts, each once", () => {
    const taken = new Set<string>();
    expect(safeSheetName("Leads", taken)).toBe("Leads");
    expect(safeSheetName("leads", taken)).toBe("leads 2");
    expect(safeSheetName("a/b:c*d?[e]", taken)).toBe("a b c d  e");
    expect(safeSheetName("x".repeat(40), taken)).toHaveLength(31);
    expect(safeSheetName("", taken)).toBe("Sheet");
  });

  it("writes a valid package: every part listed, every CRC right, cells as written", () => {
    const bytes = writeXlsx(
      [
        { name: "Report", rows: [[{ v: "Title", style: "title", span: 3 }], ["=1+1", 42, null, "+cmd"]], widths: [10, 20, 30], fitRows: true, breaks: [1] },
        { name: "Leads", header: true, rows: [["lead", "amount", "hops"], ["Exchange", "0.00012345678901234567", 3]] },
      ],
      meta,
    );
    expect(bytes[0]).toBe(0x50);
    expect(bytes[1]).toBe(0x4b);
    const files = unzip(bytes, crc32);
    expect([...files.keys()]).toEqual([
      "[Content_Types].xml",
      "_rels/.rels",
      "docProps/core.xml",
      "docProps/app.xml",
      "xl/workbook.xml",
      "xl/_rels/workbook.xml.rels",
      "xl/styles.xml",
      "xl/worksheets/sheet1.xml",
      "xl/worksheets/sheet2.xml",
    ]);
    const types = files.get("[Content_Types].xml")!;
    expect(types).toContain('PartName="/xl/worksheets/sheet2.xml"');
    expect(files.get("docProps/core.xml")).toContain("<dc:title>Test &amp; &lt;book&gt;</dc:title>");
    const wb = files.get("xl/workbook.xml")!;
    expect(wb).toContain('<sheet name="Report" sheetId="1" r:id="rId1"/>');
    expect(wb).toContain(`<definedName name="_xlnm._FilterDatabase" localSheetId="1" hidden="1">'Leads'!$A$1:$C$2</definedName>`);
    const s1 = files.get("xl/worksheets/sheet1.xml")!;
    // A formula-like text stays text: no cell holds a formula.
    expect(s1).not.toContain("<f>");
    expect(sheetRows(s1)).toEqual([["Title"], ["=1+1", 42, null, "+cmd"]]);
    expect(s1).toContain('<mergeCell ref="A1:C1"/>');
    expect(s1).toContain('<brk id="1" max="16383" man="1"/>');
    const s2 = files.get("xl/worksheets/sheet2.xml")!;
    expect(sheetRows(s2)).toEqual([
      ["lead", "amount", "hops"],
      ["Exchange", "0.00012345678901234567", 3],
    ]);
    expect(s2).toContain('<pane ySplit="1" topLeftCell="A2" activePane="bottomLeft" state="frozen"/>');
    expect(s2).toContain('<autoFilter ref="A1:C2"/>');
  });

  it("gives the same bytes for the same workbook", () => {
    const sheet = { name: "A", rows: [["x"]] };
    expect(writeXlsx([sheet], meta)).toEqual(writeXlsx([sheet], meta));
  });

  it("refuses a workbook without sheets and a number that is not finite", () => {
    expect(() => workbookFiles([], meta)).toThrow();
    expect(() => writeXlsx([{ name: "A", rows: [[Number.NaN]] }], meta)).toThrow();
  });

  it("sizes rows of wrapped text, up to Excel's highest row", () => {
    const xml = workbookFiles([{ name: "R", widths: [10], fitRows: true, rows: [[{ v: "word ".repeat(30), style: "wrap" }], [{ v: "x\n".repeat(400), style: "wrap" }]] }], meta).find(
      ([p]) => p === "xl/worksheets/sheet1.xml",
    )![1];
    expect(xml).toMatch(/<row r="1" ht="\d+" customHeight="1">/);
    expect(xml).toContain('<row r="2" ht="409" customHeight="1">');
  });
});
