import { describe, expect, it } from "vitest";
import type { AccountTraceView, StatusView, TraceView } from "../api/types";
import btcForward from "../../fixtures/btc_trace_forward.json";
import ethBridge from "../../fixtures/eth_trace_bridge.json";
import ethWeth from "../../fixtures/eth_trace_weth.json";
import { dataRecordRows, rawEdge, rawLead, rawNode, sourceName } from "./advanced";
import { fromAccount, fromBtc } from "./model";

const btc = btcForward as unknown as TraceView;
const eth = ethBridge as unknown as AccountTraceView;

describe("raw fields in Advanced view", () => {
  it("are the report's own objects, not copies that could differ", () => {
    const t = fromBtc(btc);
    t.leads.forEach((_, i) => expect(rawLead(t, i)).toBe(btc.report.leads[i]));
    for (const e of t.graph.edges) expect(rawEdge(t, e.id)).toBe(btc.graph.edges.find((x) => x.id === e.id));
    for (const n of t.graph.nodes) expect(rawNode(t, n.id)).toBe(btc.graph.nodes.find((x) => x.id === n.id));
    expect(rawLead(t, t.leads.length)).toBeUndefined();
    expect(rawEdge(t, "no such edge")).toBeUndefined();
  });

  it("cover an account trace's leads, and give nothing for a line the graph redrew around a swap", () => {
    const t = fromAccount(eth);
    t.leads.forEach((_, i) => expect(rawLead(t, i)).toBe(eth.report.leads[i]));
    const weth = ethWeth as unknown as AccountTraceView;
    const w = fromAccount(weth);
    const reported = new Set(weth.graph.edges.map((e) => e.id));
    for (const e of w.graph.edges) {
      const raw = rawEdge(w, e.id) as { id: string } | undefined;
      if (reported.has(e.id)) expect(raw?.id).toBe(e.id);
      else expect(raw).toBeUndefined();
    }
  });
});

describe("the data record in Advanced view", () => {
  const row = (rows: ReturnType<typeof dataRecordRows>, label: string) => rows.find((r) => r.label === label)?.value;

  it("lists what the trace was made with, value by value", () => {
    const rows = dataRecordRows(eth);
    expect(row(rows, "Traced at")).toMatch(/^\d{4}-\d\d-\d\d \d\d:\d\d UTC$/);
    expect(row(rows, "ChainTrail version")).toBe(eth.data!.app_version);
    expect(row(rows, "Data source")).toContain(eth.data!.source);
    expect(row(rows, "Data source")).toContain("through the local cache");
    expect(row(rows, "Chain tip when it finished")).toBe("Ethereum block 26,588,489");
    expect(row(rows, "Label data digest")).toBe(eth.data!.labels.digest);
    expect(rows.find((r) => r.label === "Label data digest")!.mono).toBe(true);
    expect(row(rows, "Facts read, kept as")).toBe(eth.data!.evidence);
    expect(row(rows, "Traced as of")).toBeUndefined();
  });

  it("says so when a trace has no record, or was run as of a block", () => {
    const old = dataRecordRows(btc);
    expect(old).toHaveLength(2);
    expect(old[1]!.value).toMatch(/^not recorded/);
    expect(row(dataRecordRows({ ...btc, generated_at: undefined }), "Traced at")).toBe("not recorded");
    const asOf = dataRecordRows({ ...eth, data: { ...eth.data!, as_of_height: 21_000_000, tip_height: null, cached: false, evidence: null } });
    expect(row(asOf, "Traced as of")).toBe("block 21,000,000 (later transactions ignored)");
    expect(row(asOf, "Chain tip when it finished")).toBe("not known");
    expect(row(asOf, "Data source")).toBe(eth.data!.source);
    expect(row(asOf, "Facts read, kept as")).toBeUndefined();
  });

  it("names the source of the chain a page is about", () => {
    const status = {
      provider: "mempool.space",
      account_sources: [{ chain: "tron", name: "TronGrid" }],
    } as unknown as StatusView;
    expect(sourceName(status, "bitcoin")).toBe("mempool.space");
    expect(sourceName(status, "tron")).toBe("TronGrid");
    expect(sourceName(status, "ethereum")).toBeNull();
    expect(sourceName(null, "bitcoin")).toBeNull();
  });
});
