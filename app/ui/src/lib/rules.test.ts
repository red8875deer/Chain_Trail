import { describe, expect, it } from "vitest";
import type { AccountTraceView, TraceView } from "../api/types";
import btcAll from "../../fixtures/btc_trace_alloutputs.json";
import btcBackward from "../../fixtures/btc_trace_backward.json";
import btcChain from "../../fixtures/btc_trace_chain.json";
import btcFanin from "../../fixtures/btc_trace_fanin.json";
import btcForward from "../../fixtures/btc_trace_forward.json";
import btcLarge from "../../fixtures/btc_trace_large.json";
import ethBridge from "../../fixtures/eth_trace_bridge.json";
import ethExchange10 from "../../fixtures/eth_trace_exchange10.json";
import ethWeth from "../../fixtures/eth_trace_weth.json";
import ethWethPoison from "../../fixtures/eth_trace_weth_poison.json";
import opWithdrawal from "../../fixtures/op_trace_withdrawal.json";
import ethForward from "../../fixtures/synthetic-eth_trace_forward.json";
import ethBackward from "../../fixtures/synthetic-eth_trace_backward.json";
import tronHamas from "../../fixtures/tron_trace_hamas.json";
import tronSdny from "../../fixtures/tron_trace_sdny.json";
import { type Trace, fromAccount, fromBtc, isAllocated } from "./model";
import { RULES, claimHeuristic, claimRule, combinedReasons, edgeReasons, leadReasons, leadRecords, ruleFor, rulesVersionNote, txReasons } from "./rules";

const traces: [string, Trace][] = [
  ...(
    [
      ["Bitcoin forward", btcForward],
      ["Bitcoin backward", btcBackward],
      ["Bitcoin peel chain", btcChain],
      ["Bitcoin fan-in", btcFanin],
      ["Bitcoin all outputs", btcAll],
      ["Bitcoin large", btcLarge],
    ] as [string, unknown][]
  ).map(([n, v]): [string, Trace] => [n, fromBtc(v as TraceView)]),
  ...(
    [
      ["Ethereum bridge", ethBridge],
      ["Ethereum Exchange 10", ethExchange10],
      ["Ethereum WETH", ethWeth],
      ["Ethereum WETH, Poison", ethWethPoison],
      ["OP withdrawal", opWithdrawal],
      ["Ethereum forward with a swap", ethForward],
      ["Ethereum backward through a swap", ethBackward],
      ["Tron Hamas", tronHamas],
      ["Tron SDNY", tronSdny],
    ] as [string, unknown][]
  ).map(([n, v]): [string, Trace] => [n, fromAccount(v as AccountTraceView)]),
];

describe("rules", () => {
  it("come from the engine with their thresholds", () => {
    expect(RULES.length).toBeGreaterThan(10);
    for (const r of RULES) {
      expect(r.name, r.id).not.toBe("");
      expect(r.thresholds.length, r.id).toBeGreaterThan(0);
      expect(r.limits, r.id).not.toBe("");
      expect(r.section, r.id).toMatch(/^\d+(\.\d+a?)?$/);
    }
    // Written from the constants: change detection's weights and score levels.
    expect(ruleFor("change.address_type")!.thresholds.join(" ")).toContain("0.95");
    expect(ruleFor("service.busy_address")!.thresholds[0]).toContain("1,000 transactions");
  });

  it("match a heuristic exactly, else its family", () => {
    expect(ruleFor("coinjoin")!.id).toBe("coinjoin");
    expect(ruleFor("coinjoin.whirlpool_tx0")!.id).toBe("coinjoin.whirlpool_tx0");
    expect(ruleFor("allocation.pro-rata")!.id).toBe("allocation");
    expect(ruleFor("allocation.pro_rata")!.id).toBe("allocation");
    expect(ruleFor("allocationx")).toBeUndefined();
    expect(ruleFor("made.up")).toBeUndefined();
    expect(claimRule({ kind: "fact" })!.id).toBe("fact");
    expect(claimRule({ kind: "attribution", source: "ofac", confidence: "high", as_of: null })!.id).toBe("label");
  });

  // Advanced view shows the id the engine wrote where the rule goes by a shorter one.
  it("keep the id written on a claim when it is narrower than the rule's", () => {
    const inferred = (heuristic: string) => ({ kind: "inference" as const, heuristic, confidence: "medium" as const, evidence: [] });
    expect(claimHeuristic(inferred("allocation.fifo"))).toEqual({ heuristic: "allocation.fifo" });
    expect(claimHeuristic(inferred("service.busy_wallet"))).toEqual({});
    expect(claimHeuristic({ kind: "fact" })).toEqual({});
    expect(claimHeuristic({ kind: "attribution", source: "ofac", confidence: "high", as_of: null })).toEqual({});
  });
});

describe("why on a transaction page", () => {
  const ids = (kind: string, change: unknown, peel: boolean) => txReasons({ shape: { kind }, change, peel }).map((r) => r.rule.id);

  it("names the rules behind its shape, its change and a peel step", () => {
    expect(ids("coinjoin", null, false)).toEqual(["coinjoin"]);
    expect(ids("whirlpool_tx0", { output: 1 }, false)).toEqual(["coinjoin.whirlpool_tx0", "change"]);
    expect(ids("batch_payout", null, false)).toEqual(["service.tx_shape"]);
    expect(ids("consolidation", null, false)).toEqual(["service.tx_shape"]);
    expect(ids("simple", { output: 0 }, true)).toEqual(["change", "peel"]);
  });

  it("has nothing to explain on a plain payment without change", () => {
    expect(ids("simple", null, false)).toEqual([]);
    expect(ids("coinbase", null, false)).toEqual([]);
  });
});

describe.each(traces)("why: %s", (_, t) => {
  it("explains every lead by its claim's rule, and its amount's when that is an allocation", () => {
    for (const lead of t.leads) {
      const ids = leadReasons(t, lead).map((r) => r.rule.id);
      expect(ids.length, lead.title).toBeGreaterThan(0);
      if (lead.claim.kind === "inference") expect(ids[0], lead.claim.heuristic).toBe(ruleFor(lead.claim.heuristic)!.id);
      const written = leadReasons(t, lead)[0]!.heuristic;
      if (written !== undefined) expect(lead.claim.kind === "inference" && lead.claim.heuristic, lead.title).toBe(written);
      if (isAllocated(t, lead)) expect(ids, lead.title).toContain("allocation");
      expect(new Set(ids).size).toBe(ids.length);
      for (const r of leadRecords(lead)) expect(r.id).toMatch(/^(0x)?[0-9a-f]{64}$/i);
    }
  });

  it("explains change, peel steps, swaps and allocations on flows", () => {
    for (const e of t.graph.edges) {
      const ids = edgeReasons(t, e).map((r) => r.rule.id);
      if (e.role.role === "change") expect(ids).toContain("change");
      if (e.peel) expect(ids).toContain("peel");
      if (e.role.role === "swap") expect(ids).toContain("swap");
      if (t.chain === "bitcoin") expect(ids).not.toContain("swap");
    }
  });
});

describe("the version a trace's rules are printed from", () => {
  it("says nothing when the trace was made by the running version", () => {
    expect(rulesVersionNote("0.3.0", "0.3.0")).toBeNull();
  });

  it("says which version made the trace when it is another, or not recorded", () => {
    expect(rulesVersionNote("0.2.0", "0.3.0")).toBe(
      "This trace was made by ChainTrail 0.2.0; the rules are printed as ChainTrail 0.3.0 applies them. A threshold can have been different when the trace was made.",
    );
    expect(rulesVersionNote(null, "0.3.0")).toContain("by a version of ChainTrail that did not record its number");
    expect(rulesVersionNote(undefined, "0.3.0")).not.toBeNull();
  });

  it("does not assume the versions agree when the running one is not known", () => {
    expect(rulesVersionNote("0.3.0", null)).toContain("as the version now running applies them");
    expect(rulesVersionNote(null, null)).not.toBeNull();
  });
});

describe("why on a change flow", () => {
  const t = fromBtc(btcForward as unknown as TraceView);
  const change = t.graph.edges.find((e) => e.role.role === "change")!;

  it("is in the recorded trace", () => expect(change).toBeDefined());

  it("shows the signals that picked the output", () => {
    const e = { ...change, role: { role: "change" as const, confidence: "high" as const, evidence: ["sends back to an input address (address reuse)"] } };
    const why = edgeReasons(t, e).find((r) => r.rule.id === "change")!;
    expect(why.signals).toEqual(["sends back to an input address (address reuse)"]);
    expect(why.note).toBeUndefined();
  });

  it("says when a saved trace did not record them", () => {
    const e = { ...change, role: { role: "change" as const, confidence: "high" as const } };
    const why = edgeReasons(t, e).find((r) => r.rule.id === "change")!;
    expect(why.signals).toBeUndefined();
    expect(why.note).toMatch(/before the signals .* were recorded/);
  });

  it("keeps a lone transfer's signals on a combined line, and only the rules for several", () => {
    const e = { ...change, role: { role: "change" as const, confidence: "high" as const, evidence: ["only output smaller than every input"] } };
    expect(combinedReasons(t, [e]).find((r) => r.rule.id === "change")!.signals).toEqual(["only output smaller than every input"]);
    const both = combinedReasons(t, [e, { ...e, peel: true }]);
    expect(both.map((r) => r.rule.id)).toEqual(expect.arrayContaining(["change", "peel"]));
    expect(both.every((r) => r.signals === undefined && r.note === undefined)).toBe(true);
  });

  it("adds the allocation rule when the transfer's funds were mixed", () => {
    expect(edgeReasons(t, change, true).map((r) => r.rule.id)).toContain("allocation");
  });
});
