import { describe, expect, it } from "vitest";
import type { AccountTraceView, ArrivalOutcome, BridgeExit, BridgeOutcome } from "../api/types";
import ethBridge from "../../fixtures/eth_trace_bridge.json";
import opWithdrawal from "../../fixtures/op_trace_withdrawal.json";
import ethBackward from "../../fixtures/synthetic-eth_trace_backward.json";
import { CROSS_MARKER, CROSS_MEANING, CROSS_NAMES, CROSS_ORDER, CROSS_SHORT, continueRoute, crossFacts, crossLabel, crossWhere } from "./cross";
import { buildDisplay, findNodes, leadPath, leadSpine, nodeForLead } from "./graph";
import { nodeStyleKey } from "./meaning";
import { fromAccount } from "./model";

const bridge = ethBridge as unknown as AccountTraceView;
const withdrawal = opWithdrawal as unknown as AccountTraceView;

/** The fixture with its leads' transfers into bridges changed. */
function variant(change: (exits: BridgeExit[][]) => void): AccountTraceView {
  const v = JSON.parse(JSON.stringify(bridge)) as AccountTraceView;
  change(v.report.leads.map((l) => l.bridge_exits ?? []));
  return v;
}

const recorded = bridge.report.leads[1]!.bridge_exits![0]!.outcome as Extract<BridgeOutcome, { status: "recorded" }>;
const arrived = bridge.report.leads[5]!.bridge_exits![0]!.arrival as Extract<ArrivalOutcome, { status: "arrived" }>;
const opts = (minShareBp = 0, keep = new Set<string>(), keepEdges = new Set<string>()) => ({
  minShareBp,
  simplify: true,
  expanded: new Set<string>(),
  keep,
  keepEdges,
});

describe("how far a transfer into a bridge is known to have gone", () => {
  it("is read off the bridge's record and what the other chain shows", () => {
    expect(crossFacts({ outcome: recorded, arrival: null })).toEqual({ status: "recorded", recipient: recorded.deposit.recipient, chain: null });
    expect(crossFacts({ outcome: recorded, arrival: { status: "unknown", reason: "not read" } }).status).toBe("recorded");
    expect(crossFacts({ outcome: recorded, arrival: arrived })).toEqual({ status: "arrived", recipient: arrived.recipient.value, chain: "optimism" });
    expect(crossFacts({ outcome: recorded, arrival: { status: "not_delivered", chain: "base", tx_hash: "0x1", reason: "the call failed" } })).toEqual({
      status: "not_delivered",
      recipient: recorded.deposit.recipient,
      chain: "base",
    });
  });

  it("names no recipient where the records do not settle one", () => {
    const none = { status: "not_known", recipient: null, chain: null };
    expect(crossFacts({ outcome: { status: "ambiguous", recipients: ["0xa", "0xb"] }, arrival: null })).toEqual(none);
    expect(crossFacts({ outcome: { status: "not_recorded", reason: "no event" }, arrival: null })).toEqual(none);
    // An arrival without a record it belongs to is not used.
    expect(crossFacts({ outcome: { status: "not_recorded", reason: "no event" }, arrival: arrived })).toEqual(none);
    expect(crossLabel(none as ReturnType<typeof crossFacts>)).toBe("Recipient not known");
  });

  it("says a chain only where it was read there", () => {
    const who = "0x85b893…813222";
    expect(crossWhere(crossFacts({ outcome: recorded, arrival: arrived }))).toBe(`${who} on OP Mainnet`);
    expect(crossWhere(crossFacts({ outcome: recorded, arrival: null }))).toBe(`${who} named by the bridge's record`);
    expect(crossWhere(crossFacts({ outcome: recorded, arrival: { status: "not_delivered", chain: "arbitrum", tx_hash: "0x1", reason: "r" } }))).toBe(
      `${who} not delivered on Arbitrum One`,
    );
  });

  it("has words, a marker and a meaning for every status, and overstates none", () => {
    for (const s of CROSS_ORDER) {
      expect(CROSS_NAMES[s]).toBeTruthy();
      expect(CROSS_SHORT[s]).toMatch(/^bridge: /);
      expect(CROSS_MARKER[s]).toBeTruthy();
      expect(CROSS_MEANING[s].length).toBeGreaterThan(60);
    }
    expect(new Set(Object.values(CROSS_MARKER)).size).toBe(CROSS_ORDER.length);
    expect(CROSS_MEANING.recorded).toContain("not where they were seen to arrive");
    expect(CROSS_MEANING.arrived).toContain("Who controls the recipient address is not established");
    expect(CROSS_MEANING.not_known).toContain("Nothing is guessed");
  });

  it("continues from an arrival with the traced part of the deposit, and from nothing else", () => {
    const whole = continueRoute({ amount: BigInt(arrived.amount), arrival: arrived }, null);
    expect(whole).toMatchObject({ page: "atrace", chain: "optimism", params: { hash: arrived.tx_hash, to: arrived.recipient.value, direction: "forward", run: true } });
    expect(whole?.page === "atrace" && whole.params?.share).toBeUndefined();
    const part = continueRoute({ amount: 5n, arrival: arrived }, "0xmixed");
    expect(part?.page === "atrace" && part.params).toMatchObject({ share: "5", mixed: "0xmixed" });
    expect(continueRoute({ amount: 5n, arrival: null }, null)).toBeNull();
    expect(continueRoute({ amount: 5n, arrival: { status: "unknown", reason: "r" } }, null)).toBeNull();
    expect(continueRoute({ amount: 5n, arrival: { status: "not_delivered", chain: "base", tx_hash: "0x1", reason: "r" } }, null)).toBeNull();
  });
});

describe("cross-chain links in the trace model", () => {
  const t = fromAccount(bridge);
  const remotes = t.graph.nodes.filter((n) => n.kind === "remote");
  const links = t.graph.edges.filter((e) => e.role.role === "bridge");

  it("draws one link per transfer into a bridge, from the bridge to who its record names", () => {
    const exits = bridge.report.leads.flatMap((l) => l.bridge_exits ?? []);
    expect(links).toHaveLength(exits.length);
    expect(remotes).toHaveLength(2);
    for (const e of links) {
      const lead = t.leads[e.cross!.lead]!;
      const exit = lead.bridgeExits![e.cross!.exit]!;
      expect(t.graph.nodes.find((n) => n.id === e.source)?.address).toBe(lead.address);
      expect(e.amount).toBe(exit.amount);
      expect(e.txid).toBe(exit.txid);
      expect(t.graph.nodes.find((n) => n.id === e.target)?.cross?.links).toContainEqual(e.cross);
    }
    const byStatus = Object.fromEntries(remotes.map((n) => [n.cross!.status, n]));
    expect(byStatus.arrived?.cross).toMatchObject({ chain: "optimism", recipient: arrived.recipient.value });
    expect(byStatus.arrived?.label).toBe("0x85b893…813222\non OP Mainnet");
    expect(byStatus.recorded?.cross).toMatchObject({ chain: null, recipient: recorded.deposit.recipient });
    expect(byStatus.recorded?.label).toBe("0x85b893…813222\nnamed by the bridge's record");
    // Only an arrival has a time: when the other chain shows it.
    expect(links.find((e) => e.role.role === "bridge" && e.role.status === "arrived")?.time).toBe(arrived.time);
    expect(links.find((e) => e.role.role === "bridge" && e.role.status === "recorded")?.time).toBeNull();
  });

  it("keeps the other chain's recipient apart from this chain's addresses", () => {
    // The recipient is written like the address the trace starts at: it is still another point.
    const seed = t.graph.nodes.filter((n) => n.seed);
    expect(seed).toHaveLength(1);
    for (const n of remotes) {
      expect(n.address).toBeNull();
      expect(n.lead).toBeNull();
      expect(n.seed).toBe(false);
      expect(n.cross!.recipient).toBe(seed[0]!.address);
      expect(nodeStyleKey(n)).toBe("remote");
    }
    // Found by the recipient as well as the address of this chain.
    const found = findNodes(t, recorded.deposit.recipient);
    expect(found.filter((n) => n.kind === "remote")).toHaveLength(2);
    expect(found.some((n) => n.address === recorded.deposit.recipient)).toBe(true);
  });

  it("adds nothing to what moved on this chain", () => {
    const plain = bridge.graph.nodes;
    // Every point of the report's graph is still there with the amounts it had.
    for (const l of t.leads.filter((l) => l.bridgeExits?.length)) {
      const n = t.graph.nodes.find((x) => x.address === l.address && x.kind === "address")!;
      const was = plain.find((x) => x.id === l.address)!;
      expect(n.equivOut).toBe(BigInt(was.equiv_out));
      expect(n.equivIn).toBe(BigInt(was.equiv_in));
    }
    const leads = t.leads.reduce((s, l) => s + l.equiv, 0n);
    expect(leads + t.fees + t.belowThreshold - t.overAllocated).toBe(t.seedAmount);
    expect(t.flows).toHaveLength(bridge.report.flows.length);
  });

  it("shows a withdrawal from a rollup as arrived on Ethereum once it is finalized there", () => {
    const w = fromAccount(withdrawal);
    const remote = w.graph.nodes.filter((n) => n.kind === "remote");
    expect(remote).toHaveLength(1);
    expect(remote[0]!.cross).toMatchObject({ status: "arrived", chain: "ethereum" });
  });

  it("draws a link to an unknown recipient where the records differ or none was read", () => {
    const v = fromAccount(
      variant((exits) => {
        exits[1]![0]!.outcome = { status: "ambiguous", recipients: ["0xa", "0xb"] };
        exits[5]![0]!.outcome = { status: "not_recorded", reason: "no deposit event in the receipt" };
      }),
    );
    const remote = v.graph.nodes.filter((n) => n.kind === "remote");
    expect(remote).toHaveLength(2);
    for (const n of remote) {
      expect(n.cross).toMatchObject({ status: "not_known", recipient: null, chain: null });
      expect(n.label).toBe("Recipient not known");
    }
  });

  it("says a recorded deposit was not delivered where the other chain shows that", () => {
    const v = fromAccount(
      variant((exits) => {
        exits[5]![0]!.arrival = { status: "not_delivered", chain: "optimism", tx_hash: arrived.tx_hash, reason: "the relay failed" };
      }),
    );
    const n = v.graph.nodes.find((x) => x.cross?.status === "not_delivered");
    expect(n?.label).toBe("0x85b893…813222\nnot delivered on OP Mainnet");
    expect(v.graph.edges.find((e) => e.target === n?.id)?.time).toBeNull();
  });

  it("gathers transfers recorded for one recipient with one outcome at one point", () => {
    const v = fromAccount(
      variant((exits) => {
        const again = JSON.parse(JSON.stringify(exits[1]![0]!)) as BridgeExit;
        again.tx_hash = "0x" + "9".repeat(64);
        again.amount = "50000000000000";
        exits[1]![0]!.amount = "150000000000000";
        exits[1]!.push(again);
      }),
    );
    const at = v.graph.nodes.filter((n) => n.cross?.status === "recorded");
    expect(at).toHaveLength(1);
    expect(at[0]!.cross!.links).toEqual([
      { lead: 1, exit: 0 },
      { lead: 1, exit: 1 },
    ]);
    expect(at[0]!.amountIn).toBe(200000000000000n);
    // The parts add up to no more than the lead they belong to.
    expect(at[0]!.equivIn).toBe(v.leads[1]!.equiv);
    const d = buildDisplay(v, opts());
    const line = d.elements.find((e) => e.group === "edges" && e.data.target === at[0]!.id)!;
    expect(line.data.label).toBe("bridge: recorded (2 transfers)");
    expect(d.edgeMembers.get(String(line.data.id))).toEqual(["cross|1|0", "cross|1|1"]);
  });

  it("is not drawn for traces that have no such records", () => {
    const back = fromAccount(ethBackward as unknown as AccountTraceView);
    expect(back.graph.nodes.some((n) => n.kind === "remote")).toBe(false);
    expect(back.graph.edges.some((e) => e.role.role === "bridge")).toBe(false);
  });
});

describe("cross-chain links on the graph", () => {
  const t = fromAccount(bridge);
  const d = buildDisplay(t, opts());
  const classes = (id: string) => String(d.elements.find((e) => e.data.id === id)?.classes ?? "").split(" ");

  it("draws each with its own line style and the status in words, not an amount", () => {
    for (const e of t.graph.edges.filter((x) => x.role.role === "bridge")) {
      const status = e.role.role === "bridge" ? e.role.status : "not_known";
      const el = d.elements.find((x) => x.data.id === d.edgeOf.get(e.id))!;
      expect(classes(String(el.data.id))).toEqual(expect.arrayContaining(["bridge", `cross-${status}`]));
      expect(el.data.label).toBe(CROSS_SHORT[status]);
      expect(classes(e.target)).toEqual(expect.arrayContaining(["remote", `cross-${status}`]));
      // The amount is on the point the link leads to.
      expect(String(d.elements.find((x) => x.data.id === e.target)!.data.label)).toMatch(/ ETH$/);
    }
    expect(d.unlinked).toBe(0);
    expect(d.total).toBe(t.graph.nodes.length);
  });

  it("belongs to the lead at its bridge: selecting that lead shows and keeps the link", () => {
    t.leads.forEach((l, i) => {
      const p = leadPath(t, i);
      const mine = t.graph.edges.filter((e) => e.cross?.lead === i);
      expect(mine.length).toBe(l.bridgeExits?.length ?? 0);
      for (const e of t.graph.edges.filter((x) => x.cross)) {
        expect(p.edges.has(e.id)).toBe(e.cross!.lead === i);
        if (e.cross!.lead === i) expect(p.nodes.has(e.target)).toBe(true);
      }
      // Kept when small flows are hidden, like the rest of the lead's main route.
      const s = leadSpine(t, i);
      const hidden = buildDisplay(t, opts(10_000, s.nodes, s.edges));
      for (const e of mine) expect(hidden.edgeOf.has(e.id)).toBe(true);
    });
    // The link ends at its own point, never at the lead's.
    expect(nodeForLead(t, 5)?.kind).toBe("address");
  });
});
