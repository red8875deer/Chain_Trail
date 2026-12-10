# 0030: Deposits into the ZKsync chains, named by chain id

**Status:** Accepted (2026-12-09).

## Context
ChainTrail labels ZKsync's contracts on Ethereum from ZKsync's own address list (the Bridgehub,
the shared bridge, the asset router, the native token vault, Era's chain contract and the legacy
ERC-20 bridge, all one entity), so a forward trace reaches them, but the records ADR-0025 and
ADR-0028 read do not include ZKsync's: the lead ends with "no deposit record read".

Since mid-2024 one set of contracts serves every chain registered with Ethereum's Bridgehub
(Era, Abstract, GRVT, Lens, Sophon, …): the label says "ZKsync", not which chain. The records name
the chain by its id. Three generations of records are on the chain, and a deposit's parts are
spread over several contracts' events:
- **Ether into a chain whose own currency is ether**: the asset router's
  `BridgehubDepositBaseTokenInitiated(chainId, from, assetId, amount)` (the shared bridge's
  `…(chainId, from, l1Token, amount)` before 2025) names the chain, the depositor and what the
  deposit mints there, but not the recipient. The recipient and the value it receives are in the
  chain's own contract's `NewPriorityRequest`, the transaction Ethereum asks the chain to run
  (type 255; `reserved[0]` is what it mints, `reserved[1]` where the unused fee is refunded).
  That contract is a different one for each chain, and most are not labelled; any contract can
  emit an event of the same signature.
- **Tokens, and ether into a chain with another currency**: the native token vault's
  `BridgeBurn(chainId, assetId, sender, receiver, amount)`; the asset is named by an id,
  keccak256(abi.encode(1, 0x…010004, token)) for a token of Ethereum. Before the vault, the
  shared bridge's `BridgehubDepositInitiated(chainId, txDataHash, from, to, l1Token, amount)`.
  Through the legacy bridge, its `DepositInitiated(l2TxHash, from, to, l1Token, amount)`, which
  it still emits beside the vault's `BridgeBurn` of the same deposit.
- **Before the shared bridge** (Era alone): Era's contract's `NewPriorityRequest`, and the
  legacy bridge's `DepositInitiated`.

## Decision
1. **The Ethereum transaction reader decodes these records** (`ct_providers::bridges::zksync`),
   one record per deposit:
   - **Ether**: a base-token record of ether and the one `NewPriorityRequest` it pairs with (the
     same depositor, or its alias on the chains; the same minted amount), which pairs with no
     other base-token record. The request must call nothing and carry value. The record is the
     base-token event's (its contract and log); the recipient and amount are the request's,
     what it mints beyond the value is the stated fee (paid in the same transfer), refunded
     unused to the request's refund recipient on that chain. A pairing that is not one to one
     reads nothing: which request is the deposit's is not shown.
   - **A request no base-token record pairs with** (Era before the shared bridge): its
     contract's record alone; the chain is that contract's label.
   - **Tokens**: the vault's `BridgeBurn` with a receiver (a base token's burn has none); the
     token is the one among the receipt's log emitters whose asset id it is (the id is a hash of
     the address, so this is exact), ether for ether's id; an asset of no such token (a token
     bridged back from a chain) is not read. The shared bridge's `BridgehubDepositInitiated`;
     the legacy bridge's `DepositInitiated` unless a `BridgeBurn` in the receipt records the
     same depositor, recipient, token and amount.
   - Base-token deposits into chains whose currency is not ether are not read (their fee is in
     that token, which the fee wording does not yet say).
2. **The record names its chain** (`BridgeDeposit::to_chain`): the id, an on-chain fact of the
   recording contract's event; for ether, also the chain's contract whose request names the
   recipient.
3. **That contract is the chain's only if Ethereum's Bridgehub says so**: the reader asks the
   Bridgehub (`getZKChain(chainId)`, or `getHyperchain(chainId)` where that reverts, as before
   2025) at the deposit's block, and drops the record if it names another contract. Labels are
   not used for this: the chain contracts other than Era's are not labelled, and a label would
   not say which chain id a contract serves. The chain's name comes from ZKsync's own list of
   its mainnet chains (`data/chains.json` of matter-labs/zksync-docs, MIT/Apache-2.0), shown as
   an attribution beside the id (`ct_core::ZKSYNC_CHAINS`, mirrored in the UI and kept equal by a
   test).
4. **Matching is ADR-0025's** (same entity, asset, depositor, amount and stated fee): every
   recording contract is labelled "ZKsync (canonical bridge)", so a transfer into the Bridgehub
   is matched by the asset router's record.
5. **"Verify facts" checks them** with the verifier's own decoder (`ct-verify`,
   `account/eth/zksync.rs`) and its own Bridgehub call on the second source's node (Infura): a
   different chain id or chain contract is a mismatch. Cache migration 11 drops cached Ethereum
   transactions so they are read again.
6. **Arrivals** on the ZKsync chains are not read (the app does not read those chains); the lead
   says so and stays an endpoint.

## Consequences
- A forward trace into ZKsync says which chain the deposit goes to (by id, with ZKsync's name
  for it) and who receives there, in the CLI, the app, the PDF report and the CSV. Both decoders
  agree on eight real deposits read from Alchemy and Infura: ether into Abstract and into Era
  through the Bridgehub, into Era at its own contract, through the shared bridge before the
  asset router and before the shared bridge; USDT into GRVT and USDC into Era (by the legacy
  bridge) through the vault; a token into Cronos zkEVM before the vault; USDT through the legacy
  bridge before the shared bridge.
- A ZKsync ether deposit costs one or two `eth_call`s per chain id in the transaction, once
  (the transaction is cached).
- Not read: base-token deposits into chains whose currency is not ether; tokens of the chains
  bridged back to them. A chain missing from ZKsync's list is named by its id alone.
