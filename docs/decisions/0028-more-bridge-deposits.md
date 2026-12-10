# 0028: Deposits into Scroll, Linea, Starknet and Ronin, ether in Arbitrum retryable tickets, and the fee a deposit states

**Status:** Accepted (2026-12-09).

## Context
ADR-0025 reads the deposit records of the OP Stack, Arbitrum and Polygon PoS bridges; a
transfer into any other labelled bridge ends with "no deposit record read". ChainTrail already
labels the canonical bridges of Scroll, Linea, Starknet (StarkGate), Ronin and zkSync from their
own published address lists, so a trace reaches them but cannot say who receives on the other
side. Arbitrum's delayed inbox also carries ether in retryable tickets (kind 9, made by the inbox's
`createRetryableTicket`), which ADR-0025 does not read.

Unlike the bridges read so far, several of these take a fee out of the same transfer: the
deposit's amount is not the ether sent. A record then matches the transfer only if what it says
about the fee explains the difference.

## Decision
1. **The Ethereum transaction reader decodes these records** from the receipt it already reads
   (`ct_providers::bridges`; no extra request). Any contract can emit the same events, so, as in
   ADR-0025, the reader decides nothing about who emitted them; the match does.
   - **Scroll**: the L1 gateways' `DepositETH(from, to, amount, data)` and
     `DepositERC20(l1Token, l2Token, from, to, amount, data)`. The ETH gateway forwards the
     ether to the messenger, which keeps the L2 gas fee and refunds the rest; the event does
     not state the fee (`fee.unstated`).
   - **Linea**: the message service's `MessageSent(from, to, fee, value, nonce, calldata,
     hash)` is an ether deposit only when it carries value and no call data (a call is a
     message to a contract, not a payment); `fee` is stated, and `msg.value` is value plus
     fee. The token bridge's `BridgingInitiatedV2(sender, recipient, token, amount)` and the
     first version's `BridgingInitiated(sender, recipient, token, amount)` (recipient in the
     data, amount in a topic).
   - **Starknet (StarkGate)**: the bridges' `Deposit(sender, token, amount, l2Recipient,
     nonce, fee)`. The token `0x…455448` ("ETH") is ether, and the fee it states is paid with
     it; a token deposit pays its fee in a separate ether transfer, so its fee is not part of
     the token transfer and is not recorded on it. The recipient is a Starknet address, the
     whole 32-byte word (66 hex characters). The legacy `LogDeposit` (which does not name the
     token) and `DepositWithMessage` are not read.
   - **Ronin**: the mainchain gateway's `DepositRequested(receiptHash, receipt)`; only a
     receipt of kind 0 (deposit) for an ERC-20 (standard 0) with a quantity. The gateway names
     WETH for ether as well: the record is a WETH deposit only if the receipt also has WETH9's
     `Transfer` of that quantity from the owner to the gateway, otherwise ether. The token on
     Ronin is the receipt's.
   - **Arbitrum retryable tickets carrying ether**: an `InboxMessageDelivered` whose message
     is a retryable ticket that calls nothing (nine words: to, call value, deposit, maximum
     submission cost, excess-fee and call-value refund addresses, gas limit, gas price, data
     length 0) with a call value, and the bridge's `MessageDelivered` of the same number naming
     that inbox, kind 9 and the message's hash. The amount is the call value; the fee stated is
     the rest of the deposit (submission cost and L2 gas), and what it does not use is
     refunded on Arbitrum to the excess-fee refund address. A ticket with call data (the
     token gateways', or a call to a contract) is not an ether deposit.
2. **A record states its fee** (`BridgeDeposit::fee`): `stated` (the transfer is exactly the
   amount plus it), `unstated` (the bridge kept a fee the record does not state: the transfer is
   at least the amount), and `refund_to`. Records without a fee keep the ADR-0025 rule (the
   transfer is the amount).
3. **A record is still a transfer's only when nothing else could be** (ADR-0025 point 2): the
   same bridge entity, asset and depositor, and the transfer equals the amount plus the stated
   fee. A record whose fee is unstated matches any transfer of at least its amount, so it is
   the transfer's only if the depositor made exactly one transfer of that asset into that
   bridge in the transaction and exactly one such record matches; otherwise "no deposit record
   read" says why (which record is which transfer's is not shown).
4. **Arrivals** on these chains are not read (the app does not read Scroll, Linea, Starknet or
   Ronin); a retryable ticket's ether arrives when the ticket is redeemed, which is not followed
   yet. The lead says so ("not known", with the reason) and stays an endpoint.
5. **"Verify facts" checks them** with the verifier's own decoder (`ct-verify`,
   `account/eth/bridges.rs`), fee, unstated fee and refund address included; a different fee
   is a mismatch. Cache migration 9 drops cached Ethereum transactions so they are read again.

## Consequences
- A forward trace into the Scroll, Linea, StarkGate or Ronin bridges, or into Arbitrum's inbox
  with a retryable ticket, says who receives on the other side, and the fee the record states
  (CLI, app, PDF report, CSV). Both decoders agree on twelve real deposits (Scroll ether through
  the router and direct, USDT, WETH; Linea ether and WBTC; StarkGate ether with its fee and
  USDC; Ronin ether, WETH and USDC; an Arbitrum retryable ticket) read from Alchemy and Infura.
- Not read yet: zkSync (its shared bridge names the destination chain by id), Hop, Wormhole and
  Synapse (third-party bridges whose record names the destination
  chain by id and, in some, not the depositor; ROADMAP Phase 5); Starknet's legacy and
  with-message deposits; Scroll's USDC gateway (`0xf1af3b23…`), which Scroll's published list
  does not include, so it is not labelled and its deposits are not matched.
- Following these deposits to the other side needs those chains as account chains first.
