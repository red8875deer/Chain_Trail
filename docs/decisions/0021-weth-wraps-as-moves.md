# 0021: WETH wrapping and unwrapping read as moves to and from the WETH contract

**Status:** Accepted (2026-12-07). Changed by ADR-0023 (2026-12-08): WETH histories come from the
address's ether moves to and from the contract, confirmed by receipts, not from event-log searches.

## Context
Wrapping ether into WETH (WETH9, `0xc02aaa39b223fe8d0a0e5c4f27ead9083c756cc2`) emits a
`Deposit(dst, wad)` event and unwrapping a `Withdrawal(src, wad)` event, never a `Transfer`.
Etherscan's token lists (`tokentx`) and the `Transfer` logs therefore leave them out
(ADR-0018, Consequences), and so did the trace's WETH histories and transactions: a WETH
balance replay missed every wrap and unwrap (an address that only wrapped and unwrapped
seemed to spend WETH it never received), and an unwrap was not followed back into ether.
Other indexers list them as mints and burns (from and to the zero address), which the trace
reads as "destroyed".

## Decision
1. **A wrap is WETH from the WETH contract, an unwrap is WETH to it**: `Deposit(dst, wad)` is
   `wad` WETH from the contract to `dst`, `Withdrawal(src, wad)` is `wad` WETH from `src` to
   the contract. The ether moves the other way (a native or internal transfer), so the existing
   swap rule (TRACING.md §4.3: funds sent to a contract that pays the sender another asset in
   the same transaction) follows ether into WETH and WETH back into ether. Only the canonical
   WETH9 contract's events count (other contracts emit events of the same signatures).
2. **WETH histories come from the contract's event logs** (Etherscan `module=logs&action=getLogs`:
   `Transfer` from the address, `Transfer` to it, `Deposit` to it, `Withdrawal` from it), read
   in windows like the other lists (ADR-0017: 1,000 rows, a short answer confirmed as the end).
   Log rows carry the transaction's position and the log index, so the history numbers each
   move as the transaction reader does. The asset is named as Etherscan's token lists name it
   (`WETH`, 18 decimals). Transactions read the same events from their receipt.
3. **"Verify facts" reads them the same way** from its own sources' receipts (Alchemy, the
   public node), as required moves: a WETH history the trace read must hold every wrap and
   unwrap of the transactions it read. A recording that lists a wrap or unwrap as a mint or
   burn (Blockscout, before ADR-0018) still agrees with the contract's move. Alchemy's
   Transfers API lists no wraps (checked 2026-12-07), so a history check against it cannot
   find a missing wrap in a transaction the trace never read.
4. **The cache drops what lacks them** (`ct-store` migration 4): cached Ethereum WETH history
   pages, and cached Ethereum transactions that involve the WETH contract.

## Consequences
- WETH balance replays are complete; ether followed into WETH and back is a swap (Medium, an
  allocation), never "destroyed".
- Checked live (2026-12-07): WETH received by a small account, traced forward through its
  unwrap into ether, verified against Alchemy: 82 transactions, 6 addresses, 4 histories
  agreed, none wrong.
- A WETH history costs four lists (each with its end confirmed) instead of one.
- Recent activity on the address page still comes from the token lists and shows no wraps.
