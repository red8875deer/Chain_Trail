# 0017: Ethereum histories from Etherscan when a key is saved

**Status:** Accepted (2026-12-05); decisions 1 to 3 and the source choices of decision 5
replaced by [ADR-0018](0018-etherscan-only-ethereum.md) (Ethereum from Etherscan only, key
required). Decision 4 stays.

## Context
The trace reads Ethereum address histories from eth.blockscout.com (ADR-0012), the only free
keyless source that lists them. The whole-history check of "Verify facts" (ADR-0015/0016),
run against Etherscan with the user's free key, found two silent defects in Blockscout's data
(DATA_SOURCES.md, "Found by these checks"):

- **Missing logs.** For some 2020 transactions Blockscout returns no logs and no token
  transfers, while the node's receipt holds successful `Transfer` events (four USDT transfers
  in the Exchange 10 golden case; whole blocks affected). A history read from it lacks them,
  so its balance replay starts short.
- **Wrong gas used, so wrong fees.** For 8 of the 26 transactions a small test account sent
  (2021), Blockscout's gas used differs from the receipt's (30,174 against 51,854 for one),
  so the fees in a native history, and the ether balance replayed from them, are wrong.
  Transactions with impossible gas used (below 21,000) were already refused; these are not.

Etherscan's account lists (`txlist`, `txlistinternal`, `tokentx`) matched the node's receipts
on every one of these. The user decided (2026-12-05) to read histories from Etherscan whenever
a key is saved.

## Decision
1. **While a key is saved, Ethereum histories come from Etherscan** (`ct_providers::Etherscan`,
   wrapped with Blockscout in `EthereumAccount`). Transactions, address facts (contract or
   not, activity counts) and token balances stay with Blockscout; the activity counts are
   compared as bands with Etherscan's by "Verify facts". Without a key nothing changes.
2. **No silent switch.** A history Etherscan starts is read to its end from Etherscan: if
   Etherscan fails, the trace's history read fails (as any source failure does) and is never
   finished or replaced from Blockscout. A history Blockscout started (before the key was
   saved) finishes on Blockscout. Page cursors name their source (`es1:`, `bs1:`).
3. **The key applies at once**: the source reads it for every request; saving or removing it
   in Settings changes where the next history starts. The local cache keeps first pages apart
   by the source that starts histories (`AccountProvider::history_source`), so a saved key is
   never hidden behind Blockscout's cached pages, nor removed keys behind Etherscan's.
4. **Etherscan's lists are read whole or not at all.** It cuts a list at 1,000 rows without
   saying so; lists are read in windows of 1,000 rows that end at a block boundary, a shorter
   answer is confirmed to be the end (the next row alone must not exist), a cut answer is an
   error and a block of 1,000 rows or more cannot be listed (an error, never a short history).
   Token rows have no log index: transfers are numbered within their transaction in the list's
   order (the engine already matches sightings by transaction, counterparty and amount).
   Internal rows have no position in the block: it comes from the same transaction's `txlist`
   row, else from the node.
5. **Verification stays independent.** A recording keeps the source its histories were read
   from; "Verify facts" checks a history against other sources only. For Etherscan-read
   histories the second index is Blockscout's Etherscan-compatible API, transfers only (its
   fees are the ones found wrong): a transfer Blockscout lacks goes unchecked there, never
   reported. Blockscout has not processed the internal transfers of 2015-2017 blocks, nor of
   single later blocks (block 23,397,594, September 2025, still unprocessed in December 2026),
   so a native history reaching one cannot be listed by it, and is reported as not checked. Any history no other source can list is a gap in the result, even when other
   histories were checked.

## Consequences
- With a key, Ethereum traces no longer inherit Blockscout's missing logs and wrong fees in
  histories. Without one they still do; "Verify facts" without a key cannot list histories
  and says so, and Settings explains what a key adds.
- Traces with a key use Etherscan's free daily allowance (100,000 calls): a 20-address trace
  takes a few hundred calls; pacing stays under 3 calls a second.
- A seed transaction is still read from Blockscout: one whose logs Blockscout lacks cannot be
  traced (its transfer is not found, an error, not a wrong result), and "Verify facts" checks
  every transaction against the node's receipt.
- Golden recordings of Ethereum cases are recorded with a key (their histories from
  Etherscan), and keep the chain tip and the history source.
