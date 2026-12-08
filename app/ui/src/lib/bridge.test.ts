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

  it("never pick a recipient when the records disagree", () => {
    const t = bridgeExitText(exit({ status: "ambiguous", recipients: ["0xaa", "0xbb"] }, 30n));
    expect(t.headline).toContain("not known");
    expect(t.details[0]).toContain("traced of");
    const n = bridgeExitText(exit({ status: "not_recorded", reason: "no record" }));
    expect(n.details).toContain("no record");
  });
});
