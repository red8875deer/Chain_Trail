# 0032: Synapse deposits, contracts that pass funds on, and ether a bridge wraps

**Status:** Accepted (2026-12-09).

## Context
ChainTrail labels Synapse's Ethereum contracts from Synapse's own deployment records
(synapsecns/synapse-contracts, commit 60f1c25), so a forward trace reaches them, but no record was
read: the lead ended with "no deposit record read". Users rarely call Synapse's bridge
(`SynapseBridge`, the proxy 0x2796317b…) themselves: they call its zap (`L1BridgeZap`, or the
older `NerveBridgeZap`) or its router (`SynapseRouter`), which take the funds from them and call
the bridge, which takes the funds from the zap or router.

The bridge is an EIP-1967 proxy. Seven implementations have run behind it or were deployed for
it, each an exact match on Sourcify (read 2026-12-09): 0x7875af1a… (the proxy constructor's,
block 13,033,667), 0x1622b321…, 0x36829ba5…, 0x64f80a3b…, 0x47282251…, 0x31fe3938… (the one
the deployment records name) and 0x5b000025… (block 23,019,162, which adds only a gate for
legacy sends). In every one, `deposit` and `depositAndSwap` emit the record and then take
`amount` of `token` from their caller (`safeTransferFrom(msg.sender, bridge, amount)`); the
bridge keeps it. The first one also has a payable `depositETH` that records the zero address as
the token, requires `msg.value == amount` and keeps the ether; from the second one on, ether is
deposited as WETH through the zap or the router. The records are
`TokenDeposit(address indexed to, uint256 chainId, address token, uint256 amount)` and
`TokenDepositAndSwap(... the same ..., uint8 tokenIndexFrom, uint8 tokenIndexTo, uint256 minDy,
uint256 deadline)`. No fee is taken on Ethereum, and the bridge accepts any token and any chain
id. The record names neither the caller nor the user: ADR-0031's case. The redeem records
(`TokenRedeem`, `TokenRedeemAndSwap`, `TokenRedeemAndRemove`, `TokenRedeemV2`) burn the caller's
tokens instead: nothing enters the bridge.

What happens on the other chain is Synapse's design, not something Ethereum shows: its nodes, an
off-chain group holding the bridge's node role there, are to call `mint` ("called by the nodes
after a TokenDeposit event is emitted", the contract's own note) or `mintAndSwap`, minting
Synapse's token for the asset (a SynERC20 such as nETH for WETH) to the recipient, less a fee
they choose, and trying the swap a `TokenDepositAndSwap` asks for (it pays the minted token
when the swap fails or gives less than `minDy`). Those functions take every value as the
caller's argument; nothing on Ethereum makes the nodes pay.

Two flows are not ADR-0031's as written:
- **Through the zap or router.** The user's transfer goes into the zap or router (labelled
  Synapse), which passes it on to the bridge. ADR-0031 already counts only transfers into the
  entity from outside it, so the user's transfer, not the zap's, is the one paired; but nothing
  checked that the zap or router passed on what it took rather than paying the bridge from a
  balance it held (a router's external adapter can leave tokens in it).
- **Ether.** The zap's `depositETH` (and `depositETHAndSwap`) requires `msg.value == amount`,
  wraps it (`WETH9.deposit`) and deposits `amount` of WETH; the router's ether path does the
  same (`HandleEth`: the amount is `msg.value`, wrapped in a call the router makes to itself).
  The user's transfer is ether, the record WETH, so no record matched.

Real receipts (recorded as fixtures) show both, and that the reader already lists every step:
the user's ether into the zap, the zap's ether into WETH9 (an internal transfer), WETH9's
`Deposit(dst = zap, wad)` as a WETH transfer from the WETH9 contract to the zap, the record, and
the bridge's pull of WETH from the zap. The router's ether also moves from the router to itself
(its call to itself), which moves nothing. Many deposits through the zap or router first turn
stablecoins into nUSD in Synapse's pool (a different asset and amount): those are not paired
here.

## Decision
1. **The reader decodes Synapse's two lock records** from the receipt: recipient `to`, the
   chain by id, the token (the zero address read as ether), the amount, no depositor, no fee;
   protocol `synapse` (`TokenDeposit`) or `synapse_and_swap` (`TokenDepositAndSwap`), with the
   swap the record asks for (`swap`: the two pool indexes, `minDy` and `deadline` as decimal
   strings of the record's words; `None` for `TokenDeposit`). A record is kept only where its
   emitter, as an EIP-1967 proxy, held one of the seven checked implementations in its slot
   (0x360894a1…2bbc) both before the transaction's block and after it (`eth_getStorageAt` at
   block − 1 and at the block, `alchemy/synapse.rs`): what the record means rests on that code,
   and an upgrade in the block leaves no doubt either way. Any other emitter, a later
   implementation included, gives no record ("a bridge, a version of one or a method it does
   not decode"). The label of the emitter then decides the destination, as for every bridge.
   The redeem records are not read. Chain names are the names of Synapse's deployment
   directories for each chain id (`deployments/<name>/.chainId`, same commit), shown as an
   attribution; they name the chain only, they are no evidence that anything was delivered.
   Synapse's `NerveBridgeZap` (0xa2569370…) and `SynapseCCTPRouter` (0xd5a597d6…) are labelled
   with Synapse's other contracts.

   The verifier decodes the records itself from Infura's receipt (`account/eth/synapse.rs`),
   reads the proxy's slot itself at the same two blocks on Infura's node, and compares every
   field, the swap's terms included. Hop's records (ADR-0031) carry their swap terms too:
   `amountOutMin` and `deadline` when either is non-zero, since Hop's bridge there swaps its
   h-token in its pool unless both are zero (`L2_Bridge._distribute`, branch `v1`, commit
   5d1140f); the verifier decodes them itself as well.

2. **ADR-0031's pairing gains three checks**, for every bridge whose records name no depositor.
   For the asset and k the transfer's amount, the entity's *recording contracts* are its
   contracts that made its records **of that asset** in the transaction, and its
   *intermediaries* the other contracts of it that send or receive the asset in the
   transaction. A transfer from an address to itself moves nothing and is left out everywhere
   (the engine skips it too).
   - **Exact intake**: each recording contract's transfers of the asset in are, as a multiset
     of amounts, its records' amounts with their stated fees. The bridge takes each record's
     amount in one transfer into the recording contract; a fee-on-transfer token, a record
     whose pull is not seen, or a recording contract that received anything else of the asset
     fails here.
   - **Intermediaries pass on what they take, in order**: in the order of the transaction
     (log index for tokens and WETH; for ether the transaction's own value first, then
     internal transfers in call order), each transfer of the asset out of an intermediary
     matches an earlier transfer in of the same amount not yet passed on, and nothing is left
     at the end. A zap or router that keeps, splits, merges or adds to what it received fails,
     and so does one that pays from a balance it held, even if it is refilled later in the
     transaction.
   - **Recording contracts send none of the asset to the entity's contracts** in the
     transaction (a record paid from inside the entity).

   Why this is enough: the bridge takes each record's amount in its own transfer into the
   recording contract. Followed back through intermediaries (each out matched to an earlier,
   equal in), each such transfer leads to a distinct transfer of k into the entity from outside
   it, never to a recording contract. So the records are paid by as many distinct transfers of
   k from outside; when the transaction has exactly as many such transfers as records
   (ADR-0031), every one of them, the traced transfer included, paid one of the records. Which
   one, only if they say the same (ADR-0031), now including the swap they ask for: two records
   asking for different swaps, or one for none, are ambiguous. This rests on each protocol's
   code (Hop's and Synapse's bridges take each record's amount, with its stated fee, from their
   caller in one transfer in the call that records it), checked for every implementation read.

3. **Ether into the entity is paired with its records of WETH** (the chain's canonical WETH,
   WETH9 on Ethereum) when the entity wrapped it, and no record of ether matches. With k the
   transfer's amount:
   - the source lists ether moved by contracts (ADR-0026), and WETH9 is not labelled as one of
     the entity's contracts;
   - the transaction's ether transfers of k into the entity from outside it are as many as the
     wraps of k crediting the entity's contracts (WETH9's `Deposit(dst, wad)`, which the reader
     lists as a WETH transfer from the WETH9 contract), and the traced transfer is one of them;
   - no contract credited by such a wrap made a record of ether in the transaction (so the
     ether each one paid is followed back as an intermediary's, point 2), and each paid WETH9
     at least as many ether transfers of k as wraps it was credited (WETH9's `deposit` credits
     exactly the ether it is paid, in that call);
   - point 2's checks hold for ether and for WETH;
   - ADR-0031's pairing holds for WETH and k, with the wraps among the transfers into the
     entity from outside it.

   Then each wrap's ether payment leads back (point 2) to a distinct ether transfer of k from
   outside; as many of those as wraps means the traced ether is one wrap's, and that wrap's
   WETH, a transfer of k into the entity from outside, paid one of the WETH records. The lead
   says so: the record is of WETH, the entity's contract wrapped the ether first (WETH9's
   `Deposit`, its log), and both counts; with several wraps of k, the log shown is one of them
   and which one wrapped this transfer's ether is not known.

4. **What the trace shows.** The record, its contract and the swap it asks for are on-chain
   facts ("what the record states, not what happens there"); the destination is the
   contract's label (an attribution); the chain id is the record's (a fact) and its name
   Synapse's (an attribution); the pairing says how it was made. On the other chain, for
   Synapse: "Synapse's design (its contracts' notes): its nodes, run off-chain, are to pay the
   recipient there in Synapse's token for the asset, less a fee they choose", with ", and to
   try the swap the record asks for" for `TokenDepositAndSwap`, then ": what arrives can
   differ, and nothing on Ethereum makes them pay". Where it arrives is not looked up: the
   nodes' transaction there is known by an id this app does not derive. A deposit whose
   records are all of another asset says so ("a deposit of funds converted first (a swap) is
   not paired with the transfer").

5. **"Verify facts" sees the router's call to itself.** An internal transfer from an address
   to itself is no unknown in the balance arithmetic (it moves nothing). When no second source
   lists it, the verifier says so in a note ("from an address to itself, it moves nothing; no
   source sees it, and nothing the trace reports rests on it") instead of failing the
   transaction. Ethereum transactions cached before this are read again (cache migration 14).

## Consequences
- A forward trace into Synapse through its zap, router or bridge, in the same token or in
  ether, says who is to receive on which chain, and the swap the record asks for. Both
  decoders agree on seven real records (nUSD through the zap to Metis, FRAX through the router
  to Moonriver, ether through the router to Arbitrum, ether through the zap and through the
  Nerve zap to be swapped on Arbitrum, and nUSD from USDC and from USDT through the router), and
  the slot reads show two implementations behind them (0x64f80a3b… in 2021, 0x31fe3938… in
  2023), both checked. Live traces through the zap's and the router's ether paths and the
  router's FRAX path pass "Verify facts".
- Deposits that convert first (stablecoins into nUSD in Synapse's pool, an origin swap) end
  with the reason that the records are in another asset.
- Hop's reading is unchanged for its real flows (each of its contracts records the asset it
  receives); a constructed transfer between two Hop contracts that the sender did not receive
  is now refused (point 2), as it should be. Hop's records now carry their swap terms.
- The reader and the verifier each cost two `eth_getStorageAt` per Synapse emitter and
  transaction.
- A new implementation behind Synapse's proxy gives no record until its source is checked and
  added to both lists.
- Not read: Synapse's redeem records (burns), its CCTP router and bridge (`CircleRequestSent`,
  the recipient inside the request), its RFQ bridge (`FastBridge`), arrivals; conversions
  before the deposit.
