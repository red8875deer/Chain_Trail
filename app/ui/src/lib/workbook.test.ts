import { describe, expect, it } from "vitest";
import type { AccountTraceView, CaseFile, CaseTraceView, TraceView } from "../api/types";
import forward from "../../fixtures/btc_trace_forward.json";
import bridge from "../../fixtures/eth_trace_bridge.json";
import exchange10 from "../../fixtures/eth_trace_exchange10.json";
import { caseChecks } from "./caseChecks";
import { leadsTable, provenance } from "./export";
import { toTrace } from "./model";
import { type Block, ALL_SECTIONS, type ReportSection, traceReport } from "./report";
import { WORKBOOK_GUIDE, caseWorkbook, reportSheet, traceWorkbook } from "./workbook";
import { crc32, writeXlsx } from "./xlsx";
import { sheetRows, unzip } from "./xlsxRead.test-util";

const btc = forward as unknown as TraceView;
const eth = exchange10 as unknown as AccountTraceView;
const crossChain = bridge as unknown as AccountTraceView;
const when = new Date(1_764_100_000_000);

/** Every text a block prints. */
function texts(blocks: Block[]): string[] {
  return blocks.flatMap((b) => {
    switch (b.kind) {
      case "title":
      case "heading":
      case "text":
        return [b.text];
      case "fields":
        return b.rows.flatMap((r) => [r.label, r.value]);
      case "list":
        return b.items.map((i) => `- ${i}`);
      case "table":
        return [...b.columns.map((c) => c.title), ...b.rows.flat()];
      case "note":
        return [b.title, b.text];
      case "pagebreak":
        return [];
    }
  });
}

/** The workbook written and read back: each sheet's name and rows. */
function readBack(sheets: Parameters<typeof writeXlsx>[0]): Map<string, (string | number | null)[][]> {
  const files = unzip(writeXlsx(sheets, { title: "t", created: when }), crc32);
  const names = [...files.get("xl/workbook.xml")!.matchAll(/<sheet name="([^"]+)"/g)].map((m) => m[1]!);
  return new Map(names.map((n, i) => [n, sheetRows(files.get(`xl/worksheets/sheet${i + 1}.xml`)!)]));
}

const cellTexts = (rows: (string | number | null)[][]) => rows.flat().filter((c): c is string => typeof c === "string");

describe("a trace's workbook", () => {
  for (const [name, view] of [
    ["Bitcoin", btc],
    ["Ethereum", eth],
    ["a cross-chain Ethereum trace", crossChain],
  ] as const) {
    it(`holds the whole report and every lead, transfer and label of ${name}`, () => {
      const t = toTrace(view);
      const meta = provenance(t, null, when);
      const { doc, sheets } = traceWorkbook(t, {}, meta, when);
      const book = readBack(sheets);
      expect([...book.keys()]).toEqual(["Report", "Leads", "Small branches", "Transfers", "Labels"]);
      // The report sheet says all the report says, in its order.
      const shown = cellTexts(book.get("Report")!);
      const said = texts(doc.blocks);
      let at = 0;
      for (const s of said) {
        const k = shown.indexOf(s, at);
        expect(k, `report text missing or out of order: ${s.slice(0, 80)}`).toBeGreaterThanOrEqual(0);
        at = k;
      }
      for (const g of WORKBOOK_GUIDE) expect(shown).toContain(g);
      expect(shown).toContain(doc.footer);
      // The leads: the CSV's columns and cells, amounts exact text, shares and hops numbers.
      const table = leadsTable(t, meta);
      const leads = book.get("Leads")!;
      expect(leads[0]).toEqual(table.header);
      expect(leads).toHaveLength(table.rows.length + 1);
      const share = table.header.indexOf("share_of_traced");
      const hops = table.header.indexOf("hops");
      table.rows.forEach((r, i) => {
        const row = leads[i + 1]!;
        r.forEach((v, c) => {
          if (c === share) expect(row[c]).toBe(Number(v));
          else if (c === hops) expect(row[c] ?? "").toBe(v);
          else expect(row[c] ?? "").toBe(v);
        });
      });
      expect(book.get("Transfers")).toHaveLength(t.flows.length + 1);
      expect(book.get("Small branches")).toHaveLength(t.smallBranches.length + 1);
      expect(book.get("Labels")).toHaveLength(t.labelsSeen.length + 1);
    });
  }

  it("adds up to the traced amount from its exact amounts (leads + fees + small branches)", () => {
    for (const view of [btc, eth]) {
      const t = toTrace(view);
      const { sheets } = traceWorkbook(t, {}, provenance(t, null, when), when);
      const leads = readBack(sheets).get("Leads")!;
      const col = leads[0]!.indexOf(t.chain === "bitcoin" ? "amount_btc" : "seed_equivalent");
      const decimals = t.seedAsset.decimals;
      const units = (s: string) => {
        const neg = s.startsWith("-");
        const [w, f = ""] = s.replace("-", "").split(".");
        const v = BigInt(w!) * 10n ** BigInt(decimals) + BigInt((f + "0".repeat(decimals)).slice(0, decimals) || "0");
        return neg ? -v : v;
      };
      const total = leads.slice(1).reduce((a, r) => a + units(String(r[col])), 0n);
      if (t.rule !== "poison") expect(total).toBe(t.seedAmount);
    }
  });

  it("keeps an amount's every digit (more than a spreadsheet number holds)", () => {
    const t = toTrace(crossChain);
    expect(t.seedAsset.decimals).toBe(18);
    const { sheets } = traceWorkbook(t, {}, provenance(t, null, when), when);
    const book = readBack(sheets);
    const digits = (v: unknown) => String(v).replace(/[.-]/g, "").replace(/^0+/, "").length;
    let longest = 0;
    for (const name of ["Leads", "Transfers"]) {
      const rows = book.get(name)!;
      const col = rows[0]!.indexOf("amount");
      for (const r of rows.slice(1)) {
        expect(typeof r[col]).toBe("string");
        longest = Math.max(longest, digits(r[col]));
      }
    }
    expect(longest).toBeGreaterThan(15);
  });

  it("marks the investigator's notes as theirs, as the PDF does", () => {
    const t = toTrace(btc);
    const ctx = { caseTitle: "C", caseNotes: "My note on the case", traceNote: "My note on the trace" };
    const { sheets } = traceWorkbook(t, ctx, provenance(t, null, when), when);
    const shown = cellTexts(readBack(sheets).get("Report")!);
    expect(shown).toContain("My note on the case");
    expect(shown.some((s) => s.startsWith("Investigator's note"))).toBe(true);
    expect(texts(traceReport(t, ctx, when).blocks)).toContain("My note on the case");
  });
});

describe("a case's workbook", () => {
  const entry = (id: string, view: TraceView | AccountTraceView) => {
    const t = toTrace(view);
    return {
      id,
      kind: t.chain === "bitcoin" ? ("bitcoin" as const) : ("account" as const),
      title: `Trace ${id}`,
      note: `Note on ${id}`,
      saved_at: 1_764_000_000,
      chain: t.chain,
      direction: t.direction,
      seed: t.seed,
      seed_amount: t.seedAmount.toString(),
      symbol: t.seedAsset.symbol,
      decimals: t.seedAsset.decimals,
      leads: t.leads.length,
      endpoints: 0,
      partial: false,
      generated_at: view.generated_at ?? 0,
      tip_height: null,
      label_digest: null,
      app_version: null,
      continued_from: null,
      request: { txid: "x", direction: t.direction },
    };
  };
  const file: CaseFile = {
    format: "chaintrail-case",
    version: 2,
    id: "2026-11-30-abc123",
    title: "Workbook",
    notes: "Secret case note",
    created_at: 1_764_000_000,
    updated_at: 1_764_000_100,
    next_trace: 4,
    traces: [entry("t1", btc), entry("t2", eth), entry("t3", btc)],
    annotations: [],
    next_finding: 1,
    findings: [],
    next_bookmark: 1,
    bookmarks: [],
  };
  const saved = (id: string, view: TraceView | AccountTraceView): CaseTraceView => ({
    case_id: file.id,
    case_title: file.title,
    entry: file.traces.find((e) => e.id === id)!,
    request: { txid: "x", direction: "forward" },
    view,
    view_state: null,
  });
  // t3 could not be read.
  const traces = [saved("t1", btc), saved("t2", eth)];
  const data = { traces, verifications: null, checks: caseChecks(file, traces, null), appVersion: "0.4.0" };

  it("has each table once for every trace that could be read, with the trace on each row", () => {
    const { sheets } = caseWorkbook(file, data, undefined, when);
    const book = readBack(sheets);
    const leads = book.get("Leads")!;
    expect(leads[0]![0]).toBe("trace");
    // Bitcoin's and Ethereum's columns are both there.
    expect(leads[0]).toContain("amount_btc");
    expect(leads[0]).toContain("seed_equivalent");
    const ids = leads.slice(1).map((r) => r[0]);
    expect(ids.filter((x) => x === "t1")).toHaveLength(leadsTable(btc).rows.length);
    expect(ids.filter((x) => x === "t2")).toHaveLength(leadsTable(eth).rows.length);
    expect(ids).not.toContain("t3");
    expect(cellTexts(book.get("Report")!)).toContain("This saved trace could not be read, so it is not in this report.");
    const transfers = book.get("Transfers")!;
    expect(transfers).toHaveLength(toTrace(btc).flows.length + toTrace(eth).flows.length + 1);
  });

  it("leaves out what the investigator left out of the report", () => {
    const without = (...parts: ReportSection[]) => {
      const sections = new Set([...ALL_SECTIONS].filter((x) => !parts.includes(x)));
      return readBack(caseWorkbook(file, data, sections, when).sheets);
    };
    expect(cellTexts(readBack(caseWorkbook(file, data, undefined, when).sheets).get("Report")!)).toContain("Secret case note");
    const noNotes = without("notes");
    expect([...noNotes.values()].flatMap(cellTexts).some((s) => s.includes("Secret case note"))).toBe(false);
    expect([...without("leads").keys()]).toEqual(["Report", "Transfers", "Labels"]);
    expect([...without("lead_details").keys()]).toEqual(["Report", "Leads", "Small branches", "Labels"]);
    expect([...without("labels").keys()]).toEqual(["Report", "Leads", "Small branches", "Transfers"]);
  });

  it("lays the report's tables out in columns and breaks pages between traces", () => {
    const { doc, sheets } = caseWorkbook(file, data, undefined, when);
    const sheet = reportSheet(doc);
    expect(sheet.breaks!.length).toBe(doc.blocks.filter((b) => b.kind === "pagebreak").length);
    expect(sheets[0]!.landscape).toBe(true);
  });
});
