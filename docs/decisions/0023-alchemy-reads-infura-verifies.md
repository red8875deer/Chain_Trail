# 0023: Ethereum from Alchemy; Infura verifies; Etherscan removed

**Status:** Proposed (2026-12-08); Accepted once the live accuracy gate passes (build plan
`docs/plans/alchemy-switch.md`, Phase 6). Replaces ADR-0018 (Ethereum from Etherscan only) and
makes ADR-0022 (living with Etherscan's terms) moot; changes ADR-0019 (Alchemy moves from
second source to reader), ADR-0021 (where WETH wraps are read from) and the key notes of
ADR-0016/0017/0020.

## Context
Etherscan's API terms (ADR-0022) limit a free key to personal and research use, forbid
archiving or redistributing its answers and require attribution everywhere; the cache, case
files and public test fixtures sat uneasily with them. A trial (DATA_SOURCES.md, "Trial:
Ethereum from Alchemy alone", 2026-12-07) showed Alchemy's free plan gives everything a trace
reads: its Transfers API lists every successful sent transaction and the same internal
transfers as Etherscan on ten addresses (2016 to 2023); only failed sent transactions are
missing, and the nonce finds exactly those. Alchemy's terms say nothing against keeping or
publishing the chain data returned. Its free plan limits `eth_getLogs` to 10 blocks a
request, so nothing may depend on log searches.

"Verify facts" then needs a second source that is not Alchemy. Infura's free plan (Phase 0,
2026-12-08, DATA_SOURCES.md "Ethereum: mainnet.infura.io") is a full archive node with 3
million credits a day; it has no trace methods and limits `eth_getLogs` to 10,000 blocks a
request; its terms (MetaMask Terms of Use) allow each user's own key and say nothing against
keeping chain data. The owner decided (2026-12-08) to read Ethereum from Alchemy, verify it
against Infura, and remove Etherscan entirely.

## Decision
1. **Every Ethereum read comes from Alchemy** with the user's free key
   (`ct_providers::Alchemy`, `https://eth-mainnet.g.alchemy.com/v2`). Without a key Ethereum
   fails with `KeyRequired`, as today. The key is sent only to Alchemy's host, in an
   `Authorization: Bearer` header by the shared HTTP client (as the Tron keys, ADR-0020), never
   in a URL, and is removed from every error. Settings: "Alchemy key (needed for Ethereum)";
   CLI: `CT_ALCHEMY_KEY`.
   - Transactions: the node's transaction, receipt and block; native value only if it
     succeeded; ERC-20 `Transfer` logs; WETH `Deposit`/`Withdrawal` as moves from/to the WETH
     contract (ADR-0021, same indices); internal transfers from the Transfers API for that
     block, kept for the hash; fee = gas used × effective gas price (+ blob gas). Before
     Byzantium (no `status`) success is unknown and never guessed.
   - Histories: the Transfers API from and to the address, merged in chain order; fees of sent
     transactions from receipts; **completeness by the nonce**: every sent nonce in the window
     is listed or found from the node (failed transactions, fee only); if one cannot be found,
     an error naming the count, never a short history. Cursors are block numbers (page keys
     live 10 minutes). Lists above 100,000 rows are an error, never short.
   - WETH histories: the address's ether moves to and from the WETH contract (value above
     zero), each confirmed from its receipt's `Deposit`/`Withdrawal` log, plus WETH `erc20`
     rows. No `eth_getLogs` range searches.
   - Contract names: Etherscan's verified-source names are gone; token metadata
     (`alchemy_getTokenMetadata`) and the label packs name contracts.
2. **Infura is Ethereum's second source** (`ct_verify::account::eth::EthRpc::infura`,
   `https://mainnet.infura.io/v3/<key>`, the user's free key, the path being the only way
   Infura takes it; removed from every error). Settings: "Infura key (needed to verify
   Ethereum facts)"; CLI: `CT_INFURA_KEY`. `ct-verify` keeps its own request and parsing code;
   Alchemy is never used to check a fact it gave. ethereum-rpc.publicnode.com stays the
   keyless fallback for recent facts only.
3. **What Infura checks, and how** (the owner's answers, 2026-12-08):
   - Each transaction: block, time, position, sender, success, fee, value, `Transfer` and WETH
     logs from its own transaction, receipt and block.
   - Internal transfers (Infura has no traces): **balance check**. For an address in a block,
     Infura's balance after minus before must equal the moves Alchemy lists for it in that
     block minus its fees. Equal: checked. Otherwise a stated gap, never "passed" and never
     "wrong" on that alone.
   - Whole native histories: sent count by Infura's nonce at the window's ends, and **balance
     at the end minus at the start = listed in − listed out − fees**. A mismatch (staking
     withdrawals, mining rewards and the like are in no list) is a stated gap.
   - Token histories: completeness only **within the trace's block window**, from Infura
     `eth_getLogs` in windows of at most 10,000 blocks; outside it nothing is claimed.
   - Anything Infura cannot check is reported as a gap, never as passed.
4. **Etherscan is removed**: its provider, verifier, fixtures, key setting, CLI variable,
   attribution and terms text. ADR-0022's decisions lapse with it (no Etherscan data is read,
   kept or shown); its fixtures stay only in git history unless the owner decides to rewrite it.
5. **Ethereum data goes back to the disk cache** (Alchemy's terms allow it); cache migration 5
   stays as history.

## Consequences
- Two free keys for Ethereum: Alchemy to trace, Infura to verify. Free-plan budgets: Alchemy
  30M compute units a month (a list page 120, a node call 20), Infura 3M credits a day (a node
  call 80, `eth_getLogs` 255); the client paces requests under both rate limits.
- Failed sent transactions cost a nonce search each (160–420 compute units).
- Internal transfers and incoming native transfers are checked by balance arithmetic, which
  can only confirm; when other activity in a block or window explains a difference, the result
  is a stated gap, so some traces will show gaps where Etherscan + Alchemy showed agreement.
- Golden cases are re-recorded from Alchemy and must keep the same leads, amounts and
  accounting.
- No attribution line for Ethereum data (neither Alchemy's nor Infura's terms ask for one).
