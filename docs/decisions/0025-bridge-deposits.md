# 0025: Bridge deposits read from the bridge's own events; following them across is the next step

**Status:** Accepted (2026-12-08).

## Context
Funds that reach a labelled bridge end the trace (TRACING.md §2): the bridge is an endpoint
"until Phase 5 matches them across chains" (ADR-0012). None of the bridges ChainTrail labels
connects two chains it reads: Ethereum's canonical bridges lead to OP Stack chains, Arbitrum
and Polygon PoS, and Tron's (BTTC) to the BitTorrent chain. Following funds to the other side
therefore needs those chains first. But where the funds were sent is already on the chain they
leave: a canonical bridge records each deposit in an event of its own contract (depositor,
recipient on the other chain, token, amount). The owner chose to decode that first and add
the destination chains next (2026-12-08).

## Decision
1. **The Ethereum transaction reader decodes deposit events** from the receipt it already
   reads (`ct_providers::bridges`; no extra request), into `AccountTx::bridge_deposits`:
   - OP Stack (OP Mainnet, Base and every Superchain Registry chain): the L1 standard bridge's
     `ETHDepositInitiated` and `ERC20DepositInitiated`; a deposit at the portal itself
     (`TransactionDeposited` version 0, everything minted sent to `to` as value, not a contract
     creation). A portal deposit to the L2 cross-domain messenger relays a bridge message and
     is not a second deposit.
   - Arbitrum (One, Nova): a token gateway's `DepositInitiated`; an ether deposit at the
     delayed inbox (`InboxMessageDelivered` whose 52-byte message is recipient and amount, with
     exactly one `MessageDelivered` of the same number naming that inbox, kind 12 and the
     message's hash). Arbitrum names a contract sender by its alias (address +
     `0x1111…1111`).
   - Polygon PoS: the predicates' `LockedEther` and `LockedERC20`.
   Any contract can emit an event of these signatures, so the reader decides nothing about who
   emitted it. `None` means the transaction was read without them (Tron, older caches and
   recordings); cache migration 6 drops cached Ethereum transactions so they are read again.
2. **A record is a transfer's only when nothing else could be**: a contract of the same bridge
   as the address the funds reached recorded it (both labelled `bridge`, same entity; for
   Arbitrum ether deposits the bridge contract too), in the same asset and amount, for the same
   depositor (or its alias). Several matching records to different recipients are ambiguous
   and say so; none is "not recorded" with the reason. Nothing is matched by amount and time.
3. **What it is**: the recipient and amount are an on-chain fact about what the bridge recorded;
   the destination chain is the recording contract's label (an attribution, with its source and
   confidence); the arrival on the other chain is not checked and the lead says so. The lead
   stays an endpoint: the trace does not continue on the other chain yet. (Superseded for
   Arbitrum One, OP Mainnet and Base by ADR-0026 point 8: arrivals read there, and a new trace
   continues from them.)
4. **"Verify facts" checks them**: the verifier decodes the second source's receipt with its own
   code (`ct-verify`, `account/eth/bridges.rs`), and the trace's deposits must be exactly those
   (a changed, missing or added deposit is a mismatch). Transactions read without deposits are
   not judged on them.

## Consequences
- A forward trace into OP Stack, Arbitrum or Polygon PoS bridges says who receives on the
  other side (leads in the CLI, the app, the PDF report and the CSV). Checked live: ether into
  the Polygon PoS and OP Mainnet bridges (the UI fixture `eth_trace_bridge.json`); both decoders
  agree on seven real deposits read from Alchemy and Infura.
- Not decoded: zkSync, Linea, Scroll, Starknet, Wormhole, Hop, Synapse, Ronin and the Arbitrum
  retryable tickets that carry ether to another address; their leads say no record was read.
  (Linea, Scroll, Starknet, Ronin and retryable tickets: ADR-0028.)
  Bridges without a permissively licensed official address list (Across, Stargate, Celer,
  Allbridge) are not labelled at all (ROADMAP Phase 2).
- **Next:** add Arbitrum, OP Mainnet and Base as account chains (both keys serve them) and
  continue the trace at the recorded recipient, matching the arrival deterministically where
  the protocol allows (the OP Stack deposit's L2 transaction hash, Arbitrum's retryable or
  message number). This session's cloud environment does not allow those hosts yet. Done in
  ADR-0026 (Arbitrum retryable tickets still open).
