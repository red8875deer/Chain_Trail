# 0031: Bridge records that do not name the depositor (Hop)

**Status:** Accepted (2026-12-09).

## Context
ChainTrail labels Hop's Ethereum bridges from Hop's own address list, so a forward trace reaches
them, but no record was read: the lead ended with "no deposit record read". Hop's bridges are
not canonical bridges: each L1 bridge holds one token (or ether) and sends it to several chains,
which its record names by chain id.

Hop's record (`L1_Bridge.sendToL2`, hop-protocol/contracts branch `v1`, commit 5d1140f, the
deployed layout) is
`TransferSentToL2(uint256 indexed chainId, address indexed recipient, uint256 amount,
uint256 amountOutMin, uint256 deadline, address indexed relayer, uint256 relayerFee)`. Two things
every record read so far has are missing:
- **The token.** Each bridge holds one, its immutable `l1CanonicalToken` (the ether bridge has no
  such function and takes the call's value).
- **The depositor.** The bridge takes `amount` from its caller (an ERC-20 `transferFrom` of the
  caller, or the call's value for ether) in the same call that emits the record, but the record
  does not say who that was. ADR-0025's rule ("for the same depositor") cannot be applied.

On the other chain Hop's L2 bridge mints `relayerFee` of its own token (the h-token) to the
relayer and `amount - relayerFee` to the recipient, or swaps that in Hop's AMM for the chain's
token when the deposit sets a minimum or deadline (`_distribute`, same source).

## Decision
1. **A deposit record may name no depositor** (`BridgeDeposit::depositor` is optional, absent in
   JSON; the UI type and the verifier's facts follow). Such a record is a transfer's only when:
   - the record is in the same asset as the transfer and covers it (amount plus stated fee is
     the transfer), by a contract of the same bridge entity, as before; and
   - the transaction has **exactly one transfer of the asset into any of the entity's
     contracts** (from anywhere, its own contracts included), and it is this transfer (sender,
     contract, amount); and
   - the entity has **exactly one record of the asset** in the transaction; and
   - for ether, the source lists ether moved by contracts on that chain (not Arbitrum One or OP
     Mainnet from Alchemy, ADR-0026).

   Then nothing else in the transaction could have paid the record, nor the transfer paid
   another: the bridge took the record's amount from its caller in the same call. Anything else
   is "no deposit record read", with the counts said. The CLI and the app say how the record was
   matched: "the record does not name the depositor: it is this transfer's as the transaction's
   only transfer of X into the bridge and its only record of it".
2. **Hop's L1 bridges are decoded** (`ct_providers::bridges::hop`): `TransferSentToL2` of a
   listed bridge with exactly that layout. Hop's SDK lists the bridges and their tokens
   (`packages/sdk/src/addresses/mainnet.ts` of hop-protocol/hop, MIT, commit 3ae90ba: USDC, USDT,
   MATIC, DAI, ETH, HOP, SNX, sUSD, rETH, MAGIC); each ERC-20 bridge's `l1CanonicalToken()` gave
   the listed token on Ethereum and the ether bridge's reverted (2026-12-09). Unlike every other
   decoder, only the listed emitters are read, because the token is the bridge's, not the
   event's. A wrong entry could only make a transfer miss its record: the match needs a
   transfer of that asset into that contract of the record's amount.
3. **What the record says**: the recipient; the amount the recipient is to receive (`amount`
   less the relayer's fee); the relayer's fee as the stated fee, in the deposited asset; the
   chain by id (`to_chain`, as for ZKsync), named from Hop's SDK (`chains/networks/mainnet.ts`
   and `shared.ts`) as an attribution (`ct_core::HOP_CHAINS`, mirrored in the UI and kept equal
   by a test). Stated fees are shown in the deposited asset from now on (all earlier ones were
   ether deposits, so nothing they show changes).
4. **What arrives can differ**: the lead says that Hop mints its own token for the recipient
   there, swapped in Hop's pool when the deposit asks for a swap. Arrivals are not read (Hop's
   message travels through the other chain's own bridge, not followed yet).
5. **"Verify facts" checks them** with the verifier's own decoder (`account/eth/hop.rs`), which
   does not use the token table: it asks each bridge for its `l1CanonicalToken()` at the
   deposit's block on the second source's node (Infura), ether where that reverts. A different
   token, chain, amount, fee or a depositor the record does not name is a mismatch. Cache
   migration 12 drops cached Ethereum transactions so they are read again.

**Amendment (2026-12-09): paired by amount.** Point 1 read neither deposit of a batch of two
into one Hop bridge, although each was the only one of its amount. Records that name no
depositor are now paired with transfers by amount, within the transaction. With k the
transfer's amount:
- I_k: the transaction's transfers of the asset, of amount k, into any of the entity's
  contracts **from an address that is not one of them** (a zap or router of the bridge passing
  its caller's funds on is not counted twice);
- R_k: the entity's records of the asset that cover k; none may name a depositor (a mix of
  named and unnamed records is not decided) and each must state its fee (a record that states
  neither depositor nor fee is no transfer's).

When |I_k| = |R_k| and this transfer is in I_k, each record has its own transfer in I_k, so
this transfer paid one of the records: recorded if they all say the same (recipient, chain,
token, amount, fee; their count less one is `identical`), ambiguous if they differ. Otherwise
"no deposit record read", with both counts. This rests on one property of each protocol read
this way, checked in its source before it is decoded: **the entity takes each record's amount
(with its stated fee) from outside it in one transfer, in the call that records it** (Hop:
`sendToL2` pulls `amount` from its caller, who is never another Hop contract on Ethereum).
Transfers of other amounts no longer block a record, which is sound under that property: a
record of k is paid by a transfer of k. The ether condition is unchanged. The CLI and the app
now say "the transaction's only transfer of this amount of X into the bridge from outside it
and the bridge's only record of that amount" (or, for identical records, how many of each).

Matching records are identical only when they say the same in all of those fields, for every
bridge: two records to the same recipient on different chains, or with a different fee split,
are ambiguous (before, the same recipient was enough). The ambiguous outcome lists the
recipients once each. Identical records still differ in their position in the receipt and in
what the other chain knows each by (the transaction each derives there, a withdrawal's id), so
for a transfer matched to identical records the record shown is said to be one of them, and no
arrival or finalization is read (before, the first record's was shown as the transfer's): "the
transaction has N identical deposits, each with its own transaction on X: which of them is this
transfer's is not known". A trace's exit can stand for several transfers of one amount by one
sender in one transaction (they are kept together), so the text says each of those transfers
paid one of the records, not that this one did.

**Amendment (2026-12-09): Hop's CCTP bridge for USDC.** Hop's list names a second bridge for
USDC on Ethereum, `cctpL1Bridge` (0x7e77461ca2a9d82d26fd5e0da2243bf72ea45747, labelled with Hop's
other bridges). Its verified source on Sourcify (`L1_HopCCTPImplementation`, an exact match, so
not a proxy) has one function that moves funds, `send(chainId, recipient, amount, bonderFee)`:
it takes `amount` of its immutable `nativeToken` (USDC) from its caller in one `transferFrom`,
pays `bonderFee` of it to Hop's fee collector, burns the rest through Circle's TokenMessenger
(`depositForBurn`, CCTP v1) for the recipient into Circle's domain for the chain, and records
`CCTPTransferSent(uint64 indexed cctpNonce, uint256 indexed chainId, address indexed recipient,
uint256 amount, uint256 bonderFee)`. The pairing rule's property holds, so the record is read as
the L1 bridges' are (no depositor: Circle's `DepositForBurn` names Hop's bridge as its depositor,
not the caller), with:
- amount `amount - bonderFee`, what Circle burns; the fee `bonderFee`, stated, paid on Ethereum
  in the same transfer to Hop's fee collector (Hop's SDK sizes it to pay Hop's relaying on the
  other chain: an inference the CLI and the app do not make);
- the chain by id, named from Hop's SDK as for the L1 bridges;
- read only with Circle's burn in the same receipt: exactly one `DepositForBurn` of Circle's
  TokenMessenger (0xbd3fa81b58ba92a82136038b25adec7066af3155) with the record's nonce, burning
  USDC with Hop's bridge as depositor, of the record's amount, for its recipient, into the
  domain Hop's SDK gives its chain (OP Mainnet 2, Arbitrum One 3, Base 6, Polygon 7; another
  chain id is not read).

The verifier decodes both events itself and asks the bridge for `nativeToken()` at the
deposit's block (Infura, `eth_call`, selector `0xe1758bd8`); a token other than the one Circle
burned is not the record's. Ethereum transactions cached before this are read again (cache
migration 13). Where the USDC arrives is not looked up: Circle mints it on the other chain when
anyone relays the burn's message, later, in a transaction this one does not derive.

**Amendment (2026-12-09, ADR-0032): through intermediaries, and swap terms.** The pairing by
amount gains three checks for every bridge whose records name no depositor: each recording
contract receives exactly its records' amounts with their fees; the entity's other contracts
pass on, in order, what they receive; and recording contracts send none of the asset to the
entity's contracts. Ether can be paired with records of WETH the entity wrapped. Identical
records must also ask for the same swap: Hop's records now carry `amountOutMin` and `deadline`
when either is non-zero (Hop's bridge there swaps unless both are zero), decoded by both
readers. See ADR-0032.

## Consequences
- A forward trace into Hop says which chain the deposit goes to (by id, with Hop's name for
  it), who receives there, and the relayer's fee, in the CLI, the app, the PDF report and the
  CSV. Both decoders agree on seven real deposits read from Alchemy and Infura: ether to
  Arbitrum Nova, to Polygon through a router and to Polygon zkEVM; USDC to Gnosis through a
  contract with a relayer fee, for another recipient; USDT to Polygon through an aggregator; DAI
  to Gnosis; HOP to Base.
- A transaction with two deposits into Hop of the same asset (a batch through a router) reads
  each as the transfer's of its amount; two of the same amount are identical or ambiguous
  (amendment above).
- The verifier costs one `eth_call` per Hop record.
- Hop's CCTP bridge for USDC is read too (amendment above): both decoders agree on five real
  deposits (to OP Mainnet, Base, Polygon and Arbitrum One, and to Base through an aggregator's
  contract); the verifier costs one more `eth_call` per record.
- Not read: deposits sent from the other chains back to Ethereum through Hop; where Hop's
  deposits arrive (Hop's message through the other chain's bridge, Circle's mint).
- The rule is general: later bridges whose records do not name the depositor (Synapse,
  Wormhole) use it.

## Amendment (2026-12-09, ADR-0033)
Wormhole's `Transfer` records name no depositor and are paired by this rule (with ADR-0032's
checks). Its `TransferWithPayload` records name the token bridge's caller; they are paired by
that caller and by count (as many of the caller's transfers of the amount as records naming
it), never by alias. Its records of WETH are paired with ether by the split its code makes of
the ether paid in (the part below its units sent back, the core's message fee), not by amount
alone.
