import { describe, expect, it } from "vitest";
import { bridgeExitText } from "./bridge";
import type { MBridgeExit } from "./model";

const exit = (outcome: MBridgeExit["outcome"], amount = 60n): MBridgeExit => ({
  txid: "0xabc",
  from: "0x85b893365f37ce0f4e11119b316b76430d813222",
  asset: { symbol: "ETH", decimals: 18, contract: null },
  amount,
  transferAmount: 60n,
  outcome,
  arrival: null,
});

describe("bridge exits", () => {
  it("say the recipient is a fact and the destination a label", () => {
    const t = bridgeExitText(
      exit({
        status: "recorded",
        destination: "Polygon PoS bridge",
        destination_claim: { kind: "attribution", source: "polygon-bridge", confidence: "high", as_of: null },
        deposit: {
          index: 585,
          protocol: "polygon_pos",
          contract: { chain: "ethereum", value: "0x8484ef722627bf18ca5ae6bcf031c23e6e922b30" },
          depositor: { chain: "ethereum", value: "0x85b893365f37ce0f4e11119b316b76430d813222" },
          recipient: "0x85b893365f37ce0f4e11119b316b76430d813222",
          amount: "60",
        },
        identical: 0,
      }),
    );
    expect(t.headline).toContain("0x85b893365f37ce0f4e11119b316b76430d813222");
    expect(t.headline).toContain("Polygon PoS bridge");
    expect(t.details.join("\n")).toContain("on-chain fact");
    expect(t.details.join("\n")).toMatch(/Destination: the label of that contract \(polygon-bridge, high confidence\), an attribution/);
    expect(t.details.join("\n")).toContain("not checked");
  });

  it("say an arrival is a fact of the other chain, and why one is not known", () => {
    const recorded: MBridgeExit["outcome"] = {
      status: "recorded",
      destination: "Base (canonical bridge, OP Stack)",
      destination_claim: { kind: "attribution", source: "base-bridge", confidence: "high", as_of: null },
      deposit: {
        index: 633,
        protocol: "op_stack",
        contract: { chain: "ethereum", value: "0x49048044d57e1c92a77f79988d21fa8faf74e97e" },
        depositor: { chain: "ethereum", value: "0x25fae81c1808d6db9a2c3377da110c85e4a04999" },
        recipient: "0x25fae81c1808d6db9a2c3377da110c85e4a04999",
        amount: "500000000000000",
      },
      identical: 0,
    };
    const t = bridgeExitText({
      ...exit(recorded),
      arrival: {
        status: "arrived",
        chain: "base",
        tx_hash: "0xba1678aa23ad3456164ef284cfcd8558b76544949e94895e2533649f50f2da41",
        block_height: 67802547,
        time: 1765000000,
        recipient: { chain: "base", value: "0x25fae81c1808d6db9a2c3377da110c85e4a04999" },
        asset: { chain: "base", symbol: "ETH", decimals: 18, contract: null },
        amount: "500000000000000",
      },
    });
    expect(t.arrival).toContain("Arrived on Base: 0.0005 ETH");
    expect(t.arrival).toContain("on-chain fact of Base");
    expect(t.details.join("\n")).not.toContain("not checked");
    const u = bridgeExitText({ ...exit(recorded), arrival: { status: "unknown", reason: "not there yet" } });
    expect(u.arrival).toBe("Arrival not known: not there yet");
  });

  it("never pick a recipient when the records disagree", () => {
    const t = bridgeExitText(exit({ status: "ambiguous", recipients: ["0xaa", "0xbb"] }, 30n));
    expect(t.headline).toContain("not known");
    expect(t.details[0]).toContain("traced of");
    const n = bridgeExitText(exit({ status: "not_recorded", reason: "no record" }));
    expect(n.details).toContain("no record");
  });
});
