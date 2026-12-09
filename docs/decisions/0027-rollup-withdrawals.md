# 0027: Withdrawals from Arbitrum One, OP Mainnet and Base followed to their finalization on Ethereum, by what the portal or outbox knows them by

**Status:** Accepted (2026-12-09).

## Context
ADR-0025 and ADR-0026 follow funds from Ethereum into the rollups. Funds also leave the
rollups for Ethereum, and a trace on a rollup stopped at the rollup's bridge without saying
where they went. A withdrawal is recorded on the rollup when it starts and paid on Ethereum
when someone finalizes it there, days later (OP Stack: proven, then 7 days; Arbitrum: about 7
days), in a transaction anyone can send; some are never finalized. The finalizing transaction
cannot be derived from the rollup's records the way a deposit's arrival is (ADR-0026 point 8),
and amount and time are not evidence. What can be derived is what Ethereum's contracts know
the withdrawal by:

- OP Stack: the rollup's `L2ToL1MessagePasser` (`0x4200…0016`) emits `MessagePassed(nonce,
  sender, target, value, gasLimit, data, withdrawalHash)`; the portal on Ethereum marks
  `finalizedWithdrawals(withdrawalHash)` true and emits `WithdrawalFinalized(withdrawalHash,
  success)` in the finalizing transaction.
- Arbitrum: ArbSys (`0x…64`) emits `L2ToL1Tx(caller, destination, hash, position, …, callvalue,
  data)`; the outbox on Ethereum marks `isSpent(position)` true and emits
  `OutBoxTransactionExecuted(to, l2Sender, 0, position)`.

Both flags turn true in the finalizing block and never turn back. Alchemy's free plan answers
historic `eth_call` at any block but `eth_getLogs` over at most 10 blocks, so the log cannot be
searched for directly; it can be read once its block is known. Checked on 2026-12-08 on real
withdrawals of all three rollups (23–25 calls each).

## Decision
1. **Records on the rollup** (`ct_providers::withdrawals`, read by the rollups' transaction
   reader into `AccountTx::bridge_deposits`, as `BridgeDeposit`s with a `WithdrawalRef`):
   - OP Stack through the standard bridge: the messenger's `MessagePassed` whose message is
     `relayMessage(…, sender = the L2 standard bridge, target = Ethereum's standard bridge of
     that chain, value, …, finalizeBridgeETH(from, to, amount, …))` with value = amount, paired
     with the bridge's own `ETHBridgeInitiated(from, to, amount)` before it (the record:
     contract `0x4200…0010`, relay `0x4200…0016`). The `WithdrawalRef` holds the portal, the
     withdrawal hash and the message's hash (keccak256 of the message), under which Ethereum's
     messenger relays it.
   - OP Stack straight at the message passer (`initiateWithdrawal`, or ether sent to it): a
     `MessagePassed` carrying ether from any sender but the messenger, to its target.
   - Arbitrum One: `L2ToL1Tx` carrying call value, to its destination, known by its position.
   - The withdrawal hash is **recomputed** from the event's fields
     (`keccak256(abi.encode(nonce, sender, target, value, gasLimit, data))`) and the event is
     ignored unless it matches. Which contracts are the bridge is decided by their labels, as
     for deposits: the rollup-side contracts are labelled from the protocols' own lists
     (`op-stack-l2-bridges`, the `arbitrum` entries of `arbitrum-bridge`), and the trace
     engine matches a transfer to a record exactly as ADR-0025 does (no alias on the way out).
   - Ether only. Token withdrawals burn the token from the sender, so the funds do not reach
     a bridge the trace stops at; other messages carrying ether through the messenger are not
     read. Both are said as "no record this app reads".
2. **Finalization on Ethereum** (`Alchemy::finalization`, `alchemy/finalizations.rs`): the
   flag is read at the tip; false is "not finalized on Ethereum as of block N" (not known,
   with the protocol's wait). True: the first block where it is true is found by bisecting
   historic calls (`0x`, before the contract existed, counts as false), then that one block's
   event of the portal or outbox for this withdrawal names the transaction. Exactly one such
   event, or the read fails. What it paid, from that transaction's receipt:
   - OP Stack through the bridge: between the portal's previous `WithdrawalFinalized` in the
     transaction and this one, Ethereum's messenger's `RelayedMessage(message hash)` and
     Ethereum's standard bridge's `ETHBridgeFinalized(from, to, amount)`; `FailedRelayedMessage`
     instead is "not delivered" (the ether waits in the messenger until the message is
     replayed).
   - OP Stack straight: `WithdrawalFinalized(…, success)`; success false is "not delivered"
     (the ether stays in the portal; a failed withdrawal is not replayed).
   - Arbitrum: after the outbox's event and before its next, the bridge's
     `BridgeCallTriggered(outbox, destination, value)` (the outbox reverts the whole execution
     when the call fails).
   The arrival (`BridgeArrival`, chain Ethereum) names the paying event and the withdrawal it
   finalizes. The portals, messengers, bridges and the outbox are protocol constants from the
   chains' deployment records (superchain registry, Arbitrum's address list).
3. **Traces.** `read_arrivals` runs after rollup traces too (`arrival_chains`: Ethereum for
   the rollups); the CLI and app read Ethereum with the same Alchemy key, live, not cached.
   The lead stays an endpoint of the rollup trace; following the funds is a new forward trace
   on Ethereum from the finalizing transaction to the recipient ("Continue on Ethereum").
4. **Verification.** The verifier decodes the rollup's receipt again with its own code
   (`ct-verify` `eth/withdrawals.rs`, hash recomputed) and compares the records, `WithdrawalRef`
   included, with the trace's, on Infura's node for the rollup. Each arrival on Ethereum must
   name a withdrawal the trace read; its own reading of Infura's Ethereum receipt must find
   the portal or outbox finalizing it and the same event paying the recorded recipient and
   amount; block, time and success are checked as for any arrival.
5. **Cache.** Rollup transactions cached before this lack their withdrawal records: dropped
   (store migration 8).

## Consequences
- A trace on a rollup that reaches its canonical bridge says who receives on Ethereum (a fact
  of the rollup), whether and where it was finalized (a fact of Ethereum), and continues there.
- About 25 extra calls per withdrawal on Alchemy's free plan; nothing is searched for by
  amount or time.
- Not covered: token withdrawals, messenger messages other than the standard bridge's,
  withdrawals before OP Mainnet's Bedrock or Arbitrum's Nitro, Arbitrum Nova, and withdrawals
  by third-party bridges (ROADMAP Phase 5). A withdrawal replayed after a failed relay is
  reported as not delivered at its finalization, not followed to the replay.
- The bisection assumes the flags never turn back to false, which the contracts guarantee
  (they are set once and the proxies keep their storage across upgrades).
