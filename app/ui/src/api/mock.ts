// Mock mode (`?mock=1`): answers from responses recorded from the real service.
// Lets the app be demoed and its UI tested without network access.
//
// Ethereum and Tron: real recordings (fixtures/eth_*.json, tron_*.json; the court cases of
// docs/TRACING.md §7) answer requests for their own transaction or address; everything else
// gets the *synthetic* answers (fixtures/synthetic-*.json: the real service and trace engine
// on made-up chain data, crates/ct-service/examples/synthetic_ui_fixtures.rs). Real swaps
// and the Poison rule: WETH received by 0x6462…30f9 and unwrapped into ether
// (fixtures/eth_*weth*.json, pro-rata and Poison, ADR-0021).

import type { Commands, Verification } from "./types";
import status from "../../fixtures/status.json";
import resolveAddress from "../../fixtures/resolve_address.json";
import address from "../../fixtures/btc_address.json";
import txCoinjoin from "../../fixtures/btc_tx_coinjoin.json";
import txPayment from "../../fixtures/btc_tx_payment.json";
import traceForward from "../../fixtures/btc_trace_forward.json";
import traceBackward from "../../fixtures/btc_trace_backward.json";
import labelLookup from "../../fixtures/label_lookup.json";
import labelPacks from "../../fixtures/label_packs.json";
import ethTxPayment from "../../fixtures/synthetic-eth_tx_payment.json";
import ethTxSwap from "../../fixtures/synthetic-eth_tx_swap.json";
import ethTxFailed from "../../fixtures/synthetic-eth_tx_failed.json";
import tronTxPayment from "../../fixtures/synthetic-tron_tx_payment.json";
import ethAddress from "../../fixtures/synthetic-eth_address.json";
import ethAddressPage2 from "../../fixtures/synthetic-eth_address_page2.json";
import tronAddress from "../../fixtures/synthetic-tron_address.json";
import ethTxExchange10 from "../../fixtures/eth_tx_exchange10.json";
import ethAddressDp171 from "../../fixtures/eth_address_dp171.json";
import ethTxWeth from "../../fixtures/eth_tx_weth.json";
import ethAddressWeth from "../../fixtures/eth_address_weth.json";
import tronTxHamas from "../../fixtures/tron_tx_hamas.json";
import tronAddressTp36 from "../../fixtures/tron_address_tp36.json";
import tronTxSdny from "../../fixtures/tron_tx_sdny.json";

/** Real account traces, by seed transaction, direction and rule (loaded only when asked for). */
const REAL_TRACES: Record<string, () => Promise<{ default: unknown }>> = {
  "0x8de5a8ae18cc347467ee9729cfdc6d705a39dac10abb05d6c050f01cd3098e1b|forward|pro_rata": () =>
    import("../../fixtures/eth_trace_exchange10.json"),
  "06c0bbde913f3e24d5ccdf4698c5ed04d6c2949c62badf0eae45523e7c820e23|forward|pro_rata": () =>
    import("../../fixtures/tron_trace_hamas.json"),
  "80505904047bb62bcb555ae37dcf70c897661346d36a75c25e1abadcad2d0ec6|backward|pro_rata": () =>
    import("../../fixtures/tron_trace_sdny.json"),
  "0xd767154f10f230c65ed4e4d1816322867a182215ac2d24bc19be1a5a3ff052e3|forward|pro_rata": () =>
    import("../../fixtures/eth_trace_weth.json"),
  "0xd767154f10f230c65ed4e4d1816322867a182215ac2d24bc19be1a5a3ff052e3|forward|poison": () =>
    import("../../fixtures/eth_trace_weth_poison.json"),
  "0xf0de01649de748d61a853d5a7b3da06da6430e29759764b62341bd5f3f7c237b|forward|pro_rata": () =>
    import("../../fixtures/eth_trace_bridge.json"),
  "0xd5c58445dc6fbf48d3c767622a0e2c2cf3d9024665eabe7346376b693345ab4e|forward|pro_rata": () =>
    import("../../fixtures/op_trace_withdrawal.json"),
};

/** Real Tron transactions (ids look like Bitcoin ones: these are answered as Tron). */
const REAL_TRON_TXS = new Map<string, unknown>([
  [tronTxHamas.hash, tronTxHamas],
  [tronTxSdny.hash, tronTxSdny],
]);
const TRON_TXS = new Set([tronTxPayment.hash, ...REAL_TRON_TXS.keys()]);

const delay = (ms: number) => new Promise((r) => setTimeout(r, ms));

/** Recorded traces, marked as holding their facts so "Verify facts" can be shown in demo mode. */
function withEvidence(view: unknown): unknown {
  const v = view as { data?: Record<string, unknown> | null };
  return v.data ? { ...v, data: { ...v.data, evidence: "demo" } } : view;
}

/** Demo mode keeps a key only in memory, and never sends it anywhere. */
let mockAlchemyKey: string | null = null;
let mockInfuraKey: string | null = null;
let mockTronGridKey: string | null = null;
let mockTronscanKey: string | null = null;

function mockSettings() {
  return {
    alchemy_key_set: mockAlchemyKey !== null,
    alchemy_key_end: mockAlchemyKey?.slice(-4) ?? null,
    infura_key_set: mockInfuraKey !== null,
    infura_key_end: mockInfuraKey?.slice(-4) ?? null,
    trongrid_key_set: mockTronGridKey !== null,
    trongrid_key_end: mockTronGridKey?.slice(-4) ?? null,
    tronscan_key_set: mockTronscanKey !== null,
    tronscan_key_end: mockTronscanKey?.slice(-4) ?? null,
  };
}

/** A verification in demo mode: no network, so nothing is really checked. */
function mockVerification(req: { evidence?: string | null; case?: string | null }): Verification {
  return {
    chain: "bitcoin",
    sources: ["demo data (no network: nothing was checked)"],
    verified_at: Math.floor(Date.now() / 1000),
    trace_tip: null,
    transactions: { checked: 0, proved: 0, agreed: 0, mismatched: 0, unverified: 0 },
    spends: { checked: 0, proved: 0, agreed: 0, mismatched: 0, unverified: 0 },
    addresses: { checked: 0, proved: 0, agreed: 0, mismatched: 0, unverified: 0 },
    histories: { checked: 0, proved: 0, agreed: 0, mismatched: 0, unverified: 0 },
    findings: [],
    gaps: [
      `demo mode: the facts of this ${req.case ? "saved " : ""}trace were not checked (open ChainTrail itself to verify them)`,
    ],
  };
}

/** As the service's `key_from_paste` (ADR-0042): a pasted endpoint address of the provider's own
 * host gives its key. */
function mockKeyFromPaste(pasted: string, domain: string, marker: string): string {
  const t = String(pasted).trim();
  try {
    const u = new URL(t.replace(/^wss?:/i, "https:"));
    const host = u.hostname.toLowerCase();
    if (host !== domain && !host.endsWith(`.${domain}`)) return t;
    const parts = u.pathname.split("/");
    const at = parts.indexOf(marker);
    return at >= 0 && parts[at + 1] ? parts[at + 1]! : t;
  } catch {
    return t;
  }
}

export async function mockCall<K extends keyof Commands>(
  name: K,
  req: Commands[K][0],
): Promise<unknown> {
  await delay(name === "btc_trace" || name === "account_trace" ? 600 : 120);
  if (String(name).startsWith("case_")) {
    const { mockCaseCall } = await import("./mockCases");
    return mockCaseCall(name, req);
  }
  // `&nokey=1`: Ethereum and the rollups answer as the app does before an Alchemy key is saved,
  // to try the key setup in place (ADR-0042).
  if (
    new URLSearchParams(window.location.search).has("nokey") &&
    mockAlchemyKey === null &&
    String(name).startsWith("account_") &&
    (req as { chain?: string }).chain !== "tron"
  ) {
    throw {
      kind: "key_required",
      message:
        "Ethereum, Arbitrum, OP Mainnet and Base data come from Alchemy and need your free Alchemy API key: add it in Settings.",
    };
  }
  switch (name) {
    case "status":
      return status;
    case "resolve": {
      const q = String((req as { query: string }).query).trim();
      if (/^0x[0-9a-fA-F]{64}$/i.test(q)) return { kind: "transaction", txid: q.toLowerCase(), chain: "ethereum" };
      if (/^[0-9a-fA-F]{64}$/.test(q))
        return { kind: "transaction", txid: q.toLowerCase(), chain: TRON_TXS.has(q.toLowerCase()) ? "tron" : "bitcoin" };
      if (/^0x[0-9a-fA-F]{40}$/i.test(q)) return { kind: "address", chain: "ethereum", address: q.toLowerCase(), supported: true };
      if (/^T[1-9A-HJ-NP-Za-km-z]{33}$/.test(q)) return { kind: "address", chain: "tron", address: q, supported: true };
      if (q.length > 25) return { ...resolveAddress, address: q };
      throw { kind: "invalid_input", message: "Not a transaction id or a supported address." };
    }
    case "account_tx": {
      const r = req as { chain: string; hash: string };
      if (r.chain === "tron") return REAL_TRON_TXS.get(r.hash.trim().toLowerCase()) ?? tronTxPayment;
      const h = r.hash.toLowerCase();
      if (h === ethTxExchange10.hash) return ethTxExchange10;
      if (h === ethTxWeth.hash) return ethTxWeth;
      return h === ethTxSwap.hash ? ethTxSwap : h === ethTxFailed.hash ? ethTxFailed : ethTxPayment;
    }
    case "account_address": {
      const r = req as { chain: string; address: string; cursor?: string | null };
      if (r.address.toLowerCase() === ethAddressDp171.address) return ethAddressDp171;
      if (r.address.toLowerCase() === ethAddressWeth.address) return ethAddressWeth;
      if (r.address === tronAddressTp36.address) return tronAddressTp36;
      if (r.chain === "tron") return tronAddress;
      return r.cursor ? ethAddressPage2 : ethAddress;
    }
    case "account_trace": {
      // Loaded only when asked for.
      const r = req as { chain: string; hash: string; direction: string; rule?: string | null };
      const key = `${r.hash.trim().toLowerCase()}|${r.direction}|${r.rule ?? "pro_rata"}`;
      // Only the recorded traces themselves, never an inherited property of the object.
      const real = Object.hasOwn(REAL_TRACES, key) ? REAL_TRACES[key] : undefined;
      if (real) return withEvidence((await real()).default);
      const back = r.direction === "backward";
      const file =
        r.chain === "tron"
          ? back
            ? import("../../fixtures/synthetic-tron_trace_backward.json")
            : import("../../fixtures/synthetic-tron_trace_forward.json")
          : back
            ? import("../../fixtures/synthetic-eth_trace_backward.json")
            : r.rule === "poison"
              ? import("../../fixtures/synthetic-eth_trace_forward_poison.json")
              : import("../../fixtures/synthetic-eth_trace_forward.json");
      return withEvidence((await file).default);
    }
    case "btc_address":
      return address;
    case "btc_tx":
      return (req as { txid: string }).txid.startsWith("272e8b2d") ? txCoinjoin : txPayment;
    case "btc_trace": {
      // Larger recorded traces, loaded only when asked for (demos and browser tests).
      const r = req as { txid: string; direction: string };
      const big: Record<string, () => Promise<{ default: unknown }>> = {
        f4184fc5: () => import("../../fixtures/btc_trace_large.json"),
        "3f036ff8": () => import("../../fixtures/btc_trace_fanin.json"),
        a82d6098: () => import("../../fixtures/btc_trace_chain.json"),
        "628fb3f0": () => import("../../fixtures/btc_trace_alloutputs.json"),
      };
      const load = big[r.txid.slice(0, 8)];
      if (load) return withEvidence((await load()).default);
      return withEvidence(r.direction === "backward" ? traceBackward : traceForward);
    }
    case "verify_trace": {
      await delay(500);
      const q = req as { evidence?: string | null; case?: string | null; trace?: string | null };
      const v = mockVerification(q);
      if (q.case && q.trace) (await import("./mockCases")).mockLogVerification(q.case, q.trace, v);
      return v;
    }
    case "settings_get":
      return mockSettings();
    case "settings_set_infura_key": {
      const key = mockKeyFromPaste((req as { key: string }).key, "infura.io", "v3");
      if (key && !/^[0-9A-Fa-f]{32}$/.test(key))
        throw {
          kind: "invalid_input",
          message: "That does not look like an Infura API key (32 letters a-f and digits).",
        };
      mockInfuraKey = key || null;
      return {
        ...mockSettings(),
        ...(mockInfuraKey ? { infura_check: "Demo mode: the key was kept in this page only and not tried." } : {}),
      };
    }
    case "settings_set_alchemy_key": {
      const key = mockKeyFromPaste((req as { key: string }).key, "alchemy.com", "v2");
      if (key && !/^[0-9A-Za-z_-]{20,64}$/.test(key))
        throw {
          kind: "invalid_input",
          message: "That does not look like an Alchemy API key (20 to 64 letters, digits, - or _).",
        };
      mockAlchemyKey = key || null;
      return {
        ...mockSettings(),
        ...(mockAlchemyKey ? { alchemy_check: "Demo mode: the key was kept in this page only and not tried." } : {}),
      };
    }
    case "settings_set_trongrid_key":
    case "settings_set_tronscan_key": {
      const grid = name === "settings_set_trongrid_key";
      const label = grid ? "TronGrid" : "Tronscan";
      const key = String((req as { key: string }).key).trim();
      if (key && !/^[0-9A-Za-z_-]{20,64}$/.test(key))
        throw {
          kind: "invalid_input",
          message: `That does not look like a ${label} API key (20 to 64 letters, digits, - or _).`,
        };
      if (grid) mockTronGridKey = key || null;
      else mockTronscanKey = key || null;
      const note = key ? "Demo mode: the key was kept in this page only and not tried." : undefined;
      return {
        ...mockSettings(),
        ...(note ? (grid ? { trongrid_check: note } : { tronscan_check: note }) : {}),
      };
    }
    case "label_lookup":
      return labelLookup;
    case "label_packs":
      return labelPacks;
    case "label_add":
      return labelLookup;
    case "update_ofac":
      return {
        as_of: "2026-11-23",
        addresses: 1027,
        entries: 113,
        unsupported: {},
        reassigned: [],
        invalid: [],
        path: "(mock)",
      };
  }
  throw { kind: "not_found", message: `unknown command ${String(name)}` };
}
