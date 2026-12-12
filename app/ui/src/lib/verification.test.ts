import { describe, expect, it } from "vitest";
import type { Verification } from "../api/types";
import { keysAskedFor, tallies, verdict } from "./verification";

const zero = { checked: 0, proved: 0, agreed: 0, mismatched: 0, unverified: 0 };
const base: Verification = {
  chain: "bitcoin",
  sources: ["mempool.space", "blockstream.info"],
  verified_at: 1_796_000_000,
  trace_tip: 978_248,
  transactions: { ...zero, checked: 27, proved: 27 },
  spends: zero,
  addresses: { ...zero, checked: 1, agreed: 1 },
  findings: [],
  gaps: [],
};

describe("the verdict of a verification", () => {
  it("passes only with nothing wrong, unverified or unchecked", () => {
    expect(verdict(base).kind).toBe("passed");
    expect(verdict({ ...base, findings: [{ severity: "note", subject: "x:0", detail: "spent since" }] }).kind).toBe("passed");
    expect(verdict({ ...base, gaps: ["activity counts"] }).kind).toBe("incomplete");
    expect(verdict({ ...base, gaps: ["g"], findings: [{ severity: "unverified", subject: "t", detail: "d" }] }).kind).toBe("unverified");
    const wrong = verdict({
      ...base,
      gaps: ["g"],
      findings: [
        { severity: "unverified", subject: "t", detail: "d" },
        { severity: "mismatch", subject: "t", detail: "d" },
      ],
    });
    expect(wrong.kind).toBe("wrong");
    expect(wrong.text).toContain("Do not rely on this trace");
  });

  it("says how each kind of fact was checked, leaving out kinds the trace did not read", () => {
    const t = tallies(base);
    expect(t.map((x) => x.label)).toEqual(["Transactions", "Addresses (activity, contract or not)"]);
    expect(t[0]!.text).toBe("27 checked: 27 proved from the chain's own data");
  });
});

describe("the keys a verification's gaps ask for", () => {
  const eth: Verification = { ...base, chain: "ethereum", sources: ["ethereum-rpc.publicnode.com"] };
  it("offers Infura when an Ethereum check ran without it (the server's own gap text)", () => {
    const gap =
      "Ethereum facts are checked against Infura, which needs your free Infura key (add it in Settings): without it only the free public node checks them, which keeps receipts for about a week and sees no internal transfers or whole histories";
    expect(keysAskedFor({ ...eth, gaps: [gap] })).toEqual(["Infura"]);
  });

  it("offers Alchemy for traces read before it became Ethereum's reader, and both when both are asked for", () => {
    const alchemy = "activity counts: not checked (needs an Alchemy key: the free public node cannot list or count them)";
    expect(keysAskedFor({ ...eth, gaps: [alchemy] })).toEqual(["Alchemy"]);
    const arrivals = "bridge arrivals on Base: not checked (needs your Infura key, which checks them on Infura's node for that chain)";
    expect(keysAskedFor({ ...eth, gaps: [alchemy, arrivals] })).toEqual(["Infura", "Alchemy"]);
  });

  it("offers nothing no gap asks for, and nothing off the EVM chains", () => {
    expect(keysAskedFor({ ...eth, gaps: ["whole histories not checked (no other source could list them)"] })).toEqual([]);
    expect(keysAskedFor({ ...base, gaps: ["needs an Alchemy key"] })).toEqual([]);
  });
});
