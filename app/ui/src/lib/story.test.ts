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
import { routeTable } from "./routeTable";
import { QUICK_STEP, basisText, outcomeGroup, storyAnswer, storyRoute } from "./story";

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

describe("story: the short answer", () => {
  it.each(traces)("%s: every lead is in one group, and the groups and the rest add up to the traced amount", (_, t) => {
    const a = storyAnswer(t);
    const seen = a.outcomes.flatMap((o) => o.leads).sort((x, y) => x - y);
    expect(seen).toEqual(t.leads.map((_, i) => i));
    for (const o of a.outcomes) {
      expect(o.leads.every((i) => outcomeGroup(t.leads[i]!) === o.group)).toBe(true);
      expect(o.equiv).toBe(o.leads.reduce((s, i) => s + t.leads[i]!.equiv, 0n));
    }
    const inLeads = a.outcomes.reduce((s, o) => s + o.equiv, 0n);
    expect(inLeads + a.rest).toBe(inLeads > t.seedAmount ? inLeads : t.seedAmount);
    // Largest first, and the headline is a group's own sentence.
    for (let k = 1; k < a.outcomes.length; k++) expect(a.outcomes[k - 1]!.equiv >= a.outcomes[k]!.equiv).toBe(true);
    expect(a.outcomes.map((o) => o.text)).toContain(a.headline);
  });

  it("leads with the exchanges when any were reached, and names a label as a label", () => {
    const a = storyAnswer(btc(btcBackward));
    expect(a.outcomes[0]!.group).toBe("exchange");
    expect(a.headline).toMatch(/came from addresses labelled or detected as exchanges/);
    const f = storyAnswer(account(tronForward));
    expect(f.headline).toMatch(/^[\d.,<>%]+% reached addresses labelled or detected as exchanges\.$/);
  });

  it("says when funds were not followed to their end", () => {
    const a = storyAnswer(btc(btcForward));
    expect(a.outcomes.map((o) => o.group)).toEqual(["open"]);
    expect(a.headline).toMatch(/not followed to its end/);
  });
});

describe("story: the route to one end", () => {
  it.each(traces)("%s: every transfer of the route table is told once, in order", (_, t) => {
    t.leads.forEach((_, i) => {
      const s = storyRoute(t, i);
      const table = routeTable(t, i);
      expect(s === null).toBe(table === null);
      if (!s || !table) return;
      expect(s.steps.flatMap((x) => x.rows.map((r) => r.edge))).toEqual(table.rows.map((r) => r.edge));
      for (const step of s.steps) {
        expect(step.text.length).toBeGreaterThan(0);
        // A step joins transfers only when each follows the one before within the hour.
        for (let k = 1; k < step.rows.length; k++) {
          const [p, r] = [step.rows[k - 1]!, step.rows[k]!];
          expect(r.time! - p.time!).toBeLessThan(QUICK_STEP);
        }
        // An allocation anywhere in the step is never told as a fact.
        if (step.rows.some((r) => r.basis === "allocation")) expect(step.basis.kind).not.toBe("fact");
        if (step.rows.some((r) => r.role.role === "change")) expect(step.basis.kind).toBe("inferred");
      }
      expect(s.end.title).toBe(t.leads[i]!.title);
      expect(s.known.length).toBeGreaterThan(0);
      // Shares after mixing are said not to be the same coins.
      if (table.allocatedFrom !== null) expect(s.notKnown.join(" ")).toMatch(/same coins/);
      if (t.leads[i]!.claim.kind === "attribution") expect(s.notKnown.join(" ")).toMatch(/a lead, not proof/);
    });
  });

  it("tells the Colonial Pipeline demo in plain words: rests, shares and where it stops", () => {
    const t = btc(btcForward);
    const largest = t.leads.reduce((b, l, i) => (l.equiv > t.leads[b]!.equiv ? i : b), 0);
    const s = storyRoute(t, largest)!;
    expect(s.intro).toMatch(/^The trace starts from 75(\.\d+)? BTC paid on 2021-05-08/);
    expect(s.steps[0]!.text).toMatch(/^63\.75 BTC moved from DarkSide \(bc1q7eqw…fytpsf\) to address bc1qxu83…eqwg45\.$/);
    expect(s.steps.some((x) => /^After \d+ days at address /.test(x.rest ?? ""))).toBe(true);
    expect(s.steps.every((x) => x.basis.kind === "allocation")).toBe(true);
    expect(s.end.kind).toBe("Not followed");
    expect(s.notKnown.join(" ")).toMatch(/trace onward to find out/);
    // The other branch rested five months: said in a sentence of its own.
    const branch = t.leads.findIndex((_, i) => i !== largest && storyRoute(t, i)!.steps.some((x) => /sat at .* for 5 months/.test(x.rest ?? "")));
    expect(branch).toBeGreaterThanOrEqual(0);
  });

  it("tells transfers within the hour as one step", () => {
    const quick = traces.flatMap(([, t]) => t.leads.flatMap((_, i) => storyRoute(t, i)?.steps ?? [])).filter((x) => x.rows.length > 1);
    expect(quick.length).toBeGreaterThan(0);
    for (const x of quick) expect(x.text).toMatch(/moved through \d+ addresses( in [^,]+)?, from /);
  });

  it("names the basis of a step in words", () => {
    expect(basisText({ kind: "fact" })).toBe("On-chain fact");
    expect(basisText({ kind: "allocation", rule: "pro-rata" })).toBe("Share counted by the pro-rata rule");
    expect(basisText({ kind: "inferred", what: "likely change back to the sender", confidence: "medium" })).toMatch(/^Inferred/);
  });
});
