import { describe, expect, it } from "vitest";
import type { AccountTraceView, TraceView } from "../api/types";
import btcForward from "../../fixtures/btc_trace_forward.json";
import btcBackward from "../../fixtures/btc_trace_backward.json";
import btcLarge from "../../fixtures/btc_trace_large.json";
import btcFanin from "../../fixtures/btc_trace_fanin.json";
import btcChain from "../../fixtures/btc_trace_chain.json";
import btcAllOutputs from "../../fixtures/btc_trace_alloutputs.json";
import ethBridge from "../../fixtures/eth_trace_bridge.json";
import ethExchange from "../../fixtures/eth_trace_exchange10.json";
import ethWeth from "../../fixtures/eth_trace_weth.json";
import ethWethPoison from "../../fixtures/eth_trace_weth_poison.json";
import opWithdrawal from "../../fixtures/op_trace_withdrawal.json";
import ethBackward from "../../fixtures/synthetic-eth_trace_backward.json";
import ethForward from "../../fixtures/synthetic-eth_trace_forward.json";
import ethForwardPoison from "../../fixtures/synthetic-eth_trace_forward_poison.json";
import tronBackward from "../../fixtures/synthetic-tron_trace_backward.json";
import tronForward from "../../fixtures/synthetic-tron_trace_forward.json";
import tronHamas from "../../fixtures/tron_trace_hamas.json";
import tronSdny from "../../fixtures/tron_trace_sdny.json";
import { type Trace, fromAccount, fromBtc } from "./model";
import { TIMELINE_GAP_SAID, timelineLayout } from "./timeline";
import { routeTable } from "./routeTable";

const btc = (v: unknown) => fromBtc(v as TraceView);
const account = (v: unknown) => fromAccount(v as AccountTraceView);
const traces: [string, Trace][] = [
  ["Bitcoin forward", btc(btcForward)],
  ["Bitcoin backward", btc(btcBackward)],
  ["Bitcoin large fan-out", btc(btcLarge)],
  ["Bitcoin fan-in", btc(btcFanin)],
  ["Bitcoin long chain", btc(btcChain)],
  ["Bitcoin all outputs", btc(btcAllOutputs)],
  ["Ethereum bridges", account(ethBridge)],
  ["Ethereum exchange", account(ethExchange)],
  ["Ethereum WETH", account(ethWeth)],
  ["Ethereum WETH, Poison", account(ethWethPoison)],
  ["OP Mainnet withdrawal", account(opWithdrawal)],
  ["Ethereum backward (synthetic)", account(ethBackward)],
  ["Ethereum forward (synthetic)", account(ethForward)],
  ["Ethereum forward, Poison (synthetic)", account(ethForwardPoison)],
  ["Tron backward (synthetic)", account(tronBackward)],
  ["Tron forward (synthetic)", account(tronForward)],
  ["Tron Hamas", account(tronHamas)],
  ["Tron SDNY", account(tronSdny)],
];

describe("timeline", () => {
  it.each(traces)("%s: every dated transfer is a mark at its time, within the width", (_, t) => {
    t.leads.forEach((_, i) => {
      const tl = timelineLayout(t, i, 700)!;
      const rows = routeTable(t, i)!.rows.filter((r) => r.from.node !== r.to.node);
      expect(tl.marks.length + tl.undated).toBe(rows.length);
      for (const m of tl.marks) {
        expect(m.x).toBeGreaterThanOrEqual(0);
        expect(m.x).toBeLessThanOrEqual(700 + 1e-6);
        expect(tl.lanes[m.from]!.node).toBe(m.row.from.node);
        expect(tl.lanes[m.to]!.node).toBe(m.row.to.node);
      }
      // Later moments sit further right.
      for (let k = 1; k < tl.ticks.length; k++) {
        expect(tl.ticks[k]!.time).toBeGreaterThan(tl.ticks[k - 1]!.time);
        expect(tl.ticks[k]!.x).toBeGreaterThanOrEqual(tl.ticks[k - 1]!.x);
      }
      for (const l of tl.lanes) expect(l.x1).toBeGreaterThanOrEqual(l.x0);
      for (const g of tl.gaps) expect(g.seconds).toBeGreaterThanOrEqual(TIMELINE_GAP_SAID);
      expect(tl.lanes.filter((l) => l.end).length).toBeLessThanOrEqual(1);
    });
  });

  it("shows the Colonial ransom's weeks-long wait on the axis, and the quick first moves apart", () => {
    const t = btc(btcForward);
    const tl = timelineLayout(t, 0, 700)!;
    expect(tl.gaps.some((g) => /days/.test(g.text) && g.seconds > 14 * 86_400)).toBe(true);
    expect(tl.summary).toMatch(/^\d+ transfers over .* from the start of the trace/);
    const xs = tl.ticks.map((k) => k.x);
    for (let k = 1; k < xs.length; k++) expect(xs[k]! - xs[k - 1]!).toBeGreaterThan(10);
  });
});
