# 0026: Arbitrum One, OP Mainnet and Base as account chains; ether the source does not list is found by the balance, never guessed

**Status:** Accepted (2026-12-08).

## Context
ADR-0025 records where Ethereum's canonical bridges send funds; following them needs the
chains on the other side. The owner asked for Arbitrum One, OP Mainnet and Base (2026-12-08).
They are Ethereum rollups: the same address and transaction forms, ether as the native coin,
the same JSON-RPC. Alchemy serves all three with the user's one key (each network enabled in
the user's Alchemy app) and Infura with the user's other key. Checked live on 2026-12-08:

- Alchemy's Transfers API lists `external` and `erc20` transfers on all three, `internal`
  (ether moved by contracts) **on Base only**: "The 'internal' category is not supported for
  this network" on Arbitrum One and OP Mainnet.
- Per-transaction traces (`debug_traceTransaction`) are a paid Alchemy feature on Arbitrum
  and OP Mainnet; Infura does not offer them there either. No free source gives internal
  ether transfers on those two chains.

So on Arbitrum One and OP Mainnet an address's ether history is incomplete wherever a
contract paid it (DEX payouts, bridge arrivals through a messenger, unwrapping) or, for a
contract, wherever it paid anyone. The owner chose (2026-12-08) to **check by balance**:
read what is listed, compare it with the address's real balance, and stop where they differ,
rather than refuse ether on those chains or trace it marked as possibly incomplete.

## Decision
1. **Chains.** `Chain::Arbitrum`, `Chain::Optimism` (OP Mainnet) and `Chain::Base` share
   Ethereum's address form (`Address::on` moves an address between them; `0x` input is taken
   as Ethereum unless a chain is chosen). Label packs list them as `arbitrum`, `optimism` and
   `base`; OFAC's `ARB` entries are Arbitrum labels (nothing listed for one chain is put on
   another). The well-known tokens add Circle's native USDC on each.
2. **One reader, four networks** (`ct_providers::Network`): host, WETH9-like contract and
   whether internal transfers are listed. Arbitrum's wrapped ether (aeWETH) mints and burns
   with `Transfer` logs, an ordinary token; OP Stack chains have WETH9 at `0x4200…0006`. WETH
   histories on OP Mainnet are refused (`Unsupported`): unwrapping pays ether internally.
3. **Fees.** OP Stack fees add the receipt's L1 data fee (`l1Fee`); an operator fee
   (`operatorFeeScalar`/`Constant` above zero) is refused until its formula is pinned down.
   Deposits from Ethereum pay none (OP Stack type `0x7e`, Arbitrum ether deposits `0x64`);
   Arbitrum's other system transactions (retryables) are refused as unknown fees.
4. **OP Stack deposits credit their sender** with the ether they bring (`mint`), even when the
   call fails. Histories and transaction reads give the mint as transfer 0 from the zero
   address, the transaction's own transfer as 1 and internal ones after; a backward trace that
   reaches it says the ether was brought from Ethereum through the portal (a fact).
5. **Balance check.** Every native history page on a rollup is checked: the address's balance
   after the page's last block minus its balance before its first must equal what the page
   lists (in − out − fees). A difference is `HistoryPage::unlisted` (blocks, direction,
   amount). The trace engine (forward) accepts unlisted ether only when it is exactly the
   traced inflows the history lacks in those blocks (an arrival paid by a contract, such as a
   bridge's); anything else stops the branch with `StopReason::Unlisted` saying how much moved
   unlisted, in which blocks, and why. Backward, any unlisted ether stops it. Transactions read
   there carry `internal_unlisted`; the app says so on the transaction page.
6. **Finality.** Cached data counts as final 30 minutes behind the tip (batches on Ethereum
   and final there): 7,200 Arbitrum blocks, 900 OP Stack blocks.
7. **Verification** follows ADR-0023 per network: Infura's own node for the rollup
   (`arbitrum-mainnet`, `optimism-mainnet`, `base-mainnet.infura.io`, the user's Infura key;
   there is no public fallback, so without the key "Verify facts" says it needs one). The
   verifier works out fees itself (deposits none, OP Stack plus `l1Fee`; a fee it cannot
   work out, such as an operator fee or an Arbitrum retryable, is not compared), adds an OP
   Stack deposit's mint to its sender as the transaction's first move (also when the call
   failed), and checks native histories by balance and nonce with the unlisted ether the
   reader recorded counted in: the check confirms what was recorded, unlisted part included,
   so ether the reader missed and did not report still shows as a gap. OP Stack deposits the
   address sent raise its nonce without a fee; they are counted as sent. Checked live on
   2026-12-08: an OP Mainnet trace of 146 transactions, an Arbitrum deposit trace and a Base
   backward trace through deposits all passed (`tests/rollup_verify.rs` on saved answers).
8. **Bridge arrivals.** A deposit recorded on Ethereum (ADR-0025) is followed to the rollup
   by the transaction its own records derive, computed from the receipt, never searched for
   by amount or time (`BridgeDeposit::arrival`, `bridges.rs`):
   - OP Stack: the deposit transaction of the portal's `TransactionDeposited` (OP Mainnet's
     portal `0xbeb5…06ed`, Base's `0x4904…e97e`): type `0x7e`, RLP of (source hash, from,
     to, mint, value, gas, false, data), the source hash keccak256(0 ‖ keccak256(Ethereum
     block hash ‖ log index)). A standard-bridge deposit's is the portal event that follows
     the bridge's event (to the L2 messenger, before the next bridge event).
   - Arbitrum One ether at the inbox: type `0x64`, RLP of (42161, the message number, the
     sender the bridge names, the recipient, the amount).
   - Not derived: Arbitrum token deposits (retryable tickets, ROADMAP), Polygon PoS (not
     read), deposits into other chains' portals. Said so, with the reason.

   The rollup's reader then reads that transaction (`alchemy/arrivals.rs`): the deposit
   arrived when the transaction itself pays the recipient the amount (portal deposits, Arbitrum
   ether; a failed call leaves the ether with its sender, "not delivered") or, through OP
   Stack's standard bridge, when the L2 bridge (`0x4200…0010`) records the delivery with
   `ETHBridgeFinalized` / `ERC20BridgeFinalized` naming the depositor, recipient, amount (and
   tokens); its messenger's `FailedRelayedMessage` instead means the funds wait in the
   messenger. A transaction found under the derived hash is that deposit's, so the arrival is
   an on-chain fact of the rollup; a pairing mistake could only fail to find a matching
   delivery, never invent one. Checked live on 2026-12-08: an OP Mainnet standard-bridge ether
   deposit and a USDT deposit, three Base portal deposits and an Arbitrum ether deposit.

   On OP Mainnet, where internal transfers are not listed, a deposit transaction's ether paid
   out by the L2 bridge is taken from its `ETHBridgeFinalized` (emitted in the call that pays;
   a failed payment reverts it) as an internal transfer from the bridge, so a trace can start
   at the recipient. After an Ethereum trace (app and CLI) each recorded deposit is looked up
   (`ct_trace::account::read_arrivals`, live, not cached: a deposit not there yet may be
   later); the lead shows the arrival and offers to continue there: a new forward trace on the
   rollup from that transaction to the recipient, following the traced part. The recording
   keeps the arrivals; "Verify facts" checks each on Infura's node for its chain (block, time,
   success, and the transaction's own transfer or the delivery event, by the verifier's own
   parsing).

## Consequences
- Ether traces on Arbitrum One and OP Mainnet run through ordinary wallets (sent and received
  as transactions' own transfers) and stop, with the reason, at addresses that contracts paid.
  Token traces are unaffected. Base is read as fully as Ethereum.
- Two `eth_getBalance` calls per history page on a rollup (40 compute units); three calls per
  recorded bridge deposit after an Ethereum trace.
- A trace continued on OP Mainnet from a standard-bridge arrival stops at the recipient when
  its history holds other ether paid by contracts in the same window (the balance check cannot
  tell the arrival from it). Base and Arbitrum ether arrivals are listed.
- A user who has not enabled a rollup network in their Alchemy app gets Alchemy's own error
  for it.
