# 0019: Alchemy replaces Blockscout as Ethereum's second source

**Status:** Accepted (2026-12-07). Replaces decision 4 of ADR-0018. Changed by ADR-0023
(2026-12-08): Alchemy becomes the reader and Infura the second source.

## Context
ADR-0018 kept eth.blockscout.com as the second index "Verify facts" checks Etherscan-read
Ethereum facts against. In use it held everything back: it computes internal transfers on
demand (28–42 s for each 2019 transaction, 50 s for some), its Etherscan-compatible lists
allow about 10 requests per 15 minutes, and it is known to be wrong on some facts (missing
logs, wrong gas used, unprocessed blocks; DATA_SOURCES.md), so its contradictions could only
ever leave a fact "not verified" and the Exchange 10 golden case could not pass. The owner
decided (2026-12-07) to remove Blockscout completely and use a source that needs a free key,
added in Settings like Etherscan's.

## Decision
1. **Alchemy is Ethereum's second source** (`ct_verify::account::eth::EthRpc::alchemy`,
   `https://eth-mainnet.g.alchemy.com/v2/<key>`, the user's free key; another operator and
   index than Etherscan's). Its free plan is a full archive node: transactions are checked
   from the node's own transaction, receipt and block (parsed as for the public node:
   success, fee with blob gas, position, `Transfer` logs) for the whole history; internal
   transfers, whole address histories and activity counts from its Transfers API
   (`alchemy_getAssetTransfers`: external, internal and ERC-20 transfers; internal ones
   without zero values and delegatecalls, as the trace's reader lists them). Histories are
   transfers only (fees are checked per transaction, from receipts). Counts: transactions sent
   are the nonce at the trace's tip block (none for a contract), received ones the distinct
   top-level transfers to the address up to that block; token transfers counted from the
   ERC-20 lists, stopping once the band's threshold is reached.
2. **A second key in Settings**, "Alchemy key (needed to verify Ethereum facts)", kept like
   the Etherscan key (`settings.json`, tried once before it is kept, never sent to the UI,
   reports, exports or logs; `CT_ALCHEMY_KEY` in the CLI). Without it "Verify facts" says so
   and checks only what the public node can (about a week of receipts); traces still run.
3. **Its contradiction counts** like any other second source's: a contradiction no other
   source agrees with is **wrong** (ADR-0015's rule; `FactSource::may_be_wrong` is gone).
   A receipt without `status` (before Byzantium) leaves success **unavailable**, never
   guessed.
4. **Blockscout is removed**: the verifier's Blockscout source, the trace's former reader
   (`ct_providers::Blockscout`) and their fixtures, its host limits, and the golden cases'
   `known_second_source_defect` entries. Recordings made before ADR-0018 keep
   `eth.blockscout.com` as the source of what they read (data, left as it is); they are
   checked against Alchemy, Etherscan and the public node.

## Consequences
- Ethereum verification no longer waits on on-demand computation; requests are paced at
  400 ms (Alchemy's free plan: 300 compute units a second, 120 a Transfers API call), and
  transactions are checked four at a time.
- Facts older than the public node's week are now confirmed or contradicted by an archive
  source: the four Exchange 10 USDT transfers Blockscout lacked are verified.
- Ethereum verification needs a second free account. Alchemy's terms allow use for one's
  own purposes, forbid resale and sharing one account's access across others; no attribution
  is required (DATA_SOURCES.md).
- Alchemy and Etherscan are both commercial indexes; they are independent operators, and a
  transaction's facts are also checked against the node's receipt Alchemy serves.
