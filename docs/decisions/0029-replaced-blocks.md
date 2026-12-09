# 0029: Rows Alchemy keeps from replaced blocks are settled from the chain where they contradict

**Status:** Accepted (2026-12-09; the owner chose this over reading every block's header).

## Context
A live check of ADR-0028 (a forward trace into the Linea bridge, verified on Infura) found one
transaction "wrong": its time was 12 seconds earlier than its block's. The cause is in
Alchemy's Transfers API (`alchemy_getAssetTransfers`), which the reader uses for every history
(ADR-0023). Block 26,022,196 was first a block of the 00:05:23 slot; the network replaced it
with a block of the 00:05:35 slot. Transaction `0xb508ead…` was in both. The API still holds
rows from the replaced block:
- its WETH transfer twice: log 831 (in the receipt, at 00:05:35) and log 1526 (which the
  receipt does not have, at 00:05:23), so a WETH history counts 2.64 WETH twice;
- the transaction's own row only once (rows are told apart by `uniqueId`, `hash:external`),
  with the replaced block's time.

"Verify facts" finds both (the block's time from Infura; a token history's moves by
`eth_getLogs` or balances), but the reader should not take them in. Reading every block's header
would find every such copy, at about twice the compute units for ether histories and more than
ten times for token histories (which read no receipts). The owner chose the cheaper rule
(2026-12-09).

## Decision
1. **A block is read only where Alchemy's rows contradict**: two times in one block, two blocks
   or times for one transaction, or a receipt already read that is in another block or whose
   logs carry another time (Alchemy's receipt logs carry `blockTimestamp`; ether histories read
   every receipt anyway). Pages without a contradiction cost nothing more.
2. **The block's header settles it** (`eth_getBlockByNumber`: its time and the transactions it
   holds; `ct_providers::alchemy::replaced`). In a block read:
   - a row with the block's time stays;
   - a copy of a transaction's own row stays, with the block's time (its ether value is signed
     into the transaction, whatever block held it);
   - a copy of a token transfer stays only if the transaction's receipt has that log (same
     token, sender, recipient and amount), with the block's time; otherwise it is dropped, and
     every token transfer of the address that the receipt records must then be listed, or the
     page is an error;
   - a copy of an internal transfer makes the page an error: what calls moved depends on the
     block's state, and internal transfers are in no receipt (no trace API on the free plan);
   - a row of a transaction the block does not hold makes the page an error: where the
     transaction went is not listed.
   Errors say why; a history is never padded or short.
3. **Everywhere rows are read**: token, WETH and ether histories and recent activity; a
   transaction's internal transfers (a row with another time than its block's is an error).
   Cache migration 10 drops histories, recent activity and transactions read from Alchemy, so
   they are read again under this rule.

## Consequences
- The WETH transfer above is listed once, at its block's time; the transaction's own row has the
  block's time (`copies_from_a_replaced_block_are_settled_from_the_chain`, on recorded answers).
- Not found by the reader: a lone copy that contradicts nothing (a row whose transaction has no
  other row in the page and no logs in a receipt read, or a token copy alone in its block);
  first- and last-activity times (one row each). "Verify facts" checks every transaction's time
  against Infura's block, and token histories by logs or balances, so such a copy is reported
  as wrong, never passed as a fact.
- "Verify facts"' own Alchemy check (traces read before ADR-0023) does not settle copies: one
  there makes a difference that is reported, never hides one.
