// What an Excel export holds (ADR-0037): the report (`report.ts`, the same blocks as the PDF
// and the HTML file, so the three say the same thing), then the trace's data as tables to
// sort, filter and add up: every lead (the CSV's columns), every transfer the trace followed,
// the small branches it did not follow and the labels it met. A case's workbook has each table
// once for all its saved traces, with the trace on every row, and leaves out the parts the
// investigator left out of the report.
//
// Amounts are exact decimal text, never spreadsheet numbers: a spreadsheet keeps 15
// significant digits, and an amount in wei has up to 27. Hops and shares are numbers.

import type { CaseFile } from "../api/types";
import { type CaseReportData, caseReportDoc } from "./caseReportData";
import { type Provenance, leadsTable, provenance } from "./export";
import { formatUtc, plainUnits } from "./format";
import type { AnyTrace } from "./graph";
import { CONFIDENCE_NAMES, categoryName, describeClaim, roleText } from "./meaning";
import { type MRole, type Trace, toTrace } from "./model";
import { type Block, type ReportDoc, type ReportSection, type TraceContext, traceReport } from "./report";
import type { Cell, CellStyle, Sheet } from "./xlsx";

/** Said under the title of every workbook. */
export const WORKBOOK_GUIDE = [
  "This workbook holds the report (this sheet, with the same content as the PDF and HTML report) and the trace data as tables on the next sheets: Leads, Transfers, Small branches and Labels.",
  "Every amount is exact decimal text in its asset (spreadsheet numbers keep only 15 significant digits, so an amount is never stored as one). To add amounts up, convert a copy with VALUE() and keep in mind that the result is rounded. Shares and hops are numbers.",
];

/** Columns of the report sheet: labels, then values over the rest. */
const REPORT_WIDTHS = [26, 46, 34, 18, 18, 38];
const SPAN = REPORT_WIDTHS.length;

const TEXT_STYLE: Record<NonNullable<Extract<Block, { kind: "text" }>["style"]>, CellStyle> = {
  normal: "wrap",
  bold: "bold",
  small: "small",
  warn: "warn",
};

/** The report's blocks as rows of one sheet, in their order. */
export function reportSheet(doc: ReportDoc): Sheet {
  const rows: Cell[][] = [];
  const breaks: number[] = [];
  const line = (v: string, style: CellStyle) => rows.push([{ v, style, span: SPAN }]);
  let guided = false;
  for (const b of doc.blocks) {
    switch (b.kind) {
      case "title":
        line(b.text, "title");
        if (!guided) {
          for (const g of WORKBOOK_GUIDE) line(g, "small");
          guided = true;
        }
        break;
      case "heading":
        if (b.level <= 2 && rows.length > 0) rows.push([]);
        line(b.text, "heading");
        break;
      case "text":
        line(b.text, TEXT_STYLE[b.style ?? "normal"]);
        break;
      case "fields":
        for (const f of b.rows) rows.push([{ v: f.label, style: "label" }, { v: f.value, style: f.mono ? "mono" : "wrap", span: SPAN - 1 }]);
        break;
      case "list":
        for (const item of b.items) line(`- ${item}`, b.mono ? "mono" : "wrap");
        break;
      case "table":
        rows.push(b.columns.map((c): Cell => ({ v: c.title, style: "header" })));
        for (const r of b.rows) rows.push(r.map((v, i): Cell => ({ v, style: b.columns[i]?.mono ? "mono" : "wrap" })));
        break;
      case "note":
        line(b.title, "label");
        line(b.text, "note");
        break;
      case "pagebreak":
        if (rows.length > 0) breaks.push(rows.length);
        break;
    }
  }
  rows.push([]);
  line(doc.footer, "small");
  return { name: "Report", widths: REPORT_WIDTHS, rows, breaks, landscape: true, fitRows: true };
}

/** A table: its header and rows. */
interface Table {
  header: string[];
  rows: Cell[][];
}

/** Tables of several traces as one, with the trace on every row; columns that only some
 * traces have (Bitcoin's, Ethereum's) are each in the union, empty where they do not apply. */
function joinTables(parts: { id: string | null; table: Table }[], numeric: ReadonlySet<string>): Table {
  const multi = parts.some((p) => p.id !== null);
  const header: string[] = multi ? ["trace"] : [];
  for (const p of parts) for (const h of p.table.header) if (!header.includes(h)) header.push(h);
  const rows: Cell[][] = [];
  for (const p of parts) {
    const at = p.table.header.map((h) => header.indexOf(h));
    for (const r of p.table.rows) {
      const row: Cell[] = new Array(header.length).fill(null);
      if (multi) row[0] = p.id ?? "";
      r.forEach((v, i) => {
        const name = p.table.header[i] ?? "";
        const col = at[i] ?? -1;
        if (col < 0) return;
        row[col] = numeric.has(name) && typeof v === "string" && v !== "" && Number.isFinite(Number(v)) ? Number(v) : v;
      });
      rows.push(row);
    }
  }
  return { header, rows };
}

/** A data sheet: header row frozen and filtered, widths from the content. */
function dataSheet(name: string, t: Table): Sheet {
  const widths = t.header.map((h, i) => {
    let w = h.length + 2;
    for (const r of t.rows.slice(0, 200)) {
      const v = r[i];
      const s = v === null ? "" : typeof v === "object" ? String(v.v) : String(v);
      w = Math.max(w, Math.min(s.length + 2, 60));
    }
    return Math.min(60, Math.max(8, w));
  });
  return { name, header: true, widths, rows: [t.header, ...t.rows] };
}

/** Columns written as numbers. */
const NUMERIC = new Set(["hops", "hop", "share_of_traced", "output"]);

function flowRole(role: MRole): string {
  switch (role.role) {
    case "seed":
      return "Start of the trace";
    case "swap":
      return "Swap";
    case "bridge":
      return `Cross-chain link (${role.status.replace(/_/g, " ")})`;
    default:
      return roleText(role);
  }
}

/** Every transfer the trace followed, in the order the trace has them. */
export function transfersTable(view: AnyTrace): Table {
  const t = toTrace(view);
  const account = t.chain !== "bitcoin";
  const header = [
    "hop",
    "transaction",
    "time_utc",
    "from",
    "to",
    ...(account
      ? ["asset", "asset_contract", "amount", "seed_equivalent", "seed_asset", "whole_transfer", "at_least_traced_whatever_the_rule"]
      : ["from_coin", "to_coin", "amount_btc"]),
    "role",
    "peel_chain",
    "mixed_in",
    "note",
  ];
  const rows: Cell[][] = t.flows.map((f) => [
    f.hop,
    f.txid,
    f.time !== null ? formatUtc(f.time) : "",
    f.from ?? "",
    f.to ?? "",
    ...(account
      ? [
          f.asset.symbol,
          f.asset.contract ?? "",
          plainUnits(f.amount, f.asset.decimals),
          plainUnits(f.equiv, t.seedAsset.decimals),
          t.seedAsset.symbol,
          f.transfer !== null ? plainUnits(f.transfer, f.asset.decimals) : "",
          f.certain !== null && f.certain !== undefined ? plainUnits(f.certain, f.asset.decimals) : "",
        ]
      : [f.from_coin ?? "", f.to_coin ?? "", plainUnits(f.amount, 8)]),
    flowRole(f.role),
    f.peel ? "yes" : "",
    f.mixed_in ?? "",
    f.note ?? "",
  ]);
  return { header, rows };
}

/** The branches the trace did not follow (under its minimum), largest first. */
export function smallBranchesTable(view: AnyTrace): Table {
  const t = toTrace(view);
  const header = ["transaction", "output", "address", "asset", "asset_contract", "amount", "hop", "mixed_in"];
  const rows: Cell[][] = [...t.smallBranches]
    .sort((a, b) => (b.amount > a.amount ? 1 : b.amount < a.amount ? -1 : 0))
    .map((s) => [
      s.txid,
      s.vout ?? "",
      s.address ?? "",
      s.asset.symbol,
      s.asset.contract ?? "",
      plainUnits(s.amount, s.asset.decimals),
      s.hop,
      s.mixed_in ?? (t.chain === "bitcoin" ? "" : "not recorded"),
    ]);
  return { header, rows };
}

/** The labelled addresses the trace met, each with the basis of its label. */
export function labelsTable(view: AnyTrace): Table {
  const t = toTrace(view);
  const header = ["address", "entity", "category", "basis", "source", "confidence", "as_of", "source_url"];
  const rows: Cell[][] = t.labelsSeen.map((s) => [
    s.address,
    s.entity || "(not named)",
    categoryName(s.category),
    describeClaim(s.claim).kind,
    s.claim.kind === "attribution" ? s.claim.source : "",
    s.claim.kind === "fact" ? "" : CONFIDENCE_NAMES[s.claim.confidence],
    s.claim.kind === "attribution" ? (s.claim.as_of ?? "") : "",
    s.claim.kind === "attribution" ? (s.claim.url ?? "") : "",
  ]);
  return { header, rows };
}

interface TraceData {
  /** The saved trace's id in a case; null for a trace on its own. */
  id: string | null;
  trace: Trace;
  meta: Provenance;
}

/** The data sheets, with the parts picked (all when absent). */
function dataSheets(traces: TraceData[], has: (s: ReportSection) => boolean): Sheet[] {
  const sheets: Sheet[] = [];
  const each = (f: (v: AnyTrace, meta: Provenance) => Table) => traces.map((x) => ({ id: x.id, table: f(x.trace, x.meta) }));
  if (has("leads")) {
    sheets.push(dataSheet("Leads", joinTables(each((v, m) => leadsTable(v, m)), NUMERIC)));
    sheets.push(dataSheet("Small branches", joinTables(each(smallBranchesTable), NUMERIC)));
  }
  if (has("lead_details")) sheets.push(dataSheet("Transfers", joinTables(each(transfersTable), NUMERIC)));
  if (has("labels")) sheets.push(dataSheet("Labels", joinTables(each(labelsTable), NUMERIC)));
  return sheets;
}

/** The workbook on one trace: its report, then its data. */
export function traceWorkbook(view: AnyTrace, ctx: TraceContext, meta: Provenance, generatedAt = new Date()): { doc: ReportDoc; sheets: Sheet[] } {
  const t = toTrace(view);
  const doc = traceReport(t, ctx, generatedAt);
  return { doc, sheets: [reportSheet(doc), ...dataSheets([{ id: null, trace: t, meta }], () => true)] };
}

/** The workbook on a case: its report with the parts picked, then the data of every saved
 * trace that could be read (one that could not is said so in the report). */
export function caseWorkbook(
  file: CaseFile,
  data: CaseReportData,
  sections?: ReadonlySet<ReportSection>,
  generatedAt = new Date(),
): { doc: ReportDoc; sheets: Sheet[] } {
  const doc = caseReportDoc(file, data, sections, generatedAt);
  const traces: TraceData[] = [];
  for (const e of file.traces) {
    const saved = data.traces.find((x) => x.entry.id === e.id);
    if (!saved) continue;
    const t = toTrace(saved.view);
    traces.push({ id: e.id, trace: t, meta: provenance(t, null, generatedAt) });
  }
  const has = (s: ReportSection) => !sections || sections.has(s);
  return { doc, sheets: [reportSheet(doc), ...dataSheets(traces, has)] };
}
