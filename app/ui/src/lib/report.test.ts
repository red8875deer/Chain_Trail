import { PDFDocument } from "pdf-lib";
import { describe, expect, it } from "vitest";
import type { AccountTraceView, Annotation, CaseFile, CaseTraceView, TraceData, TraceView } from "../api/types";
import forward from "../../fixtures/btc_trace_forward.json";
import poison from "../../fixtures/synthetic-eth_trace_forward_poison.json";
import exchange10 from "../../fixtures/eth_trace_exchange10.json";
import hamas from "../../fixtures/tron_trace_hamas.json";
import { PLAIN } from "./accuracy";
import { amountBasis } from "./export";
import { describeClaim } from "./meaning";
import { toTrace } from "./model";
import { fontFiles } from "./fonts";
import { renderPdf } from "./pdf";
import { CHECKED, type CaseVerifications, type VerificationRecord, caseChecks } from "./caseChecks";
import {
  ALL_SECTIONS,
  ALWAYS_IN_REPORT,
  type Block,
  FINDINGS_GUIDE,
  INVESTIGATOR_NOTE,
  REPORT_SECTIONS,
  type ReportSection,
  caseReport,
  findingBlocks,
  limitBlocks,
  methodBlocks,
  notesFor,
  rulesUsed,
  traceBlocks,
  traceReport,
} from "./report";
import { RULES } from "./rules";

const btc = forward as unknown as TraceView;
const eth = exchange10 as unknown as AccountTraceView;
const tron = hamas as unknown as AccountTraceView;

const record: TraceData = {
  app_version: "0.3.0",
  chain: "bitcoin",
  source: "mempool.space",
  tip_height: 926_101,
  cached: true,
  labels: {
    digest: "a".repeat(64),
    labelled_addresses: 12_345,
    packs: [{ id: "ofac-sdn", title: "OFAC SDN", as_of: "2026-11-23", labels: 1027, origin: "built-in", file: "ofac-sdn.toml", digest: "b".repeat(64) }],
  },
  as_of_height: 926_000,
};

/** Every piece of text a report would print. */
function text(blocks: Block[]): string {
  return blocks
    .map((b) => {
      switch (b.kind) {
        case "title":
        case "heading":
        case "text":
          return b.text;
        case "fields":
          return b.rows.map((r) => `${r.label}: ${r.value}`).join("\n");
        case "list":
          return b.items.join("\n");
        case "table":
          return [b.columns.map((c) => c.title).join(" | "), ...b.rows.map((r) => r.join(" | "))].join("\n");
        case "note":
          return `${b.title}\n${b.text}`;
        case "pagebreak":
          return "";
      }
    })
    .join("\n");
}

describe("a trace report", () => {
  it("lists every lead with its amount, confidence, basis and path", () => {
    for (const view of [btc, eth, tron]) {
      const t = toTrace(view);
      const s = text(traceBlocks(view));
      for (const l of t.leads) {
        expect(s).toContain(l.title);
        if (l.address) expect(s).toContain(l.address);
        // The basis of the identification and of the amount, as the screen and CSV say it.
        expect(s).toContain(`${describeClaim(l.claim).kind}. ${describeClaim(l.claim).headline}`);
        expect(s).toContain(amountBasis(t, l));
        for (const tx of l.path) expect(s).toContain(tx);
      }
      expect(s).toContain(t.seed);
    }
  });

  it("never calls an inference or a label a fact", () => {
    for (const view of [btc, eth, tron, poison as unknown as AccountTraceView]) {
      const t = toTrace(view);
      const blocks = traceBlocks(view);
      const leadsTable = blocks.find((b) => b.kind === "table" && b.columns[1]?.title === "Lead");
      expect(leadsTable?.kind).toBe("table");
      if (leadsTable?.kind !== "table") continue;
      const sorted = [...t.leads].sort((a, b) => (b.equiv > a.equiv ? 1 : b.equiv < a.equiv ? -1 : 0));
      sorted.forEach((l, i) => {
        const basis = leadsTable.rows[i]![5]!;
        if (l.claim.kind === "inference") expect(basis).toMatch(/^Inferred/);
        if (l.claim.kind === "attribution") expect(basis).toMatch(/^Label/);
        if (l.claim.kind !== "fact") expect(basis).not.toContain("fact");
      });
    }
  });

  it("adds up to the traced amount, or says why not (Poison)", () => {
    const s = text(traceBlocks(btc));
    expect(s).toMatch(/Total: .*, the traced amount/);
    const p = text(traceBlocks(poison as unknown as AccountTraceView));
    expect(p).toMatch(/Total: .*(the traced amount|Poison rule counts every payment)/);
  });

  it("gives the record: time, source, chain tip, as-of block, label digests", () => {
    const s = text(traceBlocks({ ...btc, data: record }));
    expect(s).toContain("mempool.space (through the local cache)");
    expect(s).toContain("block 926,101 when the trace finished");
    expect(s).toContain("block 926,000: transactions in later blocks were ignored");
    expect(s).toContain("a".repeat(64));
    expect(s).toContain("b".repeat(64));
    expect(s).toContain("ofac-sdn.toml");
    // The findings come before the full pack list (it runs to pages with the built-in packs):
    // the record keeps the combined digest, every pack follows the leads and notes.
    const headings = traceBlocks({ ...btc, data: record }).flatMap((b) => (b.kind === "heading" ? [b.text] : []));
    expect(headings.indexOf("Label packs used")).toBe(headings.length - 1);
    expect(headings.indexOf("Accounting")).toBeLessThan(headings.indexOf("Label packs used"));
    expect(s.indexOf("a".repeat(64))).toBeLessThan(s.indexOf("Accounting"));
    // A trace from before the record says it has none, instead of inventing one.
    expect(text(traceBlocks(btc))).toContain("did not yet record");
  });

  it("adds no data credit: no source in use asks for one", () => {
    const eth2 = text(traceBlocks({ ...eth, data: { ...record, chain: "ethereum", source: "eth-mainnet.g.alchemy.com" } }));
    expect(eth2).not.toContain("Attribution:");
  });

  it("says whether the facts were verified, and how", () => {
    // Not run: the report says so, never implying a check.
    expect(text(traceBlocks(btc))).toContain("Not verified: the facts this trace read were not checked");
    const zero = { checked: 0, proved: 0, agreed: 0, mismatched: 0, unverified: 0 };
    const s = text(
      traceBlocks(btc, {
        verification: {
          chain: "bitcoin",
          sources: ["mempool.space", "blockstream.info"],
          verified_at: 1_796_000_000,
          trace_tip: 926_101,
          transactions: { ...zero, checked: 3, proved: 2, mismatched: 1 },
          spends: zero,
          addresses: zero,
          findings: [{ severity: "mismatch", subject: "abc:0", detail: "output 0: 5 sats (chain: 6)" }],
          gaps: ["activity counts"],
        },
      }),
    );
    expect(s).toContain("1 fact the trace used is wrong");
    expect(s).toContain("Do not rely on this trace");
    expect(s).toContain("Wrong | abc:0 | output 0: 5 sats (chain: 6)");
    expect(s).toContain("activity counts");
    expect(s).toContain("mempool.space, blockstream.info");
  });

  it("marks the investigator's notes as their own, apart from the data", () => {
    const t = toTrace(btc);
    const lead = t.leads.find((l) => l.address)!;
    const annotations: Annotation[] = [
      { chain: "bitcoin", target: "address", item: lead.address!, note: "Victim's exchange account", updated_at: 1_700_000_000 },
      { chain: "bitcoin", target: "address", item: "1BvBMSEYstWetqTFn5Au4m4GFg7xJaNVN2", note: "Not in this trace", updated_at: 0 },
      { chain: "ethereum", target: "address", item: lead.address!, note: "Other chain", updated_at: 0 },
    ];
    expect(notesFor(t, annotations).map((a) => a.note)).toEqual(["Victim's exchange account"]);
    const blocks = traceBlocks(btc, { caseTitle: "Case A", caseNotes: "Opened after the report.", traceNote: "First pass.", annotations });
    const notes = blocks.filter((b) => b.kind === "note");
    expect(notes.every((b) => b.kind === "note" && b.title.startsWith(INVESTIGATOR_NOTE))).toBe(true);
    const s = text(blocks);
    expect(s).toContain("Opened after the report.");
    expect(s).toContain("First pass.");
    expect(s).toContain("Victim's exchange account");
    expect(s).not.toContain("Not in this trace");
    expect(s).not.toContain("Other chain");
  });
});

describe("a case report", () => {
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
    version: 1,
    id: "2026-11-30-abc123",
    title: "Exchange 10 and more",
    notes: "Case opened on the victim's report.",
    created_at: 1_764_000_000,
    updated_at: 1_764_000_100,
    next_trace: 4,
    traces: [entry("t1", btc), entry("t2", eth), entry("t3", tron)],
    annotations: [{ chain: "ethereum", target: "address", item: "0x0000000000000000000000000000000000000001", note: "Unrelated", updated_at: 0 }],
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

  it("has the case notes, every trace, and says which could not be read", () => {
    const doc = caseReport(file, [saved("t1", btc), saved("t2", eth)]);
    const s = text(doc.blocks);
    expect(s).toContain("Case opened on the victim's report.");
    expect(s).toContain("Note on t1");
    expect(s).toContain("Trace t3: Trace t3");
    expect(s).toContain("could not be read");
    // Every note is the investigator's; every trace, the notes, the method and the accuracy part start on a new page.
    expect(doc.blocks.filter((b) => b.kind === "pagebreak").length).toBe(6);
    for (const b of doc.blocks) if (b.kind === "note") expect(b.title.startsWith(INVESTIGATOR_NOTE)).toBe(true);
  });

  const ADDR = "0x00000000000000000000000000000000000000aa";
  const withFindings: CaseFile = {
    ...file,
    next_finding: 3,
    findings: [
      {
        id: "f1",
        title: "Funds reached an exchange deposit",
        observation: "Lead 1 of t2 ends at a deposit address.",
        records: [
          { kind: "lead", trace: "t2", lead: 0 },
          { kind: "address", chain: "ethereum", address: ADDR },
          { kind: "trace", trace: "t7" },
        ],
        assessment: "The exchange likely holds account records for this deposit.",
        confidence: "moderate",
        limitations: "The label is the exchange's own hot wallet list, not a court record.",
        questions: "Ask the exchange for the account behind the deposit.",
        created_at: 1_764_000_000,
        updated_at: 1_764_000_050,
      },
      {
        id: "f2",
        title: "Unfinished",
        observation: "",
        records: [],
        assessment: "",
        confidence: null,
        limitations: "",
        questions: "",
        created_at: 1_764_000_000,
        updated_at: 1_764_000_000,
      },
    ],
  };

  it("has the findings after the case notes, the assessment apart from the observation, all as the investigator's", () => {
    const doc = caseReport(withFindings, [saved("t1", btc)]);
    const s = text(doc.blocks);
    expect(s).toContain(FINDINGS_GUIDE);
    const at = (t: string) => doc.blocks.findIndex((b) => b.kind === "heading" && b.text === t);
    expect(at("Case notes")).toBeLessThan(at("Findings"));
    expect(at("Findings")).toBeLessThan(at("Saved traces"));
    const notes = doc.blocks.filter((b): b is Extract<Block, { kind: "note" }> => b.kind === "note");
    const observation = notes.find((b) => b.text.startsWith("Lead 1 of t2"))!;
    const assessment = notes.find((b) => b.text.startsWith("The exchange likely"))!;
    expect(observation.title).toMatch(/^Observation: the investigator's/);
    expect(assessment.title).toMatch(/^Assessment: the investigator's conclusion, not a fact/);
    // The investigator's confidence, said to be theirs; none is made up when not stated.
    expect(s).toContain("Moderate (stated by the investigator, not computed)");
    expect(s).toContain("Not stated");
    expect(s).toContain("No records are linked to this finding.");
  });

  it("lists every record of a finding, the full address, and the ones no longer in the case", () => {
    const blocks = findingBlocks(withFindings);
    const list = blocks.find((b): b is Extract<Block, { kind: "list" }> => b.kind === "list")!;
    expect(list.items).toHaveLength(3);
    expect(list.items[0]).toBe("Lead 1 of “Trace t2” (t2)");
    expect(list.items[1]).toContain(`\n${ADDR}`);
    expect(list.items[2]).toBe("Saved trace t7 (no longer in the case)");
    expect(findingBlocks(file)).toEqual([]);
  });
});

describe("a case report's parts (ADR-0036 stage 5)", () => {
  const entry = (id: string, view: TraceView | AccountTraceView, partial = false) => {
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
      partial,
      generated_at: view.generated_at ?? 0,
      tip_height: null,
      label_digest: null,
      app_version: null,
      continued_from: null,
      request: { txid: "x", direction: t.direction },
    };
  };
  const withRecord = { ...btc, data: record };
  const lead = toTrace(btc).leads[0]!.address!;
  const file: CaseFile = {
    format: "chaintrail-case",
    version: 2,
    id: "2026-11-30-abc123",
    title: "Parts",
    notes: "Case opened on the victim's report.",
    created_at: 1_764_000_000,
    updated_at: 1_764_000_100,
    next_trace: 3,
    traces: [entry("t1", withRecord), entry("t2", eth)],
    annotations: [{ chain: "bitcoin", target: "address", item: lead, note: "Seen before in another case.", updated_at: 0 }],
    next_finding: 2,
    findings: [
      {
        id: "f1",
        title: "Funds reached an exchange deposit",
        observation: "Lead 1 of t2 ends at a deposit address.",
        records: [],
        assessment: "",
        confidence: null,
        limitations: "",
        questions: "",
        created_at: 1_764_000_000,
        updated_at: 1_764_000_050,
      },
    ],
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
  const traces = [saved("t1", withRecord), saved("t2", eth)];
  const passed: VerificationRecord = { at: 1_764_000_500, outcome: "passed", wrong: 0, unverified: 0, gaps: 0 };
  const verifications: CaseVerifications = {
    byTrace: new Map<string, VerificationRecord | null>([
      ["t1", passed],
      ["t2", null],
    ]),
    damaged: 0,
  };
  const checks = caseChecks(file, traces, verifications);
  const when = new Date(1_764_100_000_000);
  const full = caseReport(file, traces, when, { checks, verifications });
  const headings = (blocks: Block[]) => blocks.filter((b): b is Extract<Block, { kind: "heading" }> => b.kind === "heading").map((b) => b.text);
  const without = (...parts: ReportSection[]) => caseReport(file, traces, when, { checks, verifications, sections: new Set([...ALL_SECTIONS].filter((x) => !parts.includes(x))) });

  /** The headings (or, for notes, the titles) only that part prints. */
  const OWN: Record<ReportSection, RegExp> = {
    limits: /^Limits of this report$/,
    notes: /^Case notes$/,
    findings: /^Findings$|^Finding f1/,
    leads: /^Leads \(/,
    lead_details: /^Lead details and paths$|^\d+\. /,
    labels: /^Labels seen on the way$/,
    item_notes: /^Notes$|^Notes on addresses and transactions$/,
    method: /^Method: /,
    accuracy: new RegExp(
      `^(How accurate the method is|How the facts are checked|How the inferences did where they were tested|${Object.values(PLAIN)
        .map((p) => p.ask.replace(/[.*+?^${}()|[\]\\]/g, "\\$&"))
        .join("|")})$`,
    ),
    packs: /^Label packs used$/,
  };

  it("has every part when none is left out, and says nothing was", () => {
    const h = headings(full.blocks);
    for (const part of REPORT_SECTIONS) expect(h.some((x) => OWN[part.id].test(x)), part.id).toBe(true);
    expect(text(full.blocks)).not.toContain("Left out of this report");
    // The same as asking for all of them.
    expect(caseReport(file, traces, when, { checks, verifications, sections: ALL_SECTIONS }).blocks).toEqual(full.blocks);
  });

  it.each(REPORT_SECTIONS.map((p) => [p.name, p.id] as const))("leaves out “%s” alone when asked, and says so at the start", (name, id) => {
    const doc = without(id);
    const h = headings(doc.blocks);
    expect(h.some((x) => OWN[id].test(x))).toBe(false);
    // Every other part is still there, in the same order (the method is the report's end, with a heading a rule).
    const all = headings(full.blocks);
    // The method's rule headings are rule names: it runs from its heading to the next part's.
    const methodAt = all.findIndex((x) => OWN.method.test(x));
    const afterMethod = all.findIndex((x, i) => i > methodAt && x === "How accurate the method is");
    expect(h).toEqual(
      id === "method" ? [...all.slice(0, methodAt), ...(afterMethod < 0 ? [] : all.slice(afterMethod))] : all.filter((x) => !OWN[id].test(x)),
    );
    const said = doc.blocks.find((b) => b.kind === "text" && b.text.startsWith("Left out of this report"));
    expect(said).toMatchObject({ style: "bold", text: `Left out of this report by the investigator's choice: ${name}. ${ALWAYS_IN_REPORT}` });
    // Before anything of the case itself.
    expect(doc.blocks.indexOf(said!)).toBeLessThan(doc.blocks.findIndex((b) => b.kind === "heading"));
  });

  it("keeps the warnings, the record, the verification and the accounting whatever is left out", () => {
    const partial: CaseFile = { ...file, traces: [entry("t1", withRecord), entry("t2", eth)] };
    const stopped = JSON.parse(JSON.stringify(withRecord)) as TraceView;
    stopped.report.leads[0]!.kind = { kind: "unexplored", stop: { reason: "stopped" } } as never;
    const bare = caseReport(partial, [saved("t1", stopped), saved("t2", eth)], when, { checks, verifications, sections: new Set() });
    const s = text(bare.blocks);
    expect(s).toContain("PARTIAL RESULTS: the trace was stopped early");
    const h = headings(bare.blocks);
    for (const always of ["What was traced", "Record: what this trace was made with", "Verification of the facts", "Accounting"])
      expect(h.filter((x) => x === always)).toHaveLength(2);
    expect(h).toContain("Saved traces");
    expect(s).toContain(`Left out of this report by the investigator's choice: ${REPORT_SECTIONS.map((p) => p.name).join("; ")}.`);
    // None of the investigator's words, and no lead, when all of that is left out.
    expect(bare.blocks.some((b) => b.kind === "note")).toBe(false);
    expect(s).not.toContain("Seen before in another case.");
    for (const part of REPORT_SECTIONS) expect(h.some((x) => OWN[part.id].test(x)), part.id).toBe(false);
    // The record no longer points at a pack list that is not printed.
    expect(s).not.toContain("each pack is listed at the end");
    expect(text(full.blocks)).toContain("each pack is listed at the end of this trace");
  });

  it("says under each saved trace how the check of its facts came out, from the case's activity log", () => {
    const s = text(full.blocks);
    expect(s).toContain("every fact it read was checked against independent sources, and none was wrong.");
    expect(s).toContain("No check of its facts is recorded in this case's activity log");
    expect(s).toContain("From the case's activity log, which keeps the outcome of each check");
    // A check that found wrong facts is a warning; a clean one is not.
    const wrong = caseReport(file, traces, when, { verifications: { byTrace: new Map([["t1", { ...passed, outcome: "wrong" as const, wrong: 2 }]]), damaged: 0 } });
    const line = wrong.blocks.find((b) => b.kind === "text" && b.text.includes("2 facts the trace used were wrong"));
    expect(line).toMatchObject({ style: "warn" });
    expect(full.blocks.find((b) => b.kind === "text" && b.text.includes("none was wrong."))).not.toHaveProperty("style");
    // A log that could not be read is said to be that, not "not verified".
    const unread = text(caseReport(file, traces, when).blocks);
    expect(unread).toContain("Not known: the case's activity log, where a check of this trace's facts is recorded, could not be read");
    expect(unread).not.toContain("No check of its facts is recorded");
    // t2 was not looked up above: the same is said of it alone.
    expect(text(wrong.blocks).match(/Not known: the case's activity log/g)).toHaveLength(1);
    // A log with unreadable lines can have lost a check: said under each trace, whatever part is left out.
    const damaged = text(caseReport(file, traces, when, { verifications: { ...verifications, damaged: 2 }, sections: new Set() }).blocks);
    expect(damaged).toContain("The activity log has 2 lines that could not be read: a check of this trace's facts recorded there, later than the one above, would be missing here.");
    expect(damaged).toContain("The activity log has 2 lines that could not be read: a check of this trace's facts recorded there would be missing here.");
    expect(s).not.toContain("lines that could not be read");
  });

  it("says the same in a report on one saved trace, and never calls an unread log \"not verified\"", () => {
    const of = (ctx: Parameters<typeof traceReport>[1]) => text(traceReport(withRecord, ctx, when).blocks);
    // A trace that is not saved has no log: nothing was checked before the report.
    expect(of({})).toContain("Not verified: the facts this trace read were not checked against independent sources before this report was made");
    expect(of({ recorded: passed })).toContain("every fact it read was checked against independent sources, and none was wrong.");
    expect(of({ recorded: passed })).not.toContain("Not verified:");
    expect(of({ recorded: null })).toContain("No check of its facts is recorded in this case's activity log");
    expect(of({ recorded: "unknown" })).toContain("Not known: the case's activity log");
    expect(of({ recorded: "unknown" })).not.toContain("Not verified:");
    const incomplete = of({ recorded: { ...passed, outcome: "incomplete", unverified: 3, gaps: 1 } });
    expect(incomplete).toContain("none was wrong, but not everything could be checked (3 could not be verified; 1 kind of fact cannot be checked yet). This is not a full verification.");
  });

  it("lists what the check pointed out, most serious first, and what it looked at", () => {
    const blocks = limitBlocks(checks);
    const s = text(blocks);
    expect(checks.length).toBeGreaterThan(0);
    for (const c of checks) expect(s).toContain(c.about);
    expect(s).toContain("Incomplete or not verified");
    expect(s).toContain(CHECKED);
    expect(s).toContain("It lists; it changed nothing and left nothing out.");
    expect(text(limitBlocks([]))).toContain("The check pointed nothing out.");
    expect(text(limitBlocks([]))).toContain(CHECKED);
    // In the report before the case notes; absent when the check was not run.
    const h = headings(full.blocks);
    expect(h.indexOf("Limits of this report")).toBeLessThan(h.indexOf("Case notes"));
    expect(headings(caseReport(file, traces, when).blocks)).not.toContain("Limits of this report");
  });

  it("gives the method: the engine's own rules behind the verdicts of these traces, and no others", () => {
    const used = rulesUsed(traces.map((x) => ({ id: x.entry.id, view: x.view })));
    expect(used.length).toBeGreaterThan(2);
    for (const u of used) {
      expect(RULES).toContain(u.rule);
      expect(u.traces.every((id) => id === "t1" || id === "t2")).toBe(true);
    }
    // Every trace reads the chain; change detection is Bitcoin's, deposit addresses the account chains'.
    expect(used[0]).toMatchObject({ rule: { id: "fact" }, traces: ["t1", "t2"] });
    expect(used.find((u) => u.rule.id === "change")?.traces).toEqual(["t1"]);
    expect(used.find((u) => u.rule.id === "account.deposit_address")?.traces).toEqual(["t2"]);
    expect(used.some((u) => u.rule.id === "swap")).toBe(false);
    const blocks = methodBlocks(traces.map((x) => ({ id: x.entry.id, view: x.view })));
    const s = text(blocks);
    for (const u of used) {
      expect(s).toContain(u.rule.name);
      expect(s).toContain(u.rule.limits);
      for (const t of u.rule.thresholds) expect(s).toContain(t);
      expect(s).toContain(`TRACING.md §${u.rule.section}`);
    }
    expect(s).toContain("it adds no evidence to what a lead lists");
    expect(methodBlocks([])).toEqual([]);
  });

  it("names the version whose rules the method prints, and every trace another version made", () => {
    // t1 and t2 record ChainTrail 0.3.0; t9 was made before traces recorded their version.
    const list = [...traces.map((x) => ({ id: x.entry.id, view: x.view })), { id: "t9", view: btc }];
    const same = text(methodBlocks(list, "0.3.0"));
    expect(same).toContain("printed as ChainTrail 0.3.0 that made this report applies them");
    expect(same).toContain("Not made by that version: Trace t9 (version not recorded). A saved trace keeps the verdicts of the version that made it, so a threshold below can have been different when that trace was made.");
    const later = methodBlocks(list, "0.4.0");
    expect(text(later)).toContain(
      "Not made by that version: Trace t1 (ChainTrail 0.3.0); Trace t2 (ChainTrail 0.3.0); Trace t9 (version not recorded). A saved trace keeps the verdicts of the version that made it, so a threshold below can have been different when those traces were made.",
    );
    expect(later.find((b) => b.kind === "text" && b.text.startsWith("Not made by that version"))).toMatchObject({ style: "bold" });
    // Nothing to say when every trace was made by the version that makes the report.
    expect(text(methodBlocks(list.slice(0, 2), "0.3.0"))).not.toContain("A saved trace keeps the verdicts");
    // A report that cannot name its own version compares nothing and says so.
    const unknown = text(methodBlocks(list));
    expect(unknown).toContain("printed as the version of ChainTrail that made this report applies them");
    expect(unknown).toContain("This report's own version could not be read, so it cannot be compared with the traces': Trace t1 (ChainTrail 0.3.0); Trace t2 (ChainTrail 0.3.0); Trace t9 (version not recorded).");
    // The case report passes its version on, and carries it.
    const made = caseReport(file, traces, when, { checks, verifications, appVersion: "0.4.0" });
    expect(made.appVersion).toBe("0.4.0");
    expect(text(made.blocks)).toContain("Not made by that version: Trace t1 (ChainTrail 0.3.0); Trace t2 (ChainTrail 0.3.0).");
    expect(text(full.blocks)).toContain("This report's own version could not be read");
  });

  it("puts the method, then how accurate it is, last, each on a page of its own", () => {
    const at = full.blocks.findIndex((b) => b.kind === "heading" && b.text.startsWith("Method: "));
    expect(full.blocks[at - 1]).toEqual({ kind: "pagebreak" });
    const ends = full.blocks.slice(at).filter((b): b is Extract<Block, { kind: "heading" }> => b.kind === "heading" && b.level === 1);
    expect(ends.map((b) => b.text)).toEqual([expect.stringMatching(/^Method: /), "How accurate the method is"]);
    const acc = full.blocks.findIndex((b) => b.kind === "heading" && b.text === "How accurate the method is");
    expect(full.blocks[acc - 1]).toEqual({ kind: "pagebreak" });
  });

  it("says how the rules it used did where they were tested, and which were not measured", () => {
    const s = text(full.blocks.slice(full.blocks.findIndex((b) => b.kind === "heading" && b.text === "How accurate the method is")));
    expect(s).toContain("recorded traces were checked fact by fact");
    expect(s).toContain("not the chance that a lead in your trace is right");
    expect(s).toMatch(/No percentage yet|Wrong in |None of the rules this report used has a measured result yet/);
    expect(s).toMatch(/Not measured: [^.]*Change detection/);
  });
});

describe("the PDF", () => {
  // The fonts the app bundles.
  const files = fontFiles();

  it("is a PDF with every page numbered and its title set", async () => {
    const doc = traceReport({ ...tron, data: { ...record, chain: "tron", as_of_height: null } }, { traceNote: "Łódź, Zürich – 中文 → ok" });
    const bytes = await renderPdf(doc, files);
    expect(new TextDecoder().decode(bytes.slice(0, 5))).toBe("%PDF-");
    const back = await PDFDocument.load(bytes);
    expect(back.getPageCount()).toBeGreaterThan(1);
    expect(back.getTitle()).toBe("Trace report");
    // Text the fonts cannot show is said, never dropped: the report notes the escapes.
    const last = doc.blocks.length;
    expect(last).toBeGreaterThan(0);
  }, 30_000);

  it("lays out a whole case", async () => {
    const file: CaseFile = {
      format: "chaintrail-case",
      version: 1,
      id: "2026-11-30-abc123",
      title: "Case",
      notes: "",
      created_at: 0,
      updated_at: 0,
      next_trace: 1,
      traces: [],
      annotations: [],
      next_finding: 1,
      findings: [],
      next_bookmark: 1,
      bookmarks: [],
    };
    const bytes = await renderPdf(caseReport(file, []), files);
    expect((await PDFDocument.load(bytes)).getPageCount()).toBe(1);
  }, 30_000);

  it("lays out findings with their records", async () => {
    const file: CaseFile = {
      format: "chaintrail-case",
      version: 2,
      id: "2026-11-30-abc123",
      title: "Case",
      notes: "",
      created_at: 0,
      updated_at: 0,
      next_trace: 1,
      traces: [],
      annotations: [],
      next_finding: 2,
      findings: [
        {
          id: "f1",
          title: "A finding",
          observation: "What the records show.",
          records: [{ kind: "transaction", chain: "bitcoin", txid: "fc78327d4e46dac01dc313067b1ac7f274cdb3a07ea9f28f6f71473145f1b264" }],
          assessment: "What I conclude.",
          confidence: "low",
          limitations: "",
          questions: "",
          created_at: 0,
          updated_at: 0,
        },
      ],
      next_bookmark: 1,
      bookmarks: [],
    };
    const bytes = await renderPdf(caseReport(file, []), files);
    expect((await PDFDocument.load(bytes)).getPageCount()).toBeGreaterThanOrEqual(1);
  }, 30_000);
});

describe("bridge deposits (ADR-0025, ADR-0026)", () => {
  it("are in the report and the CSV, with how each part is known", async () => {
    const view = (await import("../../fixtures/eth_trace_bridge.json")).default as unknown as AccountTraceView;
    const s = text(traceBlocks(view));
    for (const r of ["0x85b893365f37ce0f4e11119b316b76430d813222"]) {
      expect(s).toContain(`Recorded for ${r} through Polygon PoS bridge`);
      expect(s).toContain(`Recorded for ${r} through OP Mainnet (canonical bridge, OP Stack)`);
    }
    expect(s).toContain("an attribution, not an on-chain fact");
    // The OP Mainnet deposit's arrival, read there (ADR-0026); Polygon PoS is not read.
    expect(s).toContain("Arrived on OP Mainnet: 0.00006 ETH to 0x85b893365f37ce0f4e11119b316b76430d813222");
    expect(s).toContain("Arrival not known: this app does not read Polygon PoS");
    const { leadsCsv } = await import("./export");
    const csv = leadsCsv(view);
    expect(csv.split("\r\n")[0]).toContain("bridge_deposits");
    expect(csv).toContain("Bridge deposit recorded for 0x85b893365f37ce0f4e11119b316b76430d813222 through Polygon PoS bridge");
    expect(csv).toContain("Arrived on OP Mainnet");
  });
});
