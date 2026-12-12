# 0039: TRX paid at TRC-10 token sales as transfers; TRX through Bancor exchanges stated as a gap

**Status:** Accepted (2026-12-11).

## Context
Reviewing the pre-VM result fix (2026-12-10) found two kinds of Tron system contract that move TRX
which neither the reader nor the verifier read (ROADMAP Phase 4, DATA_SOURCES.md "Not in the
history"):

- **`ParticipateAssetIssueContract`** (common in 2018): an account buys a TRC-10 token at its
  sale. java-tron's `ParticipateAssetIssueActuator` takes `amount` sun from the owner and adds it to
  `to_address`, and its `validate` refuses a `to_address` that is not the token's issuer ("The asset
  is not issued by …") or that is the owner. So this is a TRX transfer from the buyer to the issuer,
  as certain as a `TransferContract`. The tokens bought (TRC-10) are not traced.
- **The Bancor exchanges** (`ExchangeCreateContract`, `ExchangeInjectContract`,
  `ExchangeWithdrawContract`, `ExchangeTransactionContract`; 2018 to about 2020): a pool of two
  tokens, TRX (`"_"`) or TRC-10. Their actuators move TRX between the owner's balance and the pool,
  which is not an account: a creation pays both balances; an injection pays `quant` of the token it
  names and `exchange_inject_another_amount` of the other (recorded in the transaction info); a
  withdrawal receives `quant` and `exchange_withdraw_another_amount`; a sale pays `quant` and
  receives `exchange_received_amount` of the pair's other token.

Left out, a history replays the wrong balance at those addresses: TRX that left through a sale or an
exchange would be allocated to later outflows, and TRX that arrived from a pool would be missing,
so a trace could present a wrong allocation as fact.

Real examples (fixtures): SEED (token 1000001) bought for 1 TRX by `TDJwXv5…` from its issuer
`TGzz8gj…` (June 2018); Bancor exchange 1 (LuckyChipsCoin/TRX), created, traded and added to by
`TYMmLJe…` (October and November 2018).

Encodings found on the way: TronGrid's `/v1` account list writes an exchange contract's token ids
as the hex of their hex (`"3566"` for `"_"`) and its `raw_data_hex` is rebuilt from that, while the
node (`/wallet/gettransactionbyid`) gives the hex of the bytes (`"5f"`); a sale's `asset_name`
appears there as text. Tronscan's lists give a creation's ids in hex and a sale's as text (`"_"`);
its transaction view gives both as text and a sale's `exchange_received_amount` with the pair
(`exchange_info`), but not an injection's or a withdrawal's other amount.

## Decision
1. **A token sale's TRX is a native transfer** from the owner to `to_address` (the issuer), in
   histories, recent activity and transaction views, read and verified exactly as a
   `TransferContract`. Tronscan's row `amount` (the tokens bought) is never used: the TRX is
   `contractData.amount`.
2. **TRX through a Bancor exchange is stated, never transferred.** A native history page carries
   `unaddressed` movements (`ct_core::UnaddressedNative`: transaction, block, time, direction,
   amount, "Bancor exchange N"), for transactions the address sent. The reader takes them from the
   node's own answers (the transaction, its info, and `getexchangebyid` for the pair when the
   contract names a TRC-10 token), never from the account list's token ids. A pair of two TRC-10
   tokens moves no TRX and is not stated. No address is invented for a pool.
3. **The trace stops at an address whose native history (up to the as-of block) states one**,
   forward and backward, before the replay: "Not followed" with the amount, direction, exchange,
   transaction and block, because what the address held after it cannot be replayed from transfers.
   It is not placed or guessed (a pool is not an account, so there is nothing to follow). This is
   stricter than needed where the exchange happened after the traced funds left; it never presents
   an allocation that ignores the exchange.
4. **Verified from both second sources.** "Verify facts" checks each stated movement against what
   a source reads in its transaction (TronGrid's node, by the verifier's own requests and parsing;
   Tronscan's transaction view where it names the TRX side or a sale's received amount) and lists
   Tronscan's rows of exchange contracts in each native history window (the amount from the row
   where it names `"_"`, otherwise from the node): a stated movement no source holds, or one a
   source holds that the history lacks, is wrong; one no source can read is not verified. Token
   sales are checked as transfers by both sources' transaction views and Tronscan's lists.
5. **Cache migration 17** drops cached TRX histories and recent pages, and Tron transactions
   cached without transfers, which lack both.

## Consequences
- Addresses that bought tokens at 2018 sales replay correctly; issuers' histories now hold the
  TRX they were paid.
- Traces stop at addresses that used the Bancor exchanges, with the reason said, instead of
  replaying a balance that ignores them.
- Recorded traces (golden cases, the short-trace set) are unchanged: their pages are stored
  already read, and none holds either contract. The blind references need no change: they have
  no such pages.
- `chaintrail tron address` lists them as "pool" rows ("not an address; a trace stops here");
  the app's address page does not show them yet.
- Each exchange transaction in a history costs up to three node requests (transaction, info, pair
  once per exchange and page); they are rare.
