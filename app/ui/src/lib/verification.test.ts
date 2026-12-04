import { describe, expect, it } from "vitest";
import type { Verification } from "../api/types";
import { tallies, verdict } from "./verification";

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
