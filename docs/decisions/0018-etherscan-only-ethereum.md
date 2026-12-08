# 0018: Ethereum from Etherscan only, with the user's free key

**Status:** Replaced by ADR-0023 (2026-12-08: Alchemy reads, Infura verifies, Etherscan removed). Accepted (2026-12-05); decision 4 replaced by ADR-0019 (Alchemy, Blockscout
removed). Replaces decisions 1 to 3 of ADR-0017 and the parts of its
decision 5 about which source checks what; ADR-0017's decision 4 (lists read whole or not at
all) stays.

## Context
ADR-0017 moved Ethereum address histories to Etherscan while a key is saved; transactions,
address facts and balances stayed with eth.blockscout.com, and traces without a key read
everything from Blockscout. Live checks found three silent defects in Blockscout's data
(DATA_SOURCES.md, "Found by these checks"): missing logs (some 2020 blocks), wrong gas used
and so wrong fees, and unprocessed internal transfers (blocks before 4,000,000, and block
23,397,594 of September 2025). A keyless trace, or a keyed trace's seed transaction, could
still inherit them. The owner decided (2026-12-05) that Ethereum traces use Etherscan only,
with a key required.

## Decision
1. **Every Ethereum read of the app comes from Etherscan** (API V2, the user's free key;
   `ct_providers::Etherscan`): histories as in ADR-0017; transactions from the node through
   the `proxy` module (transaction, receipt: status, gas used, effective gas price plus blob
   fee, `Transfer` logs; the block's hash and time) and `txlistinternal&txhash=`; the success
   of a pre-Byzantium transaction (no receipt status) from `getstatus`, asked only once the
   node has the transaction (it answers "no error" for any hash); token symbol and decimals
   as Etherscan's `tokentx` shows that transfer, so a transaction's asset equals the
   history's (the contract's `decimals()`/`symbol()` only if the list lacks it); the contract
   flag from `eth_getCode` (an EIP-7702 delegation is not a contract), the verified name from
   `getsourcecode`, the balance from `balance`; activity counts from `txlist` and `tokentx`
   (exact below 1,000, else the busy-wallet band's floor, 1,000 or 10,000, found by asking for
   that row alone); token balances from `tokenbalance` for each token the address moved
   (`addresstokenbalance` is a paid endpoint; at most 5,000 token transfers read and 50
   tokens asked, else an error); recent activity from the three lists read newest first.
2. **Without a key, Ethereum stops with a clear message**: every call fails with
   `ProviderError::KeyRequired` ("add your free Etherscan key in Settings"), shown by the UI
   with a link to Settings (`ErrorKind::KeyRequired`, HTTP 428 in `serve`), and the CLI refuses
   before reading anything (set `CT_ETHERSCAN_KEY` or add the key in the app). Nothing falls
   back to Blockscout. Bitcoin and Tron are unchanged.
3. **The cache keeps facts apart by source**: transactions, address facts and first pages of
   recent activity are stored under the chain and the answering source, like first history
   pages (ADR-0017), so nothing Blockscout gave is served to an Etherscan-only trace.
4. **Blockscout stays only as "Verify facts"' second index.** A recording keeps the source of
   its transactions and address facts (`tx_source`) as well as its histories'; neither is
   checked against the source it came from. For Etherscan-read recordings the sources are
   eth.blockscout.com (REST v2 for transactions, contract flags and counts, read with
   ct-verify's own code; its Etherscan-compatible lists for histories) and the public node
   (receipts for about a week; `eth_getCode` for any address). Because Blockscout is known to
   be wrong on some facts, a contradiction from it alone leaves a fact **not verified**, never
   "wrong" (`FactSource::may_be_wrong`); it claims to see no internal transfers in blocks it
   has not processed; WETH deposits and withdrawals, which it lists as mints and burns, are
   optional moves. Its counts: exact when its tab counter says 50 or fewer, else counted row
   by row from the trace's tip block up to 1,000, else row `n` alone from its
   Etherscan-compatible list (the 10,000 band), else its counters' lower bound (now, not at
   the tip), else not verified. The golden cases document the transfers Blockscout lacks
   (`[[known_second_source_defect]]`); the live gate fails if one disappears or another appears. Recordings without `tx_source` (before this decision) read
   their transactions from Blockscout and are checked against Etherscan (with a key) and the
   node as before.

## Consequences
- Ethereum traces no longer inherit Blockscout's missing logs, wrong fees or unprocessed
  internal transfers anywhere. Ethereum needs a free Etherscan account; the app says so in
  Settings and wherever an Ethereum read is refused.
- Facts Blockscout gets wrong cannot be confirmed by a free independent source once they
  are older than the public node's week: they are reported as not verified (for example the
  Exchange 10 transfers whose logs Blockscout lacks), so the verdict does not pass for such
  traces. A free archive node or a second free-key source would close this (ROADMAP).
- Etherscan's token lists, and so its histories and transactions, leave out WETH deposits and
  withdrawals (no `Transfer` event); a WETH history's balance replay does not see wrapping and
  unwrapping (ROADMAP item). Done in ADR-0021: they are read as moves to and from the WETH
  contract.
- Etherscan's internal rows carry a `transactionIndex` that is not the transaction's position
  (15 for one at position 148): positions come from `txlist` or the node, as before.
- A trace uses more Etherscan calls than with ADR-0017 (about 5 a transaction, 5 to 9 an
  address checked); a 20-address trace stays well under the free 100,000 a day.
- Golden recordings of Ethereum cases are recorded with a key and keep `tx_source`.
