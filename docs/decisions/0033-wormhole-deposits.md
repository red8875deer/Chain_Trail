# 0033: Wormhole token bridge deposits

**Status:** Accepted (2026-12-09).

## Context
ChainTrail labels Wormhole's Ethereum contracts from Wormhole's TypeScript SDK (the `wormhole`
pack: the core contract 0x98f3c9e6…, the token bridge, "Portal", 0x3ee18b22…, and the NFT
bridge, one entity), so a forward trace reaches the token bridge, but no record was read.

The token bridge takes the funds from its caller and then publishes a message through the core
contract, whose `LogMessagePublished(address indexed sender, uint64 sequence, uint32 nonce,
bytes payload, uint8 consistencyLevel)` names the token bridge as its sender: that event is the
record. Any contract can publish through the core, and the core names whoever called it. The
token bridge's transfer messages are `Transfer` (payload 1, exactly 133 bytes: amount, token
address, token chain, recipient, recipient chain, a fee for whoever redeems it) and
`TransferWithPayload` (payload 3, from the third family of implementations on: the fee replaced
by the bridge's caller, `fromAddress = msg.sender`, then bytes for the recipient contract).
`AssetMeta` (payload 2) moves nothing. Chains are named by Wormhole's own ids (Ethereum is 2),
not EIP-155's. Amounts are in Wormhole's units: at most 8 decimals (a token of 18 decimals in
units of 10^10 base units); the part of a token amount below them is never taken from the
caller, and the part of ether below them is sent back to it.

A token "of Ethereum's own" (token chain 2) is held by the bridge; a token Wormhole wrapped from
another chain (its own ERC-20 created by the bridge) is pulled and burned. Ether is wrapped:
`wrapAndTransferETH` takes the core's message fee `f` out of the call's value `k`, sends the
part of the rest below 10^10 wei back to its caller (`transfer`, 2,300 gas), wraps the rest `w`
(`WETH9.deposit`), records `w` of WETH and passes `f` on to the core with the message.

Both contracts are EIP-1967 proxies, upgraded by governance messages. Their implementations
(the slot 0x360894a1…2bbc read every 10,000 blocks from block 12,900,000, then bisected; every
one's source read on Sourcify, 2026-12-09):

| Token bridge implementation | From block | Sourcify | Family |
|---|---|---|---|
| 0x6c4c1298… | 13,217,349 | exact | A: no payload 3, no reentrancy guard, the record is the pulled amount |
| 0x67145cdb… | 13,532,340 | exact | B: the record is the bridge's balance rise across the pull |
| 0x91175aee… | 14,088,802 | partial | B, `transferTokens` guarded against reentry |
| 0xb203b205… | 15,103,162 | partial | C: payload 3 added |
| 0x76364611… | 15,404,249 | partial | C (flattened source) |
| 0xfa71b241… | 15,453,374 | partial | C (flattened source) |
| 0xade06bc7… | 15,521,728 | **not on Sourcify** | not read |
| 0x299b4f60… | 15,575,861 | partial | E |
| 0x381752f5… | 18,372,105 | partial | E (current) |

| Core implementation | From block | Sourcify |
|---|---|---|
| 0x736d2a39… | 12,959,638 | exact |
| 0x8c004156… | 15,103,165 | partial |
| 0x3c3d457f… | 15,521,714 | partial (current) |

("Partial": the compiled code matches, the metadata hash differs.) In each checked token bridge
implementation (read by independent reviews, one per family, citing lines): only
`transferTokens`, `wrapAndTransferETH` and, from C on, their `WithPayload` versions publish a
transfer message, once per call, after the funds moved; the amount is cut to whole Wormhole
units before the pull from `msg.sender`; the fee may not exceed the amount; `fromAddress` is
`msg.sender`; a token is the bridge's own chain's exactly when its token chain is the bridge's
`chainId()`; the ether split is as above. In each core implementation `publishMessage` requires
`msg.value == messageFee()`, names its caller as the sender and makes no call. Not guarded
against reentry: every entry point of A and 0x67145cdb…, and from 0x91175aee… on all but
`transferTokens*` (a token's own code, run during the pull, could re-enter a redemption or
another deposit, or move the token into or out of the bridge): the record then need not equal
the transfer the bridge pulled. Fee-on-transfer and rebasing tokens give records below the
transfer.

The core's `messageFee()` read every 20,000 blocks from 12,960,000 to the tip (683 reads) was
0 each time. Real deposits found per family show ether deposits whose value was not a whole
number of Wormhole units (the part below sent back) and relayer fees, common in 2022.

The design was set by two independent proposals (a minimal and a complete one) and a critic
reading Wormhole's source (commit 6c77a63), its whitepapers and ChainTrail's code; what the
critic found wrong in both is corrected below (the arrival wording, the bases of statements
about other chains, refusals that state causes not checked, the 20-byte rendering of the
recipient, and ether pairing that rested on the order of internal transfers).

## Decision
1. **The reader reads only the listed core's `LogMessagePublished` naming the listed token
   bridge as its sender**, with exactly the core's layout (two topics; sequence, nonce, the
   payload's offset 0x80, consistency level, the payload's length and words, nothing after),
   carrying payload 1 of exactly 133 bytes or payload 3 of at least 133, an amount above 0 that
   fits 128 bits, and a fee no larger than it. Two protocols: `wormhole` (payload 1, no
   depositor) and `wormhole_with_payload` (payload 3, the depositor is the bridge's caller as
   the record names it). The record's contract is the token bridge, its relay the core. The
   recipient is the record's 32-byte word as it is (it is a chain's own form of an address).
   The chain is the record's id in Wormhole's numbering (`ToChain::numbering`). Messages of the
   NFT bridge, of any other sender, and payload 2 give no record; nor does a message in a
   transaction that the reader reads only through `bridge_deposits` (which leaves Wormhole out:
   a record is made only once the values below are read).

2. **Only under checked implementations.** A transaction's Wormhole records are kept only
   where both proxies held one of the checked implementations above in their slot before the
   block and after it (`eth_getStorageAt` at block − 1 and at the block). Messages under
   0xade06bc7… (blocks 15,521,728 to 15,575,860), or under any later implementation not yet
   added to both lists, give no record ("a bridge, a version of one or a method it does not
   decode").

3. **The record's values read from the chain at the block.** The token: Ethereum's own by the
   record's address (its first 12 bytes zero); a wrapped token by the bridge's own
   `wrappedAsset(chain, address)` at the block (not the zero address), and only where the
   receipt burns the record's amount with its fee of that token from the bridge exactly once
   since the bridge's previous message in it (the wrapped token's own code, the bridge's token
   implementation, is not checked: its `Transfer` logs are taken as the pull and the burn).
   Amounts: the token's `decimals()` read before and after the block, the same both times
   (else no record: a `decimals()` whose code fails in the EVM, a revert or a halt as each node
   words it, answers nothing and leaves that record out, not the transaction; a node's own
   error still fails the read); amount and fee multiplied by 10^(decimals − 8) when decimals
   are above 8, without overflow; WETH9 must answer 18. The
   record keeps Wormhole's own terms (`BridgeDeposit::wormhole`): the sequence, the amount and
   fee in Wormhole's units, the decimals, a wrapped token's home (its chain and 32-byte
   address), a payload's length and keccak256, and the core's `messageFee()` read before and
   after the block (absent where the two differ).

4. **Pairing.** Records of payload 1 name no depositor: ADR-0031 and ADR-0032 point 2 pair them
   (by amount, as many transfers of the amount into Wormhole from outside it as records of it,
   exact intake, pass-through), which re-entry or a fee-on-transfer token fails. Records of
   payload 3 name their caller: they are a transfer's only when every record of that amount
   names its caller, the sender's transfers of the amount into Wormhole from outside it are as
   many as the records naming it, all transfers of the amount into Wormhole from outside it are
   as many as its records of it, and exact intake holds. A Wormhole record's caller is never
   matched by the Arbitrum/OP alias. Records that differ only in their sequence are identical.

5. **Ether, by the split the token bridge's code makes.** Ether into the token bridge is paired
   with its records of WETH when the core's message fee `f` was read at the block, the source
   lists ether moved by contracts (ADR-0026), WETH9 is not one of Wormhole's contracts, and:
   - every ether transfer into the token bridge in the transaction comes from outside Wormhole
     and is either `f` exactly (`f` > 0: the message fee alone, passed on to the core as with
     any message the token bridge publishes) or an
     amount `k` that leaves something to wrap: its split is `r = (k − f) mod 10^10` back to the
     payer, `w = k − f − r` (above 0) to WETH9, and `f` (when above 0) to the core;
   - the token bridge's ether transfers out are, as a multiset, exactly those splits (each `r`
     to its payer, each `w` to WETH9, each `f` to the core), whatever their order;
   - WETH9's credits of Wormhole's contracts are exactly the `w` of the splits, all to the token
     bridge;
   - the records of `w` of WETH (with their fees) are paired as in point 4 (a record naming its
     caller counts that caller's ether splitting to `w` and its own WETH transfers of `w`).

   This rests on the transfer into the bridge, the code's arithmetic, the message fee read from
   the chain, WETH9's `Deposit` log and the record, not on the order the source lists internal
   transfers in. The transfers back and to the core are listed by the reader's source alone;
   "Verify facts" checks them only where balance arithmetic can. The traced transfer must be
   one of the transaction's transfers of ether into the token bridge. Ether of exactly `f` (with
   `f` above 0) is said to be the core's message fee, passed on to the core as the token bridge
   does with any message it publishes, not a deposit; which message it paid for (a token's
   transfer, or a token's attestation, which records nothing) is not said. Anything else is
   refused with the reason.

6. **What the trace shows.** The message (its contract, the core that published it, its log and
   sequence) and what it states are on-chain facts; "Wormhole names a message by its chain (2),
   emitter and sequence (its whitepaper)". The chain is "Wormhole chain id N … in Wormhole's own
   numbering, not an EIP-155 chain id", named from the SDK's list (wormhole-sdk-ts, commit
   9008e5c, Apache-2.0: its mainnet ids, without 65000, which the SDK says Wormhole's guardians
   do not watch, and without the ids from 10002 on, whose names are testnets') as an
   attribution. The recipient is the 32-byte word; where its first 12 bytes are zero, "if that
   chain is an EVM chain, the address 0x…" (conditional: the app does not classify chains).
   The fee is "for whoever redeems it on the other chain, none if the recipient redeems it
   itself (Wormhole's EVM token bridge code; other chains' code not read)". The split of ether
   is shown with the part sent back and any message fee. On the other chain: "Wormhole's design
   (its whitepaper): its guardians, run off-chain, are to sign the message, and someone must
   then redeem it with Wormhole's token bridge on the other chain: nothing on Ethereum makes
   them, and this app does not look for it"; the arrival is not looked up, and says so.

7. **"Verify facts"** decodes the core's event and the payloads itself
   (`ct-verify` `account/eth/wormhole.rs`) from Infura's receipt and asks Infura's node for both
   proxies' slots at the two blocks, the token bridge's `chainId()` (which tokens are
   Ethereum's own), `wrappedAsset`, the token's `decimals()` at the two blocks, the burn, and
   the core's `messageFee()` at the two blocks; every field, Wormhole's own terms included, is
   compared. Ethereum transactions cached before this are read again (cache migration 15).

## Consequences
- A forward trace into Wormhole's token bridge, in a token of Ethereum's own, a wrapped token,
  WETH or ether (with a part sent back or not), directly or through a contract that calls the
  bridge, says who is to receive on which Wormhole chain. Both decoders agree on twelve real
  records in thirteen transactions (USDT, ETHDYDX, ether in whole units, ether with a part sent
  back, with a relayer fee, WETH as a token, WAVAX and SOL wrapped, RENDER with payload, a
  transfer through a relayer's contract, USDC with and without a fee), under families A to E,
  and none under 0xade06bc7…; each of the twelve is paired with the transfer that paid it.
- The reader costs four `eth_getStorageAt` and two `eth_call` (the message fee) per transaction
  with Wormhole messages, two `eth_call` per token (decimals) and one per wrapped token; the
  verifier the same and one more (`chainId()`).
- Not read: messages under 0xade06bc7…; transfers through other apps that publish through the
  core in their own name (NTT, relayers' own messages, Wormhole's CCTP integration); NFT
  transfers; deposits from the other chains back to Ethereum; where a message is redeemed (its
  VAA, signed off-chain, is submitted in a transaction this app does not search for).
- A new implementation behind either proxy gives no record until its source is checked and
  added to both lists.
