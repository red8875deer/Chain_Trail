import { describe, expect, it } from "vitest";
import { bridgeExitText } from "./bridge";
import type { ToChain } from "../api/types";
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

  it("say a withdrawal is recorded on the rollup and finalized on Ethereum", () => {
    // The OP Mainnet withdrawal 0x34c7e0a3… and its finalization 0x0dff5265… (ADR-0027).
    const withdrawal = {
      chain: "ethereum" as const,
      contract: "0xbeb5fc579115071764c7423a4f12edde41f106ed",
      id: "0xc6059cb1da4d3e376566e4830c43d21b24136615da7032fadd4b199cdda9331e",
      message: "0x0330865e2e917fea29931fe832804f7042e5d16ff8459d12c4dd8561beda4543",
    };
    const t = bridgeExitText({
      ...exit({
        status: "recorded",
        destination: "OP Mainnet (canonical bridge, OP Stack)",
        destination_claim: { kind: "attribution", source: "op-stack-l2-bridges", confidence: "high", as_of: null },
        deposit: {
          index: 49,
          protocol: "op_stack",
          contract: { chain: "optimism", value: "0x4200000000000000000000000000000000000010" },
          relay: { chain: "optimism", value: "0x4200000000000000000000000000000000000016" },
          depositor: { chain: "optimism", value: "0x11fc92f8f1777fbe407eef51b8807f8540528568" },
          recipient: "0x11fc92f8f1777fbe407eef51b8807f8540528568",
          amount: "64372468703371777392",
          withdrawal,
        },
        identical: 0,
      }),
      arrival: {
        status: "arrived",
        chain: "ethereum",
        tx_hash: "0x0dff5265a8c5fc0be1a09bfbc29b010a1a4e46778e4b0c26b45a3f0c9c23d9b3",
        block_height: 26044465,
        time: 1790218331,
        recipient: { chain: "ethereum", value: "0x11fc92f8f1777fbe407eef51b8807f8540528568" },
        asset: { chain: "ethereum", symbol: "ETH", decimals: 18, contract: null },
        amount: "64372468703371777392",
        event_index: 53,
        withdrawal,
      },
    });
    expect(t.kind).toBe("Bridge withdrawal");
    expect(t.headline).toMatch(/^to Ethereum, recorded for 0x11fc/);
    expect(t.details.join("\n")).toContain("withdrawal event of contract 0x4200000000000000000000000000000000000010 (log 49)");
    expect(t.arrival).toContain("Arrived on Ethereum: 64.372468703371777392 ETH");
    expect(t.arrival).toContain("finalizes withdrawal 0xc6059cb1");
  });

  it("say what fee a deposit's record states, or that it states none", () => {
    const deposit = (protocol: "arbitrum" | "scroll", fee: object) =>
      bridgeExitText(
        exit({
          status: "recorded",
          destination: "Arbitrum One",
          destination_claim: { kind: "attribution", source: "arbitrum-bridge", confidence: "high", as_of: null },
          deposit: {
            index: 43,
            protocol,
            contract: { chain: "ethereum", value: "0x4dbd4fc535ac27206064b68ffcf827b0a60bab3f" },
            depositor: { chain: "ethereum", value: "0x85b893365f37ce0f4e11119b316b76430d813222" },
            recipient: "0x85b893365f37ce0f4e11119b316b76430d813222",
            amount: "60",
            fee,
          },
          identical: 0,
        }),
      ).details.join("\n");
    const stated = deposit("arbitrum", { stated: "4351174685600", refund_to: "0x99e8" });
    expect(stated).toContain("Fee: 0.0000043511746856 ETH, recorded with the deposit (on-chain fact)");
    expect(stated).toContain("refunded to 0x99e8");
    const unstated = deposit("scroll", { unstated: true });
    expect(unstated).toContain("Scroll deposit event");
    expect(unstated).toContain("a fee the record does not state");
    expect(deposit("scroll", {})).not.toContain("Fee:");
  });

  it("say which chain a ZKsync record names, and what names its recipient", () => {
    const zk = (to_chain: ToChain) =>
      bridgeExitText(
        exit({
          status: "recorded",
          destination: "ZKsync (canonical bridge)",
          destination_claim: { kind: "attribution", source: "zksync-bridge", confidence: "high", as_of: null },
          deposit: {
            index: 148,
            protocol: "zksync",
            contract: { chain: "ethereum", value: "0x8829ad80e425c646dab305381ff105169feece56" },
            depositor: { chain: "ethereum", value: "0x85b893365f37ce0f4e11119b316b76430d813222" },
            recipient: "0x85b893365f37ce0f4e11119b316b76430d813222",
            amount: "60",
            to_chain,
          },
          identical: 0,
        }),
      );
    const t = zk({ id: 2741, contract: { chain: "ethereum", value: "0x2edc71e9991a962c7fe172212d1aa9e50480fbb9" } });
    expect(t.headline).toContain("into chain 2741 (Abstract Mainnet)");
    const d = t.details.join("\n");
    expect(d).toContain("ZKsync deposit event of contract 0x8829ad80e425c646dab305381ff105169feece56 (log 148)");
    expect(d).toContain("Chain: 2741, as the record names it (on-chain fact); Abstract Mainnet per ZKsync's documentation (an attribution)");
    expect(d).toContain("request of 0x2edc71e9991a962c7fe172212d1aa9e50480fbb9, the contract Ethereum's Bridgehub names for chain 2741");
    // A chain the documentation does not list is named by its id alone.
    const u = zk({ id: 99 });
    expect(u.headline).toMatch(/into chain 99$/);
    expect(u.details.join("\n")).not.toContain("Bridgehub");
  });

  it("say how a Hop record that names no depositor is this transfer's", () => {
    const usdc = { symbol: "USDC", decimals: 6, contract: "0xa0b86991c6218b36c1d19d4a2e9eb0ce3606eb48" };
    const hop = (identical: number) =>
      bridgeExitText({
        ...exit({
          status: "recorded",
          destination: "Hop Protocol (bridge)",
          destination_claim: { kind: "attribution", source: "hop-bridge", confidence: "high", as_of: null },
          deposit: {
            index: 394,
            protocol: "hop",
            contract: { chain: "ethereum", value: "0x3666f603cc164936c1b87e207f36beba4ac5f18a" },
            recipient: "0x641e4ddecb022690bf3d628ffc893e4638d7889e",
            token: { chain: "ethereum", value: usdc.contract },
            amount: "299693769",
            fee: { stated: "10000" },
            to_chain: { id: 100 },
          },
          identical,
        }),
        asset: usdc,
        amount: 299703769n,
        transferAmount: 299703769n,
      });
    const t = hop(0);
    expect(t.headline).toBe("recorded for 0x641e4ddecb022690bf3d628ffc893e4638d7889e through Hop Protocol (bridge) into chain 100 (Gnosis)");
    const d = t.details.join("\n");
    expect(d).toContain("Hop deposit event of contract 0x3666f603cc164936c1b87e207f36beba4ac5f18a (log 394)");
    expect(d).toContain(
      "Depositor: the record names none; it is this transfer's as the transaction's only transfer of this amount of USDC into Hop Protocol (bridge) from outside it",
    );
    expect(d).toContain("Chain: 100, as the record names it (on-chain fact); Gnosis per Hop's SDK (an attribution)");
    // The relayer's fee is in the deposited token, not ether.
    expect(d).toContain("Fee: 0.01 USDC, recorded with the deposit (on-chain fact), paid in the same transfer, the relayer's on the other chain");
    expect(d).toContain("Hop mints its own token for the recipient");
    // Identical records of one amount, as many as the transfers of it: each transfer paid one
    // (the exit may stand for more than one of them).
    const two = hop(1).details.join("\n");
    expect(two).toContain(
      "the transaction made 2 transfers of this amount of USDC into Hop Protocol (bridge) from outside it and Hop Protocol (bridge) recorded 2 identical deposits of it, so each of those transfers paid one of them",
    );
    expect(two).toContain("1 other identical deposit(s) in the transaction (recipient, chain, token, amount, fee): the record shown (its log, and any withdrawal id) is one of them");
  });

  it("say that Hop's CCTP bridge pays its fee on Ethereum and burns the rest through Circle", () => {
    const usdc = { symbol: "USDC", decimals: 6, contract: "0xa0b86991c6218b36c1d19d4a2e9eb0ce3606eb48" };
    const t = bridgeExitText({
      ...exit({
        status: "recorded",
        destination: "Hop Protocol (bridge)",
        destination_claim: { kind: "attribution", source: "hop-bridge", confidence: "high", as_of: null },
        deposit: {
          index: 1053,
          protocol: "hop_cctp",
          contract: { chain: "ethereum", value: "0x7e77461ca2a9d82d26fd5e0da2243bf72ea45747" },
          recipient: "0x946a89180365d054677d10b1a73235c0bee6734f",
          token: { chain: "ethereum", value: usdc.contract },
          amount: "1990000",
          fee: { stated: "10000" },
          to_chain: { id: 10 },
        },
        identical: 0,
      }),
      asset: usdc,
      amount: 2000000n,
      transferAmount: 2000000n,
    });
    expect(t.headline).toBe("recorded for 0x946a89180365d054677d10b1a73235c0bee6734f through Hop Protocol (bridge) into chain 10 (Optimism)");
    const d = t.details.join("\n");
    expect(d).toContain("Hop CCTP deposit event of contract 0x7e77461ca2a9d82d26fd5e0da2243bf72ea45747 (log 1053)");
    expect(d).toContain("Fee: 0.01 USDC, recorded with the deposit (on-chain fact), paid in the same transfer, to Hop's fee collector on Ethereum");
    expect(d).toContain("burned through Circle's CCTP for the recipient");
    expect(d).not.toContain("Hop mints its own token");
  });

  it("never pick a recipient when the records disagree", () => {
    const t = bridgeExitText(exit({ status: "ambiguous", recipients: ["0xaa", "0xbb"] }, 30n));
    expect(t.headline).toBe("not known which: the deposit records that match it differ");
    expect(t.details).toContain("Recipients of those records: 0xaa, 0xbb");
    expect(t.details[0]).toContain("traced of");
    const n = bridgeExitText(exit({ status: "not_recorded", reason: "no record" }));
    expect(n.details).toContain("no record");
  });
});
