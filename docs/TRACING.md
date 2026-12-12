# Tracing methodology

What the engine does, how it decides, and how it reports uncertainty.
This document is the reference; code comments link back to the section that justifies them.
The app's "Why am I seeing this?" shows the same rules from `ct_trace::rules`, which names the
section of this document for each and prints the thresholds from the code's constants: a rule
changed here is changed there too (tests check the ids and the sections, not the wording).

## 1. What a trace produces

A trace starts from a **seed** (an address, a transaction, or a specific output/transfer)
and a **direction**:

- **Forward:** where did these funds go?
- **Backward:** where did these funds come from?

It produces:

1. **Leads:** endpoints the funds reached, each with entity, category, amount, share of
   the traced funds, time, the path taken, and a confidence.
2. **Funds at rest:** amounts still sitting in unidentified wallets (possible freeze or
   watch targets).
3. **Dead ends with reasons:** e.g. "entered Monero via swap service", "hop limit reached",
   "below value threshold". On Bitcoin, an amount below the threshold that reaches an address
   already known as an endpoint in the same trace (a label, or an address check already made)
   still counts toward that endpoint, e.g. a small test payment before the main deposit. No
   extra lookups are made for small amounts. On Ethereum and Tron every branch below the
   threshold is a small branch (§4.5).
4. **The graph:** every hop, for visual review.
5. **A record of what it was made with** (`data`): the app version, the data source, whether
   the local cache was used, the chain tip when the trace finished (nothing it read is in a
   later block; cached spend status can be up to the cache's lifetime older) and the label
   data: the SHA3-256 of every label pack file and one digest over all of them. Saved traces
   (ADR-0013) and every export carry it, so a trace says exactly which chain data and label
   data it reflects.

**As of a block.** A trace can be run as the chain stood at a block (`as_of_height`; a saved
trace re-run at its recorded tip): Bitcoin spends in later blocks, or not yet confirmed, are
treated as not made (the coin is "at rest as of block N", a fact as of that block); account
histories leave out every later movement. The seed must be confirmed at or below the block
(an account seed must be confirmed also without an as-of block, §4.5 rule 1).
What is not historical is said wherever the block is shown: address activity counts (the
busy-wallet check), contract checks and labels are those current when the trace runs.

## 2. Endpoints (where tracing stops)

| Category | How it's recognised |
|---|---|
| Exchange / custodial service | Label match; or behaviour (deposit sweeps, huge consolidation txs, very high counterparty count) |
| Token issuer | Label match (e.g. the owner of the USDT contract, read from the ledger): redeemed tokens end there, so the issuer can be asked for records |
| Mixer / tumbler | Label match (e.g. Tornado Cash pools); CoinJoin transaction patterns |
| Bridge | Known bridge contracts / deposit addresses; the deposit the bridge recorded is read, and its arrival on Arbitrum One, OP Mainnet or Base, from where a new trace continues; withdrawals from those rollups are followed to their finalization on Ethereum (§4.4) |
| DeFi protocol / DEX | Known contracts; for swaps, value continues in the output asset |
| Sanctioned | OFAC SDN list match |
| Darknet market, gambling, payment processor, wallet service | Label match |
| Swap service (instant exchanger) | Label match; behaviour |
| Funds at rest | Unspent / unmoved balance |

Wallets of **perpetrators** (labels of category ransomware, hack, scam, terrorist financing)
and of individuals are **not** endpoints: the funds are followed through them and the label
is listed as passed through. (A ransomware label on the first hop would otherwise end the
trace before the funds reach an exchange or a seizure.)

An endpoint found by **label** has the label's confidence. An endpoint found by
**behaviour** is reported as e.g. "likely exchange (unidentified)" with medium/low
confidence and the evidence.

### How tracing proceeds (implemented for Bitcoin)

- Branches are followed **largest amount first**, so a limited budget goes to the biggest
  flows; of equal amounts, the one whose key comes first as text: forward the coin
  (`txid:vout`, so output 10 of a transaction comes before its output 2), backward the
  transaction id. Limits: `--max-hops` (default 8), `--max-txs` (default 100), and a minimum
  branch size (default 0.1% of the traced amount, rounded down, at least 1,000 sats; for
  traces under 100,000 sats the floor is 1% of the amount, rounded down, and never under
  1 sat). A minimum larger than the traced amount, or a continuation share larger than the
  start, is refused rather than clipped.
- The **seed address is never treated as an endpoint**, also when funds come back to it later
  (change to itself): you chose to trace from it, even if it is busy or labelled (scam
  collection addresses often are), and forward no transaction it goes into is a service stop
  either: not its sweep together with many other addresses (a scammer gathering victims'
  payments looks the same; the note on the edge says both readings), nor a batch payout from
  it. Its label, if any, is listed. Traced from a **whole transaction** (either direction),
  the start addresses are its inputs' addresses (the sender's: change back to them is
  theirs): never endpoints, and never checked. Backward, a start transaction that is a
  service payout does stop: that is where the funds came from; a consolidation at the start
  does not (its inputs are; a service spend, many addresses paying several recipients, counts
  as a consolidation here). Tracing forward from a **whole transaction**, its outputs are
  where the funds went: each is checked like any other address (an output to a labelled
  exchange is an endpoint at hop 0).
- **Hops** are counted the same way in both directions: a lead is at most `max-hops`
  transactions away from the seed, not counting steps along a peel chain (§3.4). Each coin
  (backward: each transaction) keeps the shortest route by which the funds reached it, the
  one through the fewest transactions (of equally short ones, the first found), and its hop
  count and path always agree. Branches are followed largest first, so a coin can first
  arrive by a long route: one stopped at the hop limit is checked again at the end and
  followed if a shorter route reached it meanwhile. Forward, the change of a peel step adds
  no hop toward the limit and every other output adds one; backward, going back from a peel
  step whose traced outputs are all its change to the transactions that funded it adds none,
  and every other step back adds one.
- **Backward**, each traced output of a transaction is credited only with what it received,
  and a whole transaction traced back is drawn as the transaction itself. Funds from a
  CoinJoin or a service payout are drawn as coming from that transaction (not from one of
  its input addresses); funds entering a CoinJoin are drawn coin by coin. The traced outputs
  of one transaction waiting in the queue are one branch: its amount is their sum (it is
  ordered, and compared with the minimum, by that sum), and where it stops it gives one lead
  per traced output. An input's address is checked when its share is passed back (never a
  start address; a share under the minimum only against what is already known); a busy
  wallet there is the endpoint of that share.
- Small amounts that reach an address already known as an endpoint count toward it.
- Transactions fetched only to look at (the age of a consolidation's inputs, whether they
  came out of CoinJoins, who funded them, whether a payout's inputs are newly mined: the
  samples of §3.3 and §3.3a) do not use the trace's transaction budget. They have their own
  allowance: at most `max-txs` distinct transactions are read as samples. One already fetched
  to follow funds, or already read as a sample, costs nothing; one that could not be read is
  not counted (it is asked for again when next needed). The reverse does not hold: a
  transaction only sampled still needs the transaction budget when funds are followed into
  it, and is then fetched again and counted in `txs_examined`. For a consolidation or service
  spend (§3.3a), a sample past the allowance stops the branch as "not followed: budget" and
  one that cannot be read as "not followed: data error" (forward at the coin, backward at
  each traced output), except at the start (see "Data errors"); when several samples of one
  transaction fail, the first failure in reading order gives the stop reason. For a mining
  payout (§3.3) a sample that cannot be read means only that it is not a mining payout.
- **Accounting always balances:** leads + fees + small branches = the traced amount.
  Forward, fees go to "fees". In both directions what rounding loses (a few satoshis) is
  counted with fees too: shares are rounded down (section 5), so no coin is credited with
  more than it holds.
- Leads that stop because of limits or data errors are reported as **not followed**,
  separately from real endpoints. They and funds at rest are one lead per coin
  (`txid:vout`), so each can be continued, or frozen, exactly.
- Branches under the minimum are counted as "small branches"; the 200 largest are listed with
  their coin (`small_branches`), so they can be traced on their own. Each part under the
  minimum is a small branch of its own: forward one per queue entry (parts of a coin that met
  in the queue are one), backward one per traced output of the branch.
- Funds at rest in an **unconfirmed** transaction are an inference (Medium), not a fact: the
  transaction can still be replaced or dropped. Any lead whose route passes through an
  unconfirmed transaction is at most Medium and says so (in its evidence, or for a label in
  its title: "reached through an unconfirmed transaction").
- **Data errors are never silent.** An address check that fails, a transaction whose
  outputs exceed its inputs, a coin reported spent without its spending transaction, or
  any other bad answer stops that branch as "not followed: data error" with the reason; the
  report counts failed address checks. A check made to decide a transaction's shape (the
  age or origin of its inputs) that fails also stops the branch as a data error (past the
  samples' allowance, as "not followed: budget"): the verdict would otherwise rest on missing
  data. At the start (forward, a transaction whose verdict is at the start: the coin that
  first reaches it is exempt, or an input of it has a start address, exact rules step 10;
  backward, the start transaction when it is a consolidation or service spend) nothing is a
  service stop, so such a check cannot change where the funds go: the branch is followed
  anyway, but not silently. The report counts the transaction once
  (`start_input_checks_failed`), and its edges' note says what could not be checked and why
  (past the allowance, or the data source's error). A stop by you is not counted.
- **One verdict per transaction.** Whether a transaction is a service (sweep, payout) is
  decided once, so every traced input of a sweep gets the same answer. If any input comes
  from the start address, the start-address rules below apply to all of them. (Forward; when
  a sample fails away from the start, no verdict is kept, so the next part reaching the
  transaction tries again. Backward the shape's verdict is worked out each time a branch is
  taken from the queue, from the same samples.)
- **Limits limit requests too.** Once the transaction budget is used up, a coin is followed
  only if where it went is already known: its transaction's spends were already read, and it
  is unspent (as of the block) or the transaction spending it was already fetched to follow
  funds (one only sampled does not count). Otherwise only labels and earlier checks apply and
  it is "not followed: budget". This holds for a
  coin under the hop limit that is not continuing a peel chain with allowance left; a coin
  at the hop limit is still checked (its address, and where it went), so it is reported as
  an endpoint, at rest or "not followed: hop limit"; backward, inputs' addresses are checked
  as their shares are passed back. Of these lookups only address checks have a budget of
  their own (3 per transaction of the budget, and at least 50); past it only labels and
  checks already made are used (the address is otherwise followed as a plain one) and the
  report says how many were skipped. Reading where a coin went has no budget. Past 200
  branches cut by the budget, they are reported per transaction. Address activity counts
  are cached for 7 days (they only grow), so repeat traces need no lookups.
- **Stopping.** A running trace can be stopped: it reports what it found, and the branches
  still open are "not followed: trace stopped by you".
- A transaction with several traced inputs is processed once per input, so (forward) a coin
  can be reached again after it was followed: that later part goes the same way whatever
  its size (it is never filed as a separate small branch), and the parts of one transfer are
  reported as one flow when they also share the hop and the mixing (parts arriving by
  different routes stay separate flows). "The same way" is the coin's route (the shortest,
  above): a part that comes by a route through fewer transactions brings that route, and the
  hop limit and the peel-chain allowance apply to the route the part carries. So a later part
  that came by a shorter route counting more hops (one not along a peel chain) can stop at
  the hop limit where the first part, along the chain, went on. Backward there is no such
  exception: a branch reaching a transaction that was already taken from the queue is a new
  queue entry, compared with the minimum by its own amount (parts that meet while it waits
  are summed, as above).

### Labels during a trace

- A labelled address **stops** the trace if its category is an endpoint (see §2: not
  individuals or perpetrators) and its confidence is at least the stop level (Medium by
  default).
  Weaker labels are listed as "labelled addresses passed through" and tracing continues.
- An address on a sanctions list as an **individual** (OFAC "Individual" entries) is a
  person's wallet: it is followed through like a perpetrator's and shown as sanctions
  exposure. Sanctioned **entities** (exchanges, mixers, markets) stop the trace.
- An address labelled as a perpetrator or an individual is **followed through** whatever its
  activity: the busy-wallet check is not applied to it (the 2020 Twitter-hack scam address
  collected hundreds of victim payments and later dust, so it looks "busy").
- A consolidation or payout whose **input addresses are at least half such addresses** (a
  perpetrator label or a sanctioned individual, at the stop level or above) is that
  wallet's own transaction, not a service's: it is followed, and the edge says which label
  decided it. Fewer are customers' deposits at a service (§3.3a, "Listed holders").
- A service detected by **transaction shape** (deposit consolidation, batch payout) is
  **named** from labels on addresses of the same wallet: any labelled input of the
  transaction (common-input ownership), or, for consolidations, the address that received
  the swept funds (capped at Medium). The lead's confidence is the lower of the shape's and
  the label's, and its evidence includes the label's source link.
- A CoinJoin is named when a labelled mixer address (e.g. a coordinator fee address)
  appears in it.
- When several labels exist for an address, the strongest wins; at equal confidence a
  sanctions label is shown first, then the user's own labels.

### Exact rules for a Bitcoin trace

What follows is precise enough to recompute a Bitcoin report from the data the trace read
(ADR-0035 A.8). It assumes labels are off, as in the short-trace set; with labels, a label
that stops makes an endpoint wherever an address is checked below, titled by the label and
with its claim (see "Labels during a trace"). The heuristics are in §3, the arithmetic in §5,
facts and mixing in §6. Titles are given exactly because leads are told apart by them;
evidence texts and edge notes are explanations, not rules.

**The report.** `direction`; `seed` as text (`txid:vout` for one output, `txid → address` for
a payment, the txid for a whole transaction); `seed_amount`, the amount traced; `seed_outputs`;
`allocation` (`pro_rata`); `min_amount`; `config`, the settings as given; `leads`; `flows`;
`small_branches`; `labels_seen` (empty without labels); `stats`.

**The start.**
- The seed outputs: the chosen output; for a payment, every output paying the address, in
  output order; for a whole transaction, every output that is not an OP_RETURN and holds more
  than 0 sats, in output order. The amount is their sum, except backward from a whole
  transaction: the sum of all its outputs (an OP_RETURN's value included).
- As of a block, the seed transaction must be confirmed at or below it.
- A continuation follows `seed_share` sats (0, or more than the amount, is refused); otherwise
  the whole amount. Each seed output's traced part is its value × the traced amount ÷ the
  amount, rounded down, and what that leaves goes to the first. The trace starts mixed (§6)
  when the settings name the mixing an earlier trace found (`mixed_in`), or else when it
  follows less than the whole amount (mixed in the seed transaction). `seed_outputs` lists
  each with its value, its block time and its traced part.
- A whole transaction none of whose outputs outside OP_RETURN holds more than 0 sats (a burn,
  say: all its value paid to an OP_RETURN) has no seed outputs, so `seed_outputs` is empty and
  no listed output carries the amount (what is left has no first output to go to). Forward,
  its amount is 0. Backward, its amount is still the sum of all its outputs (the OP_RETURNs'
  values), and the transaction is traced back with that amount like any whole transaction (a
  burn is traced back to the coins that paid for it). An amount of 0 (forward always, backward
  when every output holds 0 sats) is refused under the default minimum, which is never under
  1 sat, and under any minimum above 0 (a minimum larger than the traced amount), as is every
  continuation share (0, or more than the amount); under a minimum of 0 it is traced: forward
  nothing is queued, so the report has no leads, flows or small branches and `txs_examined` is
  1 (the seed transaction); backward the transaction is the one branch, of 0 sats, taken by
  the rules below like any other.
- Start addresses: from one output or a payment, the seed outputs' addresses; from a whole
  transaction, its input addresses.
- Forward, every seed output is a coin of its own: hop 0, counted hops 0, path [seed
  transaction], not on a peel chain, mixed as the start is. Backward, the seed transaction is
  one branch at hop 0, path [seed transaction], whose traced outputs are the seed outputs with
  their traced parts, or, from a whole transaction, the transaction itself with the whole
  amount.
- A coin is *exempt* (never an endpoint; forward, no shape of a transaction it goes into is a
  service stop, step 10) when it is a seed output of a trace from one output or a payment, or
  its address is a start address.

**Order of work.**
- The queue holds coins (forward) or branches, a transaction with its traced outputs
  (backward). The entry with the largest amount is taken first (backward: the sum of its
  traced outputs); of equal amounts, the one whose key (`txid:vout`; backward the txid) comes
  first as text.
- A part reaching a coin (a transaction) that is already in the queue joins that entry: the
  amounts add (backward per traced output; a new traced output comes after those already
  there); the entry is mixed as the first part that came mixed was (§6); and it takes the
  new part's route if that is through fewer transactions. The entry's peel-chain flag is that
  of the part that made the entry; parts joining it do not change it.
- Routes: for every coin (transaction) the trace remembers the route through the fewest
  transactions by which any part reached it, with its counted hops and its path (of equally
  short ones, the first found), also after the coin was followed. A part that reaches it by as
  many or more transactions takes the remembered route; one with fewer keeps its own, which is
  remembered from then on.
- Parts held at the hop limit wait until the queue is empty. Then, in the order they were
  held, each whose coin (transaction) now has a remembered route through fewer transactions
  than the part's, with counted hops under the limit, is queued again with that route; each
  other one is "not followed: hop limit". If any was queued again, work goes on; otherwise the
  trace is done.
- Within one step, new parts are queued forward in output order (from a CoinJoin only the
  matched change), backward in input order (from a CoinJoin, the matched changes in the order
  of the traced outputs). Flows and leads are recorded in the order they arise.

**Forward: one coin.** When a coin is taken from the queue, the first of these that applies
decides:
1. *Small.* Its amount is under the minimum and no part of this coin got past this step
   before: if it is not exempt and its address is already known as an endpoint (an earlier
   address check found a busy wallet), it is that endpoint's lead; otherwise a small branch.
   A coin at or above the minimum, or a later part of a coin that got past this step before,
   goes on whatever its size.
2. *Budget used up* (the transactions fetched to follow funds, the seed included and
   peel-chain steps not, number at least `max-txs`): if the coin's counted hops are under the
   limit, it is not on a peel chain with chain steps left, and where it went is not known (as
   in "Limits limit requests too"): a known endpoint as in step 1, else "not followed: budget".
3. *Address.* Unless the coin is exempt or has no address, its address is checked (§3.3a, busy
   address; the address-check budget applies): an endpoint ends the coin; a failed check is
   "not followed: data error" (a failed address is not looked up again: it fails the same way).
   With address checks off (`check_addresses` false in the settings) no address is looked up,
   counted or skipped, in either direction: only labels apply, here and wherever "what is
   already known" is used (steps 1 and 2, backward step 8), so without labels no address is
   ever an endpoint.
4. *Spend.* The spends of all outputs of the coin's transaction are read at once, the first
   time one is needed. As of a block, a spend in a later block, or not confirmed, is not made.
   No answer for this output, or "spent" without the spending transaction: "not followed: data
   error".
5. *Unspent:* funds at rest.
6. *Hop limit.* Counted hops at least `max-hops`: held (above).
7. *Fetch.* "Fetched" here means fetched to follow funds: a transaction only sampled (§2,
   "Transactions fetched only to look at") is not, so it is fetched again and counts in
   `txs_examined`. The spending transaction is a peel-chain step when the coin is on a peel
   chain, the transaction was not fetched yet and fewer than `max_chain_steps` (default
   `MAX_CHAIN_TXS`, 250) steps were; otherwise it needs the budget, unless it was fetched
   already; without it, "not followed: budget". A failed fetch: "not followed: data error".
   The coin's parts beyond are at hop + 1, with this transaction added to the path.
8. *Inconsistent:* not newly mined and paying out more than its inputs: "not followed: data
   error" at the coin.
9. *CoinJoin* (§3.3, any kind and level): the coin's matched change, if any, is queued as a
   coin (counted hops + 1, not on a peel chain, mixed in the CoinJoin unless already mixed);
   the rest, if more than 0, is the CoinJoin's lead.
10. *Service:* the transaction's verdict (§3.3a) is a service: the whole coin is the
    service's lead. The verdict is computed once per transaction, by the first part that
    reaches this step there, and every later part gets the same. It is *at the start* when
    that part's coin is exempt or any input of the transaction has a start address. At the
    start no shape is a service stop: a consolidation, a service spend and a batch payout
    are all followed (step 11), with the shape's note on the edges (or a one-owner rule's,
    §3.3a). Away from the start, a consolidation, service spend or batch payout at or above
    the stop level for which no one-owner rule holds is a service. The one-owner rules'
    samples are read in both cases (§3.3a). A sample that cannot be read stops the coin away
    from the start ("not followed: budget" or "data error", by the first failure, as in "How
    tracing proceeds") and keeps no verdict, so the next part reaching the transaction
    computes it again; at the start the verdict is kept, the transaction is counted once in
    `start_input_checks_failed` and its edges' note says what could not be checked.
11. *Ordinary.* The coin's amount is shared over the outputs (§5). Each output whose part is
    more than 0 is queued as a coin: its address, hop + 1, the path, the transaction's mixing
    (§6); counted hops + 1, except the change of a peel step (§3.4), which adds none and is on
    the peel chain. In a High Whirlpool Tx0 (§3.3) the premix outputs are not queued: their
    parts together are the Tx0's lead. The fee total follows the transaction's rounding loss
    (§5).

**Backward: one branch.** When a branch is taken from the queue, the first of these that
applies decides:
1. *Small:* its amount under the minimum: each traced output is a small branch. (Its
   addresses were looked at when the shares were passed back.)
2. *Hop limit:* counted hops at least `max-hops`: held (above), nothing fetched.
3. *Fetch* as forward step 7 (a peel-chain step when the branch is on a peel chain); without
   the budget, each traced output is "not followed: budget"; a failed fetch, "not followed:
   data error" at each.
4. *Inconsistent:* "not followed: data error" at each traced output.
5. *Newly mined:* each traced output is newly mined.
6. *CoinJoin* (§3.3): each traced output matched as a participant's change is traced back
   through that participant's input with its whole traced amount: the input's address is
   checked as any input's (step 8), and if it is not an endpoint the input's coin is queued as
   a branch at its funding transaction (hop + 1, counted hops + 1, not on a peel chain, mixed
   in the CoinJoin unless already mixed). The other traced outputs, if they hold more than 0,
   are the CoinJoin's lead.
7. *Service:* the shape (§3.3a) is a consolidation, service spend or batch payout at or above
   the stop level for which no one-owner rule holds, and this is not the start transaction
   (hop 0) as a consolidation or service spend; a batch payout at the start stops: one lead
   at the transaction for the whole branch, a mining pool payout when §3.3's rule holds (batch
   payouts only), else a service. Backward nothing is kept per transaction: this is worked out
   each time a branch is taken from the queue (samples already read cost nothing again). The
   one-owner rules' samples are read also at the start transaction (§3.3a). A sample that
   cannot be read makes each traced output "not followed" (budget or data error, by the first
   failure), except at the start transaction as a consolidation or service spend, which is
   followed (step 8), counted in `start_input_checks_failed`, with a note on its edges.
8. *Ordinary.* The traced outputs, in the order they joined the branch, are shared over the
   inputs (§5); an input's share is the sum of what they raise it by; the fee total follows
   the transaction's rounding loss. Then for each input in input order whose share is more than
   0: a start address is passed back unchecked; a share at or above the minimum has its address
   checked (an endpoint is that share's lead; a failed check is "not followed: data error" at
   the input's coin); a smaller share is looked up only against what is known. Unless it ended
   there, the share is queued as a branch at the input's funding transaction (the one that
   created the input's coin), whose traced output is that coin: hop + 1, path + the funding
   transaction, the transaction's mixing (§6); counted hops + 1, unless the branch goes back
   along a peel chain (§3.4), then + 0 and on the chain.

**Leads.** Kinds as in the report: `endpoint`, `at_rest`, `mined`, `unexplored` (not followed)
with its stop reason (`hop_limit`, `budget`, `error` with the reason, `stopped`).

| Lead | Kind | Title | Category | Address | Transaction; output | Hops; path | Claim before mixing |
|---|---|---|---|---|---|---|---|
| Busy wallet (forward at a coin, backward at an input) | endpoint | Likely service (busy wallet) | unknown service | the address | forward the coin's transaction, backward the input's funding transaction; none | forward the coin's; backward the branch's + 1, path + funding transaction | inference, Medium or High (§3.3a) |
| Funds at rest | at_rest | Funds at rest (unspent); as of a block: Funds at rest (unspent as of block N); a coin not confirmed: Funds at rest (unconfirmed) | none | the coin's | the coin | the coin's | fact; not confirmed: Medium inference |
| Not followed at a coin (forward) or an input (backward) | unexplored | Not followed: hop limit reached / transaction budget used up / data error (reason) / trace stopped by you | none | the coin's | the coin | forward the coin's; at an input as a busy wallet there | fact |
| Not followed at a branch's traced outputs (backward), one each | unexplored | as above | none | the output's | the transaction; the output (none for a whole transaction) | the branch's | fact |
| CoinJoin, forward | endpoint | Likely mixed in ‹kind› | mixer | none | the CoinJoin | the coin's + 1, path + CoinJoin | inference, the kind's level |
| High Whirlpool Tx0, forward | endpoint | Likely entering Whirlpool: ‹N› premix outputs (‹pool› BTC pool) | mixer | none | the Tx0 | the coin's + 1, path + Tx0 | inference, High |
| Service, forward | endpoint | Likely service: deposit swept together with ‹N − 1› other addresses (a consolidation or service spend of N distinct input addresses); Likely service: wallet paid out in a batch payout to ‹N› addresses | unknown service | the coin's | the service's transaction | the coin's + 1, path + it | inference, the shape's level |
| Newly mined, backward (one per traced output, merged by place as below) | mined | Newly mined coins (block ‹height›) | none | the output's | the coinbase; the output | the branch's | fact |
| CoinJoin, backward | endpoint | Likely came out of ‹kind› | mixer | none | the CoinJoin | the branch's | inference, the kind's level |
| Mining pool payout, backward | endpoint | Likely mining pool payout: newly mined coins | mining pool | none | the payout | the branch's | inference, High or Medium (§3.3) |
| Service, backward | endpoint | Likely service: funds sent in a ‹shape› | unknown service | none | the transaction | the branch's | inference, the shape's level |

‹kind› is one of "Whirlpool-style CoinJoin", "WabiSabi CoinJoin (Wasabi-style)", "CoinJoin
(equal-output pattern)", "chip split (ChipMixer-style)". ‹shape› is "consolidation of N
addresses", "N addresses spent together to M recipients" (a service spend, more than two
recipients) or "batch payout to N addresses". In the Tx0's title ‹N› is the number of its
premix outputs, every output at the premix value (§3.3), whatever part each got; ‹pool› is in
BTC without trailing zeros (0.001, 0.01, 0.05, 0.5).
- *Data error reasons* (the text in "Not followed: data error (‹reason›)", which is part of
  the title and so decides which parts merge). Found by the trace itself: "transaction ‹txid›
  pays out more than its inputs: inconsistent data" (forward step 8, backward step 4) and "the
  data source reports this coin spent without the spending transaction" (forward step 4).
  From a failed request, the data source's error message as given (in a replay, as recorded),
  with "address check failed: " before it for an address check and "could not check this
  transaction's inputs: " before it for a sample; a failed fetch of a transaction or of a
  coin's spends has the message alone (a spends answer without this output: "unexpected
  response from ‹the data source's name›: no spend record for ‹txid›:‹output›"). A stop by
  you is never a data error.
- *Claims.* A fact is `Fact`. An inference names its heuristic, fixed per lead: a busy wallet
  `service.busy_address`; a CoinJoin `coinjoin`; a High Tx0 `coinjoin.whirlpool_tx0`; a service
  by shape `service.tx_shape`; a mining pool payout `service.mining_payout`; funds at rest in
  an unconfirmed coin, or a fact made an inference by an unconfirmed route, `unconfirmed`; a
  fact made an inference by mixing `allocation.pro_rata` (§6). (With labels, a label's own
  claim, or `label.same_wallet` for a service named from a label.) The level is a rule (the
  table, §6); the evidence texts are explanations.
- *Amount:* what the part brings. A forward CoinJoin's lead gets the coin's amount less its
  matched change; a service's lead the whole coin (forward) or branch (backward); a Tx0's the
  premix outputs' parts; a backward CoinJoin's the traced outputs that are not matched
  change; a lead at an input, the input's share.
- *Time* (`first_time`): forward, the block time of the coin's transaction for a lead at a
  coin, of the CoinJoin, Tx0 or service transaction for a lead there; backward, of the
  transaction taken from the queue (none for "not followed" at its traced outputs). Merged
  parts keep the earliest; none for a transaction not confirmed.
- *Path:* the route's transactions from the seed, as in the table; `hops` is the route's
  number of transactions after the seed, peel steps included.
- *Via:* forward, the address of the coin being followed (none if it has none), for every
  lead. Backward: at an input, the input's address; at a traced output, that output's
  address; at a transaction (CoinJoin, service, mining pool payout), the address of the
  largest traced output the lead stands for (of equal ones the last in the order they joined
  the branch; none if it has no address); for a CoinJoin, only the outputs that came out of
  the mix count.
- *Mixing* (`mixed_in`, §6): forward, the coin's for a lead at the coin and for a CoinJoin's
  or a service's lead; a Tx0's lead takes the Tx0's (the coin's, or the Tx0 when it mixes).
  Backward, the branch's for a lead at the transaction or at its traced outputs; at an input,
  the transaction's (the branch's, or this transaction when it mixes); at a CoinJoin
  participant's input, the branch's, else the CoinJoin.
- *One lead per kind and place.* Parts make one lead when they share the kind (and stop
  reason), the place (the address, else the transaction), the title and, for funds at rest
  and branches not followed, the coin. The amounts add. The lead keeps the route (hops, path,
  transaction, via) of the first part, until a part with strictly fewer hops brings its own;
  its output stays the first part's (so two traced outputs of one coinbase paying one address
  make one newly mined lead, at the first one's output). It is mixed as its first part was; a
  later mixed part makes an unmixed lead mixed (§6). The time is the earliest; the claim
  otherwise stays the first part's.
- *Past 200 parts cut by the budget* (every "not followed: budget" counts, also a coin's
  later parts and a failed sample's), each further one is filed without address and output,
  so they make one lead per transaction.
- *Order:* largest amount first, then fewer hops, then the order the leads were first made.
- *Two passes at the end.* A lead whose path holds a transaction the trace fetched to follow
  funds (not one only sampled) that is not confirmed (the first such on the path is named): a
  fact becomes a Medium inference ("unconfirmed"), an inference is at most Medium, a label's
  title says "(reached through an unconfirmed transaction)"; the lead's confidence is at most
  Medium. This holds for every lead, funds at rest in an unconfirmed coin included: the coin's
  own transaction is on its path (last), so when an earlier transaction on the path is not
  confirmed either, the evidence names that earlier one as well as the coin's own (if the
  earlier one is dropped or replaced, the coin's transaction goes with it); when the coin's
  own transaction is the first not confirmed, the evidence already names it, once. Then a
  mixed lead whose mixing transaction is neither on its path, nor its own transaction, nor
  the mixing the trace started with, says in its evidence that the mixing happened on another
  route.

**Flows** (`flows`, the graph's edges). Forward, an ordinary transaction gives one edge per
output whose part is more than 0 (a High Tx0's premix outputs excepted), in output order:
from the coin (its address and `txid:vout`) to the output, its part, role "change" with the
guess's level when it is the change found at Medium or more (§3.2), else "payment"; `peel`
when the transaction is a peel step; the transaction's mixing. A High Tx0's premix parts, if
more than 0, then give one "payment" edge to the transaction itself (no address; the coin is
the txid), also with the transaction's mixing (not `peel`). A CoinJoin gives the matched
change's edge first (role "change", High, mixed in the CoinJoin unless already mixed; it is
recorded, and its coin queued, even when its part is 0), then, if the rest is more than 0,
one "payment" edge into the CoinJoin itself with the coin's mixing. A service gives none.
Backward, an ordinary transaction gives, for each traced output in the order it joined and
each input in input order with an increase more than 0, a "source" edge from the input to
the output (a whole-transaction seed's output is the transaction itself), `peel` when the
branch goes along a peel chain. A CoinJoin gives each matched change's edge from the
participant's input (mixed in the CoinJoin unless already mixed), then, if the other traced
outputs hold more than 0 together, one edge from the transaction to each of them (also one of
0 sats), with the branch's mixing; a service or mining payout one edge from the transaction to
each traced output (also one of 0 sats; not to the transaction itself), with the branch's
mixing; newly mined coins none. Every edge carries its transaction, the hop (forward the new
coins' hop; backward the branch's), its block time and a note (for an ordinary transaction:
the channel close, else the verdict's note, else its shape when it has one). Edges that agree
on transaction, from and to (coin and address), hop and mixing are one edge: their amounts
add, in the order first made, with the first's role, peel flag, note and time.
A "change" edge's role also carries `evidence`, what picked the output: the signals of §3.2
that voted for it or, in a CoinJoin, how the change was matched by amount (§3.3). Like the
other evidence texts it is an explanation, not a rule (the app's "Why am I seeing this?"
shows it); a report saved before it was recorded has none.

**Small branches.** Forward, one per coin taken from the queue at step 1: the coin, its
address, amount, hop and mixing. Backward, one per traced output of a branch at step 1: the
transaction, the output, its address and amount, the branch's hop and mixing. Listed largest
first, then by fewer hops, then in the order found; the first 200 are listed, all are counted
in `below_threshold`.

**Counts** (`stats`). `txs_examined`: distinct transactions fetched to follow funds (the seed
and peel-chain steps included; samples not). `addresses_checked`: address lookups made,
failed ones included. `fees` (§5). `below_threshold`. `peel_steps`: forward, each part going
through a peel step; backward, each branch going back along a peel chain. `budget_exhausted`:
some lead is "not followed: budget". `address_checks_failed`: lookups that failed (not a stop
by you). `address_checks_skipped`: each time an address not checked yet was to be checked past
the address-check budget. `chain_txs`: peel-chain steps fetched. `start_input_checks_failed`
("Data errors are never silent").

## 3. Bitcoin (UTXO) heuristics

Each heuristic returns a score in `[0,1]` and evidence text. Scores combine into a
confidence level: Certain / High / Medium / Low.

### 3.1 Common-input ownership (clustering)
Inputs spent together in one transaction are usually controlled by one wallet.
**Disabled** for transactions that look like CoinJoins (3.3), because applying it there
merges unrelated people (the "supercluster" failure).
Reference: Meiklejohn et al., *A Fistful of Bitcoins*, IMC 2013.

### 3.2 Change detection
For a payment with two or more outputs, which output returns to the sender? Each signal
votes for one output; votes for the same output combine (noisy-OR), votes for different
outputs cancel (`best × (1 − runner-up)`), so conflicts end up Low.

| Signal | Weight | Rule |
|---|---|---|
| Address reuse | 0.95 | Exactly one output pays an address that is also an input's address |
| Script type | 0.70 | Every input's script type is known and the same, and exactly one output has it |
| Round payment | 0.65 | Exactly one output is not round (at most 2 trailing zeros in sats; 0 sats counts as not round), every other is round (more than 0 sats and at least 4 trailing zeros) |
| Optimal change | 0.55 | At least 2 inputs, and exactly one output is smaller than the smallest input |

Change is guessed only for a transaction that is not newly mined and that meets none of the
rules of the four CoinJoin kinds of §3.3. Those rules are tested on the transaction itself,
whatever kind §3.3 then gives it: a Whirlpool Tx0 can have change, but a Tx0 that also meets
a CoinJoin kind's rule gets no guess (its outputs are then all "payment" edges). The guess
looks at the outputs that are not OP_RETURN, and only when there are at least two of those.
An OP_RETURN output holds no value: it is never change, a recipient, or a part of a split.

Score → confidence: ≥ 0.85 High, ≥ 0.6 Medium, else Low (not followed as "same owner").
With these weights that comes to an exact rule. When the signals that fire point at two or
more different outputs, the guess is always Low. When they all point at one output, it is
High if address reuse is among them, or script type with round payment or with optimal
change; Medium for script type alone, round payment alone, or round payment with optimal
change; Low for optimal change alone. Only a guess of Medium or more is used: it names the
"change" edge (§2, flows) and can make a peel step (§3.4); a Low guess changes nothing.
Fresh-address and fiat-round signals were considered and not adopted (ADR-0038: fresh address
measured on stored transactions with known change added no reliable guess; fiat-round is noise
at daily price resolution). Weights are initial values to be calibrated.

Reference: Kappos et al., *How to Peel a Million*, USENIX Security 2022.

### 3.3 CoinJoin detection
| Kind | Rule | Confidence |
|---|---|---|
| Whirlpool-style | 5–8 inputs, same number of outputs, all outputs equal; inputs from 2+ addresses, every output to its own address | High |
| WabiSabi (Wasabi 2.x) | ≥ 50 inputs and outputs, ≥ 50% of outputs are standard denominations (2ⁿ, 3ⁿ, 2·3ⁿ, 10ⁿ, 2·10ⁿ, 5·10ⁿ sats ≥ 5,000); inputs from 25+ addresses; at least 90% of all outputs to distinct addresses | High |
| Chip split (ChipMixer-style) | ≥ 5 outputs of one value 2ᵏ × 0.001 BTC (0.001 to 8.192 BTC), nothing else but at most one small remainder (under a tenth of that value), inputs from 2+ addresses | Medium |
| Generic (JoinMarket, Wasabi 1.x etc.) | ≥ 3 equal outputs, at least as many inputs but at most 6 per equal output, inputs from 2+ addresses, ≤ one change per mixed output plus one coordinator fee (outputs at any repeated value count as mixed: Wasabi 1.x pays several levels v, ~2v, ~4v…) | Medium (High with ≥ 5 equal) |

**Exact rules.** Only a transaction that is not newly mined, with at least 2 inputs and at
least 2 outputs that are not OP_RETURN, can be a CoinJoin; "outputs" below are those. The
equal value *e* is the value most outputs have (of equally common values, the larger); its
count is how many outputs have it. Counting distinct input addresses here, an input without an
address counts as one of its own; counting distinct output places, an output without an
address is a place of its own. "At least 90% distinct" means distinct places × 10 ≥ outputs ×
9. The kinds are tried in the order below, and the first that matches decides:
1. Whirlpool-style: 5 to 8 inputs; as many outputs as inputs, all of value *e*; inputs from at
   least 2 distinct addresses; every output to a distinct place.
2. WabiSabi: at least 50 inputs and 50 outputs; at least half of the outputs at a standard
   denomination (a value of at least 5,000 sats that is 2ⁿ, 3ⁿ, 2·3ⁿ, 10ⁿ, 2·10ⁿ or 5·10ⁿ);
   inputs from at least 25 distinct addresses; at least 90% of all outputs to distinct places.
3. Chip split: at least 5 outputs of value *e*; *e* is 2ᵏ × 100,000 sats for k from 0 to 13;
   at most one other output, and every other output is under *e* ÷ 10 (rounded down); inputs
   from at least 2 distinct addresses; at least 90% of the outputs of *e* to distinct places.
4. Generic: at least 3 outputs of *e*, and *e* more than 0; at least as many inputs as outputs
   of *e*, and at most 6 inputs per output of *e*; inputs from at least 2 distinct addresses;
   the outputs at a repeated value (every value at least two outputs have, *e* included) count
   as mixed, and there are at most twice as many outputs as mixed ones, plus one; the outputs
   of *e* go to at least 3 distinct places, at least 90% distinct. High with at least 5
   outputs of *e*, else Medium. The one more output allows a coordinator's fee when every
   participant also takes change: a Wasabi 1.x round pays its coordinator in one output (the
   committed fixture `coinjoin_wasabi1_161out`, 253d7fce…, pays 1,769,757 sats to its fee
   address beside its 113 mixed outputs). Neither committed fixture reaches the bound: the
   Wasabi 1.x round has 161 outputs of the 227 allowed (113 mixed), the JoinMarket round 21
   of the 23 allowed (11 mixed, all of *e*); JoinMarket has no coordinator's fee.

**The kind of a transaction** is decided once, in this order: newly mined; Whirlpool Tx0 (at
either level); CoinJoin (the kinds above); consolidation or service spend (§3.3a); batch
payout (§3.3a); otherwise ordinary. A CoinJoin of any kind and level stops the branch
(whatever the stop level): forward its lead is "Likely mixed in ‹kind›", backward "Likely
came out of ‹kind›" (§2, exact rules), both an inference at the kind's level. Everything
in a trace goes by this kind, with one exception: change detection (§3.2, and through it
the change edge and the peel step of §3.4) tests the CoinJoin kinds' rules on the transaction
itself, so a Tx0 that also meets one gets no change guess.

**Lightning channels.** A transaction whose single input spends a 2-of-2 multisig (from its
witness script) and that is a commitment transaction (BOLT 3 locktime and sequence markers)
or pays at most two outputs is a likely channel close. While a channel is open, payments move
off-chain, so the balances its close pays are not the coins that went in: from the close on,
amounts are allocations (Medium) and the edge says why. Other 2-of-2 wallets exist, so this
is a likelihood, not a fact; funding outputs are only recognised when they are spent.
Exactly: the input's witness script, as the data source prints it, is seven items separated
by runs of whitespace (one or more whitespace characters in a row, as Unicode counts them:
spaces, tabs, line breaks and the like, make one separator; whitespace at the start or the end
is ignored, so no item is ever empty),
`OP_PUSHNUM_2 OP_PUSHBYTES_33 ‹key› OP_PUSHBYTES_33 ‹key› OP_PUSHNUM_2 OP_CHECKMULTISIG`:
the first, second, fourth, sixth and seventh items are exactly those words, and the two ‹key›
items (the third and the fifth) are not examined at all, whatever their length or characters.
The data source prints the 33 bytes an `OP_PUSHBYTES_33` pushes as 66 hex characters, so in
real data each ‹key› is a 33-byte key; the rule does not check that again, and an item of
another length in its place does not stop the match. It is a force close when the
transaction's locktime has 0x20 as its top byte and the input's sequence 0x80 as its top
byte, else a mutual close when it has at most two outputs that are not OP_RETURN. A channel
close followed as an ordinary transaction mixes, in both directions (§6).

**Mining pool payouts.** Traced back, a batch payout whose sampled inputs (up to five, the
largest) are all newly mined coins (coinbase outputs) is a mining pool paying its miners:
the lead is "Likely mining pool payout: newly mined coins" with the blocks as evidence, not
an unnamed service. It is High only if the sampled inputs hold at least 50% of the input
value (`MINED_HIGH_COVERAGE_PCT`); otherwise Medium, and the evidence gives the share
checked. Exactly: only a batch payout that is a service stop backward (§3.3a) is looked at.
The sampled transactions are those that created its largest inputs: inputs by value, largest
first (equal values in input order), up to five distinct transactions (the same sample as
§3.3a's). They are read in that order. If one is not newly mined, or one cannot be read
(past the samples' allowance or a data error, §2), it is not a mining payout, and the rest are
not read. Otherwise it is one when there are at least two sampled transactions, or as many as
the payout has inputs (counted one by one). A sample that cannot be read here stops nothing
and is not counted (not in `start_input_checks_failed` either). The share checked is the
value of all the payout's inputs created by the sampled transactions, as a whole percentage
of its input value, rounded down. If it is not a mining payout, the lead is the plain service
payout; nothing else changes. Forward, a payout is a service as usual.

**Change in a CoinJoin.** In rounds with a single equal amount *e* (JoinMarket style), a
participant's change is identified by arithmetic: for an input of value *v*, exactly one
output of value *v − e* give or take the fees (at most 1% of *e*, or 10,000 sats) that no
other input also matches. Forward, that part of the traced coin is followed as change and only
the rest is the mixer lead; backward, a traced change output is traced back through its own
input, whose address is checked like any other input's (an exchange paying into the round
is an endpoint). Amounts after that are inferences (Medium), since identifying the change is. Rounds
with several mixing levels (Wasabi 1.x) are not matched.
Exactly:
- Only rounds of the generic kind in which exactly one value is repeated (every other output
  value is unique) are matched. The candidates are the outputs whose value no other output
  has. The tolerance is the larger of *e* ÷ 100 (rounded down) and 10,000 sats.
- For each input of value *v* greater than *e*, the candidates within the tolerance of *v − e*
  (either side) are its matches. An input with exactly one match is paired with it, unless
  another input also has that output among its matches (whether or not it was that input's
  only one).
- Forward, the change's part is the traced coin's amount so far × the change's value ÷ the
  input's value, rounded down, kept per input as in §5 (a later part of the coin passes on
  only what it raises that by); the rest of the coin, rounding included, is the mixer lead,
  and nothing goes to fees. The edge to the change is High (the match is arithmetic and
  unique); the change and everything after it are mixed in the CoinJoin (allocations, §6),
  since identifying it is an inference.
- Backward, a traced change output passes its whole traced amount back to its participant's
  input (no split, nothing to fees), drawn as a "source" edge from that input, mixed in the
  CoinJoin; the input's address is checked as any input's (§2, exact rules); the CoinJoin's
  lead is the rest.

A **Whirlpool Tx0** (one wallet preparing coins: ≥ 2 equal "premix" outputs above a pool
amount — 0.001, 0.01, 0.05 or 0.5 BTC — by at most 5% for fees, never exactly the pool
amount, an OP_RETURN, and at most 3 other outputs for the coordinator fee and change) is not
a CoinJoin and not a batch payout. It is High only when an output equals the coordinator's
fee for the pool (5% of the pool, or half that with a discount code) and it was confirmed
before 24 April 2024, when the Samourai coordinator was shut down; otherwise Medium.
Forward, a High Tx0's premix outputs become one mixer lead "Likely entering Whirlpool"; its
change and fee outputs are followed as usual. A Medium one is followed like any
transaction: if its outputs do enter Whirlpool, the mix is recognised one hop later.
Backward it is an ordinary transaction (one owner).
Exactly: not newly mined, at least one input, exactly one OP_RETURN output. Among the other
outputs the premix value is the value most have (of equally common values, the larger): at
least 2 outputs have it, and at most 3 outputs have another value. The pool is the first of
100,000, 1,000,000, 5,000,000 and 50,000,000 sats that the premix value exceeds by at most 5%
of the pool (premix > pool and premix ≤ pool + pool × 5 ÷ 100). Every premix output goes to
an address of its own (an output without an address rules it out). High when some output is
worth exactly pool ÷ 20 or pool ÷ 40 and the Tx0 is confirmed in a block whose time is
before 1,713,916,800 (24 April 2024, 00:00 UTC); otherwise Medium. Forward through a High
Tx0, the premix outputs' parts (§5) are added into one lead at the Tx0 ("Likely entering
Whirlpool: ‹N› premix outputs (‹pool› BTC pool)", High, mixed as the Tx0 is, §6) with one
edge from each traced coin into the Tx0; its other outputs are followed as usual.

In every kind, the equal outputs must go to separate addresses (at least 90% distinct; all
of them in a Whirlpool-style round; for WabiSabi, 90% of all outputs):
equal outputs paid to one address are one owner splitting or consolidating funds (seen in
the WannaCry cash-out: 727 inputs into 6 × 500 BTC to one address). Exchange batch payouts
(few inputs, many outputs) and consolidations are explicitly not CoinJoins. Titles of
CoinJoin leads say "Likely mixed in …": the pattern is strong evidence, not proof. A CoinJoin is an endpoint of type *mixer* unless demixing (later phase) gives a
high-confidence link.

### 3.3a Service detection by behaviour
| Signal | Low (noted, trace continues) | Medium (stops) | High (stops) |
|---|---|---|---|
| Consolidation: ≤ 2 recipients (distinct output addresses), many distinct input addresses | ≥ 20 | ≥ 50 | — |
| Service spend: more recipients, but at least 5 distinct input addresses per recipient (a hot wallet sweeping deposits while paying out) | ≥ 20 | ≥ 50 | — |
| Batch payout: many distinct output addresses, fewer inputs | ≥ 20 | ≥ 50 | ≥ 100 |
| Busy address: transactions and spent outputs | — | ≥ 1,000 and ≥ 100 | ≥ 10,000 and ≥ 1,000 |

**Exact rules for the shapes.** Counted over the outputs that are not OP_RETURN: the
recipients are the distinct output addresses plus each output without an address; the distinct
input addresses leave out inputs without an address. A transaction with at least 20 distinct
input addresses is a consolidation when it has at most 2 recipients, or recipients × 5 ≤
distinct input addresses (a service spend; the same shape, described as "N addresses spent
together to M recipients" when M is more than 2); Medium from 50 distinct input addresses,
else Low. Otherwise it is a batch payout when it has at least 20 distinct output addresses
(outputs without an address not counted) and fewer inputs (counted one by one) than that;
High from 100, Medium from 50, else Low. A shape stops the branch as a service only when its
level is at least the stop level (Medium by default) and none of the one-owner rules below
holds, and not at the start (forward no shape is a service stop at the start; backward only a
consolidation or service spend at the start transaction is exempt, a batch payout there
stops: §2); a lower level only adds the shape to the edge's note. The busy-address rule needs
both counts: High with at least 10,000 transactions and 1,000 spent outputs, else Medium with
at least 1,000 and 100, and it stops only at or above the stop level.

**The one-owner rules** are tried for every consolidation or service spend at or above the
stop level, in this order: post-mix, dormancy, regathering. The first that holds decides that
it is followed, with its note on the edge; the rules after it are not tried, and their
samples are not read. They look at the same sample: the transactions that created its largest
inputs (inputs by value, largest first, equal values in input order; up to five distinct
transactions). Post-mix reads it only when the consolidation has at least 5 inputs, at least
80% of them (by count) at a standard denomination (§3.3); dormancy only when the
consolidation is confirmed; regathering only when it has exactly two outputs, one of them a
chosen amount. They are tried, and their samples read, at the start too (§2), where the
transaction is followed whatever they find: there only the edge's note depends on them (and,
if a sample cannot be read, the start count of §2), but the samples read there count against
the samples' allowance (§2) all the same, so they decide what later samples can still read.
A sample that cannot be read, or one past the samples' allowance, stops the branch away from
the start, even when a rule already holds; at the start it is followed and the report says
what could not be checked (§2, "Data errors are never silent").

The busy-address counts are the address's whole history to date (the free API gives no
counts as of a date); the evidence says so. An address that became busy only after the
traced transfer can therefore be over-reported: check the dates for older cases. Some sources
count only so far (Alchemy in bands: exact below 1,000, then "at least 1,000" or "at least
10,000"; TronGrid one page of rows); such a count is a lower bound and the evidence and address
view say "at least".

**Dormancy rule:** before a consolidation is treated as a service, its largest inputs (the
transactions that created them, up to five) are checked. If most had been unspent for more
than 90 days, it is an owner consolidating
old coins (for example a thief moving stolen funds years later), not a service sweeping
fresh deposits, and the trace continues through it. Measured on real transactions: exchange
and darknet-market sweeps had input ages of 0–40 days; the 2016 Bitfinex thief's 2022
consolidations about 2,009 days. The `bitfinex-2016-hack` golden case fails without this rule.
Exactly: all the samples are read (one that cannot be read is passed over here, but stops the
branch away from the start, as above); each that was read and is confirmed gives an age, the
consolidation's block time less its block time, in whole days rounded down (never below 0);
it is dormant when the age is more than 90 days (`DORMANT_AFTER_DAYS`). The rule holds when
more than half of those ages (at least one) are dormant.

**Post-mix rule:** a consolidation whose inputs are at least 80% standard CoinJoin amounts
*and* most (60%) of whose sampled inputs were created by CoinJoin transactions is one user merging
mixed coins (where the trail continues), not a service. Round amounts alone are not enough:
ordinary deposits are often round too. Exactly: at least 5 inputs, at least 80% of them by
count at a standard denomination; all the samples are read (one that cannot be read is passed
over here, but stops the branch away from the start); there must be at least two that could
be read, and at least 60% of those must be CoinJoins (of any kind) by §3.3's "kind of a
transaction": a Whirlpool Tx0 does not count, even one that also meets a CoinJoin kind's
rule, nor do newly mined coins.

**Regathering rule:** a consolidation that pays a chosen amount (one of exactly two outputs
is a multiple of 0.01 BTC, `CHOSEN_AMOUNT_UNIT`) plus change, and whose sampled inputs (the
transactions that created the largest, up to five) were mostly funded by one address (at
least 3, and 60%, of them: `REGATHER_MIN_FUNDED`), is one owner gathering coins it had
spread out, not a service: a sweep moves everything, less the fee, and deposits come from
many senders. It is followed, and the edge's note gives both readings (if it is a service
paying out, the chosen amount went to its customer). Measured on the 2018 Lazarus case
(golden `lazarus-2018-regather`): 79 addresses, each funded by one withdrawal from the same
wallet, paying exactly 3,800 BTC.
Exactly: exactly two outputs that are not OP_RETURN, and exactly one of them a positive
multiple of 1,000,000 sats. The sampled transactions are read in order; if one cannot be
read, the rule does not hold and the rest are not read (and the failed sample stops the
branch away from the start, as above). A sampled transaction's funders are its distinct input
addresses that are not input addresses of the consolidation itself. The address that funds
the most sampled transactions (only the note names it; of equal ones the first as text) must
fund at least 3 of them and at least 60% of all of them.

**Listed holders of deposits.** A perpetrator's or a sanctioned person's labelled address
makes a consolidation that wallet's own (followed, see §2) only when such addresses are at
least half of its input addresses. A few among many are that person's deposits at a
service: the trace stops there, and the lead says whose deposit it is ("deposit of … swept
together with …") with the label's source. A sanctioned person's address swept with 20 or
more others (Low by shape) is such a deposit too (Medium): OFAC lists persons' exchange
deposit addresses.

Small fan-outs are not treated as services because launderers also spread funds over a few
dozen mule addresses. Addresses that only receive (donation addresses, dust targets) are
not treated as services.

### 3.4 Peel chains
Repeated pattern: large input → one small output + one large change → repeat.
Followed automatically along the change side; each peel is a candidate lead.

A peel chain is one flow however long it is (the 2018 Lazarus chain in the golden cases runs
about 45 steps), so **steps along its change do not count toward `max-hops`** (a lead's
`hops` is still the real number of transactions) and are fetched **outside the transaction
budget**, up to `MAX_CHAIN_TXS` (250) per trace (a trace can set fewer, `max_chain_steps`;
the short traces use 12). The budget is left for the payments peeled
off, which are where the funds are cashed out. The report counts these fetches
(`chain_txs`). Only peel steps qualify (`is_peel_step`: at most two inputs, two outputs, the
change found with at least Medium confidence and at least five times the payment).
Exactly: at most two inputs; exactly two outputs that are not OP_RETURN; the change guess of
§3.2 at Medium or more names one of them; and the change's value is at least five times the
other's. Forward, the change output of a peel step is queued without a hop toward the limit
and flagged as on the chain; where it went is then fetched as a chain step while the
allowance lasts, and under the budget after that, but its hop is never counted (§2, exact
rules). Every other output of a peel step, and every output of other transactions, adds a
hop.

The same holds **backward**: going back through a peel step whose traced outputs are all its
change stays on the chain (no hop, outside the budget). This matters for a wallet that pays
from one address and sends its change back to it: traced back from its last payment, every
earlier payment is such a step, and counting them had used up all the hops without leaving
the wallet ("hop limit reached" at its own address). Going back from a payment peeled off is
a hop like any other: the payment's receiver is not the chain. Exactly: a branch goes back
along the chain when the transaction is a peel step and every traced output of the branch is
its change (a whole transaction traced back is not); then each input's branch is queued
without a hop and flagged as on the chain, and its transaction is fetched as a chain step
while the allowance lasts.

When parts that came different ways meet in one queue entry, the entry keeps the chain flag
of the part that made it (§2, exact rules): whether fetching that transaction is a chain step
is decided by the first part that reached it since it was last taken from the queue. This
decides only whether that one fetch counts against the chain allowance or needs the budget
(past the budget, whether it is made at all); the hops counted are the route's.

## 4. Ethereum and Tron (account) heuristics

Arbitrum One, OP Mainnet and Base (ADR-0026) are traced like Ethereum, with the limit in §8
on Arbitrum and OP Mainnet ether. On OP Stack chains a deposit from Ethereum credits its
sender with the ether it brings (shown as a transfer from the zero address, numbered before
the transaction's own); traced back, it ends as "Brought from Ethereum", a fact.

How account traces work is decided in ADR-0012; in short (implemented in
`crates/ct-trace/src/account`):

- **Timeline replay.** For every address and asset the trace reaches, the address's history
  of that asset is read oldest first (with the fees it paid, for the native coin) and
  replayed with the traced inflows marked. Each outgoing transfer and fee is split into a
  traced and an untraced part under the trace's allocation rule (§5). When more traced
  funds reach an address already replayed, it is replayed again and only the increase on
  each outflow is followed.
- **Facts and allocations.** An amount moved from an address that held only traced funds of
  that asset is an on-chain fact; once it also held other funds (or the history needed a
  credit it does not show, such as staking withdrawals), amounts are allocations (Medium)
  and the lead says where the mixing happened. Every lead, flow and graph edge also carries
  the part of its amount that is traced funds **whatever the rule** (`certain`, §5): when
  only dust was mixed in (address poisoning), that is the whole amount and the amount is a
  fact again. An amount is a fact only when all of it is `certain`: FIFO, say, may have paid
  fees with the other funds and so hold only traced funds when the address pays, but another
  rule would have kept other funds for that payment, so its amount is FIFO's allocation.
- **Endpoints.** Labels that stop (§2); contracts (funds sent to a contract are pooled:
  "Sent to a contract", named from labels or the verified contract name), except
  smart-contract wallets, which hold their owners' funds like a plain address and are
  followed through (Safe multisigs: on Ethereum by the hash of their code, identical for
  every proxy a Safe factory creates, `SAFE_PROXY_CODE_HASHES`, ADR-0024; a name alone
  from verified source is not enough, a v1.1.1 proxy's source calls it `Proxy`; on Tron by the
  explorer's contract name `GnosisSafeProxy` or `SafeProxy`, `CONTRACT_WALLET_NAMES`); busy addresses
  (1,000+ transactions or token transfers: Medium, 10,000+: High, `ACCOUNT_SERVICE_*`; or a
  history longer than the trace's history limit); deposit addresses (§4.1). Perpetrators'
  and persons' wallets are followed; one whose history is longer than the limit is "not
  followed" with that reason, like the start address, never a "likely service" (its label says
  whose it is). Backward, tokens issued by the zero address (Tron:
  its "black hole" address) end as "Newly issued", and credits the history does not show as
  "Credited without a transfer". Forward, funds sent to the zero address are "Destroyed"
  (burned; a fact). The address a trace starts at is followed whatever its label (it was
  chosen), unless it is a contract other than a contract wallet: then it ends there like any
  contract, as its label's endpoint when that label stops (a bridge: its record of the
  starting transfer is read, §4.4). The zero address is recognised before labels (a label on
  it would hide every mint and burn).
- **Same transfer, two sources.** A transfer is recognised by its transaction, block, index
  within it and the address on its other side, not by its position in the block: token
  transfer lists (TronGrid's, and Ethereum's token and WETH histories) do not say where a
  transaction sits in its block, while the transaction lookup does; and TronGrid's TRC-20 lists
  number each address's own transfers in a transaction, so two senders' payments to one address
  can both be index 0 in their senders' histories. Tron sources also number one transaction's
  transfers differently (TronGrid's lookups number event logs, its TRC-20 lists an address's own
  transfers; Tronscan uses its own order): a seed transfer (numbered by the lookup) and a
  transfer reached from a history are the same transfer also when their indexes differ, if
  their transaction, block, other side and amount agree. In a history, a transfer whose index
  differs is found by its transaction and other side (forward, also of at least the traced
  amount; §4.5 rules 5 and 10). The same transfer reached twice (by two routes, or as a seed
  transfer and again from a history) is one traced inflow forward and one traced outflow
  backward, and carries at most the transfer's amount; its seed equivalent can be more (a seed
  transaction that pays the same funds to the seed address twice counts them twice).
- **Order within a Tron block.** Tron sources do not give the order of transactions in a
  block, so within one block incoming transfers are taken to come first, then fees, then
  outgoing transfers (an address cannot spend what it has not received). Ethereum
  histories are in exact chain order: native histories carry each transaction's position in
  its block, and token and WETH histories number their rows by log index, which runs through
  the whole block (their transaction position is 0), so block and log index alone are chain
  order. Two transfers of different transactions can therefore share a position only on
  Tron, where every transaction of a block is at position 0: a transfer is always known by its
  transaction too.
- **Route order.** Traced funds reached an address after every transaction their route went
  through. Where a Tron block's order would let them pay for a transaction they already went
  through (A pays B, and B pays A back in the same block), the route's order wins: they are
  replayed after the address's own movements in that transaction (§4.5, "Route order"). On
  Ethereum the chain order already says so. Within one transaction this is not done (§8).
- **Swaps** (§4.3) continue in the asset received.
- **Accounting.** Every lead says how much of the seed amount it stands for
  (`seed_equivalent`, equal to its amount unless swapped, or the same funds reached it twice):
  leads + fees + small branches = the traced amount + `over_allocated`, exactly, except under
  Poison (its amounts are upper bounds, and its seed equivalents can add up to more than the
  traced amount too). `over_allocated` is what addresses sent on beyond what their traced
  inflows carry in the end: a replay correction that cannot be taken back (§4.5, rules 7 and
  9). It is 0 unless a later replay moved traced funds away from a payment already followed.
- **Limits.** Max hops (transfers from the seed), max addresses (histories read; also 8
  work steps per address, `REPLAYS_PER_ADDRESS`) and the history limit per address (default
  2,000 movements).
- **Exact rules.** §4.5 states every rule needed to reproduce an account trace's report
  exactly (ADR-0035 A.8), with the allocation rules' arithmetic in §5.1 and the claims in §6.

### 4.1 Deposit-address detection
Exchanges give each customer a deposit address that forwards (sweeps) everything to a
hot wallet shortly after receiving it. An address that receives from outside and forwards
its full balance to the same high-volume wallet is a deposit address; the destination
is the exchange's hot wallet.
Reference: Victor, *Address Clustering Heuristics for Ethereum*, FC 2020.

Implemented (`ct_heuristics::account::deposit_pattern`): every payment the address made in
the asset went to one wallet and left at most 1% of the payment behind
(`SWEEP_LEFTOVER_PER_MILLE`); it received from at least one other address; and the common
destination is a custodial service by label (exchange, token issuer, swap service, payment
processor, wallet service, gambling, darknet market, sanctioned, unidentified service) or
busy and not a contract. A wallet that always pays the same DEX pool, bridge, DeFi protocol
or mixer is swapping or bridging, not depositing (its swaps are decoded, §4.3). Medium; High with 3+ sweeps from 2+
senders, or when a token deposit address got its first native coin (to pay the sweep's fee)
from the collecting wallet itself (gas funding, §4.2; the funder is listed as evidence
either way). The lead is at the deposit address, named from the destination's label when it
has one ("Likely Exchange X: deposit address").

### 4.2 Other links
- Gas funding: the address that paid a fresh wallet's first gas fee.
- Contract deployer relationships.
- Token approvals granted to the same spender.

### 4.3 Value through DeFi
Swaps on DEXs are decoded so the trace continues in the output token instead of stopping
at the router contract.

Implemented (with address checks on: a swap needs the contract's facts, §4.5 rules 13 to 18):
when traced funds leave an address to a contract that is not a smart-contract wallet (nor, with
labels on, at a stopping label other than a DEX or DeFi protocol) and the same transaction pays
that address another asset (from anyone), the trace continues at the address in each asset
received: the traced share of what was sent, applied to what came back (an allocation; the seed
equivalent is shared equally over the transfers received). The graph shows the swap through the
contract; the edge names it from labels or the verified contract name; both sides of the swap
carry the contract (`swap` on flows and graph edges). Backward, funds that such a contract paid
are traced back through what the recipient gave in another asset (to anyone) in the same
transaction; a busy wallet that is not a contract is not a swap. Swaps that pay a different
address (swap and send) end at the contract. Wrapping ether into WETH and unwrapping it are swaps at the WETH
contract: its `Deposit` and `Withdrawal` events are read as WETH from and to the contract
(ADR-0021), never as a mint or a burn.

### 4.4 Bridge deposits and withdrawals
A canonical bridge records each deposit in an event of its own contract on the chain the funds
leave (ADR-0025). Forward, each transfer into a labelled bridge that carried traced funds is
matched to such a record in its transaction: OP Stack (standard bridge `ETHDepositInitiated`,
`ERC20DepositInitiated`, a direct portal deposit), Arbitrum (gateway `DepositInitiated`, an ether
deposit at the delayed inbox, a retryable ticket carrying ether without a call), Polygon PoS
(`LockedEther`, `LockedERC20`), and (ADR-0028) Scroll (`DepositETH`, `DepositERC20`), Linea
(`MessageSent` carrying ether without a call, `BridgingInitiated`/`BridgingInitiatedV2`), StarkGate
(`Deposit`) and Ronin (`DepositRequested`), and (ADR-0030) ZKsync (the asset router's or shared
bridge's base-token record of ether paired one to one with the chain's `NewPriorityRequest`, the
token vault's `BridgeBurn`, the shared bridge's `BridgehubDepositInitiated`, the legacy bridge's
`DepositInitiated`, and Era's request alone before the shared bridge), and (ADR-0031) Hop's
L1 bridges (`TransferSentToL2`) and its CCTP bridge for USDC (`CCTPTransferSent`, read only with
Circle's `DepositForBurn` of the same nonce burning the rest for the recipient, in the same
receipt), and (ADR-0032) Synapse's bridge (`TokenDeposit`, `TokenDepositAndSwap`, read only where
its proxy ran an implementation whose source was checked, both before the block and after it),
and (ADR-0033) Wormhole's token bridge (its `Transfer` and `TransferWithPayload` messages, the
core contract's `LogMessagePublished` naming the token bridge, read only where both proxies ran
checked implementations before and after the block; amounts in Wormhole's units, times
10^(decimals − 8) where the token's decimals, read the same before and after the block, exceed 8;
a wrapped token named by the bridge's `wrappedAsset` and burned).

- A record counts only when a contract of the **same bridge** (labelled `bridge`, same entity)
  made it, in the **same asset and amount** as the transfer, for the **same depositor** (or its
  Arbitrum/OP alias, the address plus `0x1111…1111`). An unlabelled contract emitting the same
  event is not the bridge.
- **No depositor named** (ADR-0031): Hop's record does not say who paid it; the bridge takes the
  record's amount (with its stated fee) from its caller in one transfer, in the call that
  records it. Such records are paired with transfers **by amount, within the transaction**: a
  transfer of amount k is paid for one of the bridge's records of k only when the
  transaction's transfers of k of the asset into the bridge's contracts from outside them
  (from anyone; between the bridge's own contracts not counted) are as many as the bridge's
  records covering k (none naming a depositor, each stating its fee), and this transfer is one
  of them; for ether, only where the source lists ether moved by contracts. Otherwise no record
  is chosen and both counts are said. The lead says the record was matched this way.
- **Through the bridge's other contracts** (ADR-0032): a zap or router of the bridge often takes
  the user's funds and passes them on. Pairing by amount also needs, for the asset (transfers
  from an address to itself left out): each contract that made records of it received exactly
  their amounts with their fees; each other contract of the bridge passed on, in the order of
  the transaction, what it received (every transfer out matches an earlier transfer in of the
  same amount, nothing left at the end), so none paid from a balance it held; and no recording
  contract sent any of it to the bridge's contracts. Otherwise no record is chosen and the
  reason is said.
- **Ether paid for a record of WETH** (ADR-0032): where the bridge's contracts wrapped the
  ether first (WETH9's `Deposit` crediting them), ether into the bridge is paired with its
  records of WETH only when the ether transfers of k into the bridge from outside are as many as
  the wraps of k crediting its contracts, each credited contract paid WETH9 for its wraps and
  made no record of ether, and the checks above hold for ether and for WETH. The lead says the
  record is of WETH and which wrap (one of several, when several are of k). Records all of
  another asset (funds swapped first) are not paired with the transfer, and the reason says so.
- **Wormhole** (ADR-0033): a `TransferWithPayload` names the token bridge's caller; such records
  are a transfer's only when every record of the amount names its caller, the sender's
  transfers of the amount into Wormhole from outside it are as many as the records naming it,
  all such transfers are as many as the records, and exact intake holds (never by alias). A
  `Transfer` names none and is paired by amount as above. Ether: the token bridge takes the
  core's message fee f (read from the core at the block), sends the part of the rest below
  10^10 wei back to its caller and wraps the rest w; ether is paired with its records of w of
  WETH only when this transfer is one of the transaction's transfers of ether into the token
  bridge, every move of ether into and out of the token bridge in the transaction is such a
  split (or f alone, passed on to the core), WETH9 credited it exactly those wraps, and the
  records of w are paired as above. The order the source lists internal transfers in is not
  used. Ether of f alone is the message fee, passed on to the core as with any message the
  token bridge publishes (what that message was is not said), not a deposit. Records that differ
  only in their sequence are identical.
- **Fees** (ADR-0028): where the bridge takes a fee out of the same transfer, the record's
  stated fee must explain the difference exactly (transfer = amount + fee: Linea's message fee,
  StarkGate's ether fee, a retryable ticket's submission cost and gas, Hop's relayer fee, paid
  in the deposited asset to the relayer on the other chain; Hop's CCTP fee, paid on Ethereum
  to Hop's fee collector). Scroll's ether gateways
  keep a fee their event does not state: such a record matches a transfer of at least its
  amount only when the depositor made exactly one transfer of the asset into the bridge in the
  transaction and exactly one such record matches; otherwise no record is chosen and the reason
  is said.
- One recipient: "recorded for 0x… through <bridge>". The recipient and amount are an on-chain
  fact; the destination is the recording contract's label (an attribution).
- **Chain by id** (ADR-0030): ZKsync's contracts serve every chain Ethereum's Bridgehub registers,
  so the label says only "ZKsync"; the record's chain id is the fact ("into chain 2741"), and the
  chain's name is ZKsync's own list (an attribution). Where the recipient is named by the chain's
  own contract (ether), that contract counts only if the Bridgehub names it for that chain id at
  the deposit's block; otherwise the record is not read. Hop's records name the chain the same
  way (names from Hop's SDK); Hop gives the recipient its own token there, swapped in its pool
  for the chain's token when the deposit asks, so what arrives can differ. Synapse's records
  name the chain by id too (names from Synapse's deployment directories); by Synapse's design
  (its contracts' notes) its nodes, run off-chain, are to pay the recipient there in Synapse's
  token for the asset, less a fee they choose, and to try the swap the record asks for: what
  arrives can differ, and nothing on Ethereum makes them pay. The swap a record asks for (its
  minimum and deadline; Synapse's pool indexes) is shown as what the record states. Wormhole's
  records name the chain by Wormhole's own ids, not EIP-155's (names from Wormhole's SDK, an
  attribution), and the recipient as a 32-byte word; by Wormhole's design (its whitepaper) its
  guardians, run off-chain, are to sign the message and someone must redeem it there: nothing
  on Ethereum makes them.
- Several matching records that differ (recipient, chain, token, amount, fee or the swap they
  ask for there, ADR-0032): ambiguous,
  their recipients listed, none chosen. Several that say the same are identical deposits:
  recorded, with how many; the record shown is one of them, and no arrival is read (each has
  its own transaction there, and which is this transfer's is not known). No record: said,
  with the reason. Nothing is matched across transactions by amount and time.
- **Arrival** (ADR-0026): for OP Mainnet, Base and Arbitrum One ether, the transaction the
  deposit creates on the rollup is derived from the deposit's own records (its hash computed,
  never searched for by amount or time) and read there: "arrived" when that transaction pays
  the recipient the amount, itself or through the OP Stack L2 bridge's delivery event (an
  on-chain fact of the rollup); "not delivered" when it is there but did not pay (a failed
  relay or call, where the funds are instead said); "not known" otherwise, with the reason
  (not there yet, Arbitrum token deposits and ether by retryable ticket, Polygon PoS, and the
  chains the app does not read: Scroll, Linea, Starknet, Ronin, the ZKsync chains; Hop, whose
  message is not followed; Synapse, whose nodes' transaction there is known by an id the app
  does not derive; Wormhole, whose redemption there is not searched for).
- The lead stays an endpoint of this trace. Following the funds there is a new forward trace
  on the rollup from the arrival transaction to the recipient ("Continue on …"), following the
  traced part of the deposit.
- **Withdrawals** (ADR-0027): on Arbitrum One, OP Mainnet and Base, a transfer into the
  rollup's labelled bridge (the L2 standard bridge, the message passer, ArbSys) is matched the
  same way to the rollup's withdrawal record (ether only): "withdrawal to Ethereum recorded for
  0x… through <bridge>". The record names what Ethereum's portal or outbox knows it by (the OP
  Stack withdrawal hash, recomputed from the event; Arbitrum's outbox position). Its arrival is
  the Ethereum transaction in which that contract finalizes it, found by the contract's own
  flag (the first block where it is set) and that block's event naming it, never by amount or
  time: "arrived" when that transaction pays the recipient the amount (Ethereum's standard
  bridge after its messenger relays the withdrawal's message, the portal's successful call, or
  Arbitrum's bridge call); "not delivered" when the relay or call failed (where the ether is
  instead said); "not known" when it is not finalized yet (many never are). "Continue on
  Ethereum" starts a forward trace there.
- **Exact rules:** §4.5 rules 23 and 24 (which transfers get exits, how a record is matched, every
  reason); rule 25 (arrivals are read after the trace).

### 4.5 Exact rules for reproducing an account trace

These rules give an account trace's report exactly, so that it can be recomputed from the data
it read without the engine's code (ADR-0035 A.8). They cover Ethereum, Tron, Arbitrum One, OP
Mainnet and Base traces, with labels off or on, and with address checks off (the sampled
short-trace sets' settings, ADR-0035 A.3: labels off) or on (the account scenario sets, ADR-0035
A.14: labels and address checks on, as in the app; arrivals, rule 25, are not in them). With address checks on they also cover what the
checks decide: contracts, smart-contract wallets, busy addresses by their activity counts,
deposit addresses with gas funding (§4.1), and swaps, wrapping and unwrapping ether included
(§4.3), forward and backward (rules 13 to 18; with address checks off no address has facts for
them, so no swap is recognised and none of rules 13 to 17 ends a key). With labels on they cover
labelled endpoints,
addresses followed through and the labels seen (rules 19 to 22), and forward the bridge exits
with the records matched to them (rules 23 and 24, §4.4); not the arrivals, which are read after
the trace (rule 25). On the rollups they cover the deposits brought from Ethereum and ether a
source does not list, placed by the address's balance (rules 26 to 29, ADR-0026, §8). A
reference implementation should refuse, not guess, a trace outside them: a trace stopped by its
user; a trace with labels on whose recording was made before labels were kept (it has no
`labels`, rule 19); and a trace whose recording lacks a read these rules make (a history page, a
transaction lookup, a bridge exit's transaction, an address's facts, the first page of a native
history for gas funding, a balance at a block, a label lookup): failed reads are not recorded,
so with every read present the reference may take it that no read failed; and a trace whose native history states TRX moved through a Tron Bancor exchange (ADR-0039, §8). The allocation rules'
arithmetic is §5.1; which amounts are facts is §6.

**Terms.**
- A **key** is an address and an asset (the asset's token contract; none for the native coin).
  Work, histories, traced inflows and outflows, pending amounts and leads are per key. A trace
  without swaps has one asset, so a key is then in effect an address; after a swap (rules 16 and
  17) an address can have a key in each asset it swapped into or gave. A key's **asset** (its
  symbol and decimals, as the report shows them on its leads, flows and small branches) is set
  when the key is first reached and never changes: a seed key (forward the seed address's,
  backward each seed sender's) takes the asset of the first seed transfer as the lookup names it;
  a key reached by a payment (rule 7) or a source (rule 10) takes the asset of the key that paid
  it (forward) or was paid by it (backward), not the history row's name, so one token keeps one
  name along a route; a key reached through a swap takes the asset of the received transfer
  (forward, rule 16) or of the given transfer (backward, rule 17) as the lookup names it. Two
  names of one token contract are the same asset (below). An address's facts (rule 13) are per
  address, read once and used by all its keys.
- The **seed address** is the address the seed transfers pay; forward its keys (in every asset)
  are exempt where the rules say so.
- A movement's **position** is its block, the position of its transaction in the block, and its
  place in the transaction: a transfer's place is its index plus 1, a fee's place is 0 (so a
  transaction's fee comes before its transfers).
- Forward, a **traced inflow** of a key is a transfer into the address that carries traced
  funds; backward, a **traced outflow** is a transfer out of the address whose funding is traced
  back. Each has a position, a transaction, the address on its other side (forward its sender,
  backward its recipient), a time, an amount, a seed equivalent, a `certain` part, a hop count,
  a path (the transactions from the seed to it, none repeated in a row), a mixing point (a
  transaction, or none; §6), its transfer's own amount, and whether the transaction lookup
  numbered it (the seed transfers, forward the transfers a swap paid the address, backward the
  transfers the recipient of a swap gave: rules 16 and 17) or a history did (all others). Its
  **route** is its hop count, path, transaction, other side and time; a lead that takes one's
  route takes all five (except an ended key's lead, whose time is set apart: rule 9).
  It never carries more than its transfer: when made, its amount is cut to the transfer's
  amount and its `certain` part to its amount (this changes nothing unless the same funds
  reached it twice, below).
- Two sightings are the **same transfer** when their transaction, block, index and other side
  agree (the transaction's position in the block is not compared), or when one was numbered by
  the lookup and the other by a history and their transaction, block, other side and transfer
  amount agree (§4, "Same transfer, two sources").
- Two transfers are in the **same asset** when their token contracts agree (none for the native
  coin); symbol and decimals are not compared.
- The transaction **lookup** of a transaction lists its transfers in a fixed order, the order the
  rules below take them in ("lookup order"; on Ethereum: ether first, the transaction's own value
  then internal transfers, then token transfers and WETH moves by log index). A transfer's
  position from the lookup is its block, the transaction's position in its block as the lookup
  gives it, and its index plus 1.
- **Key order:** a key's traced inflows are kept in the order they first reached it.
  **Target order:** a key's traced outflows are kept ordered by block, then the position of the
  transaction in the block, then place, then transaction hash (as text), then the recipient's
  address (as text), each under the position it was first reached with: a seed transfer's and a
  swap's given transfer's (rule 17) come from the transaction lookup (on Ethereum, with the
  transaction's real position in its block), any other from the recipient's history (on Ethereum token and WETH histories, transaction
  position 0). So in the seed's block, on Ethereum tokens, outflows reached from histories come
  before the seed transfers unless the seed transaction is the first in its block.
- **Reaching a key again.** Forward, a traced inflow that reaches a key joins the first one the
  key already has (key order) that is the same transfer by transaction, block, index and other
  side; failing that, the first that is the same transfer by the lookup-and-history test. Joined,
  their amounts add up to at most the transfer's amount, their `certain` parts to at most the
  joined amount, and their seed equivalents in full; it takes the new route (hop and path) only
  if that has strictly fewer hops (on equal hops the first stays); it takes the new mixing point
  only if it had none; it keeps its first position, other side, time, transfer amount and
  numbering. Backward the same holds for traced outflows (first in target order). The amount
  is cut when the seed transaction pays the same funds to the seed address twice (1 pays 2, 2
  pays 3 and 3 pays 2 back, all in the seed transaction): the seed counts them twice, and the
  transfer reached again keeps its own amount with both routes' seed equivalent.
- **Route order.** A traced inflow's path lists the transactions its funds went through, in
  order, so they reached the address after all of them. In a forward replay (rule 5) the traced
  part of an inflow is therefore placed right after the last of the address's own movements
  (in history order) that belongs to a transaction on its path other than the one it arrived by,
  when that movement comes later than the inflow's own place; the rest of its transfer, if any,
  stays where it was, and inflows moved after the same movement keep their order. Backward
  (rule 10), for each traced outflow, the address's incoming transfers that come before it and
  belong to a transaction on its path other than its own are moved right after it, keeping
  their order, for that outflow's replay only. On Ethereum, whose histories are in exact chain
  order, this never moves anything. On Tron, where a block's incoming transfers come first, it
  stops traced funds from paying for a transaction they already went through.

**1. The seed.** The seed transaction must be confirmed (in a block; as of a block, at or below
that block) and must have succeeded. A transaction in no block is refused also without an as-of
block: it has moved nothing yet and can still be replaced or dropped, and its transfers have no
position and no block time to trace from (the data sources report such a transaction as not
succeeded, with nothing moved). The **seed transfers** are the transaction lookup's transfers
of the asset to the seed address whose sender is another address, in the order the lookup
lists them; with none the trace is refused. The **traced amount** is their sum, or, continuing an
earlier trace, the share to follow (more than 0 and at most the sum). The **minimum branch** is
the one given (at most the traced amount, raised to 1 if 0), else the traced amount ÷ 1,000
rounded down, at least 1 base unit. Each seed transfer's share is the traced amount apportioned
over the transfers' amounts (§5.1; with the whole sum traced, each share is its transfer's
amount). A transfer whose share is 0 is left out. Each other one is traced on its own: forward
a traced inflow of the seed address (other side: its sender), backward a traced outflow of its
sender (other side: the seed address), with the lookup's position, time = the seed block's
time, amount = seed equivalent = its share, `certain` = its share (0 when continuing funds
already mixed, whose mixing point it then carries), hop 0, path [the seed transaction], its
transfer's amount, numbered by the lookup. The report's seed sender is the first
seed transfer's sender; its transfer amount is the sum.

**2. Reading a history.** An address's history of the asset lists every transfer in or out of
it and, for the native coin, every fee it paid. It is read oldest first, page by page. Left out:
movements after the as-of block, transfers from the address to itself, transfers that do not
touch it, and fees of 0. A page that holds a movement after the as-of block is the last one
read; a page cursor given twice is a data error. When, after a page, the movements kept so far
are more than the history limit, the address is **busy** and nothing more is read (so an
address is busy exactly when it has more movements up to the as-of block than the limit). Each
history read, busy or failing ones included, counts toward `max-addresses` and the report's
histories. Order:
- **Ethereum:** by block, then the transaction's position in the block, then place, then
  transaction hash. Native histories give each transaction's position; token and WETH histories
  give position 0 and number transfers by the block-wide log index, so this is exact chain
  order. (Synthetic test data that gives position 0 with indexes counted per transaction
  interleaves the transactions of one block by index, then hash: the rule is applied as stated.)
- **Tron:** by block; within a block incoming transfers first, then fees, then outgoing
  transfers; within each kind by transaction hash, then place.
- A native history's pages can also list unlisted ether (rule 27); it is not a movement and does
  not count toward the history limit.
- Movements equal in all of this keep the order the source listed them in (pages in order;
  within a page transfers before fees).

**3. Order of work and budget.** Each key has a **pending** amount. Every time traced funds
reach it (a traced inflow forward, a traced outflow backward, the seed transfers and a swap's
transfers included, each on its own), their seed equivalent, at least 1, is added. Keys are
kept in the order they were first reached. The next key worked on is the one with the most
pending; of equal ones, the one first reached latest. Its pending is set to 0 and one **work step** is taken (rule 4 forward, rule 10
backward). The trace ends when nothing is pending. Budgets: at most `max-addresses` × 8 work
steps; a key taken after the last of them ends "Not followed: budget used up" (rule 9) without
a step (one that had already ended keeps its lead, recomputed). A key whose history would be
read after `max-addresses` histories were read ends the same way. Either sets
`budget_exhausted`. Every key reads its own history: a swap into another asset reads the
address's history of that asset, which counts toward `max-addresses` and the report's histories
like any other.

**4. A work step forward**, in this order:
1. A key that has ended: its lead is recomputed (rule 9) and the step ends.
2. At the key's first step only: the zero address (Ethereum `0x000…000`, Tron's
   `T9yD14Nj9j7xAB4dbGeiX9h8unkKHxuWwb`) ends as "Destroyed: *symbol* sent to the zero address
   (burned)". It is checked before anything else, also at the hop limit and for the seed
   address.
2a. At the key's first step only, also when its traced inflows are all at the hop limit: its
   label (rule 20, with labels on), then the address checks of rule 14 (the seed address is
   exempt from the busy test, and from ending at its label unless it is a contract). A key they
   end does not go on.
3. If every traced inflow of the key has reached the hop limit (hop ≥ `max-hops`), its hop-limit
   lead is updated (rule 6) and the step ends: no history is read.
4. Its history is read (once; later steps use it again). A data error ends the key "Not
   followed: data error (…)". A busy seed address, or a busy address followed through by its
   label (rule 20), ends "Not followed: data error (the address has more than N movements of
   *symbol*; raise the history limit)": it is followed whatever its activity, but cannot be
   replayed. Any other busy address ends "Likely service (busy wallet)" (rule 9).
4a. If the key's address is not the seed address: the deposit check (rule 15), at every step that
   reaches this point (its outcome is the same at each). A deposit address ends there.
4b. A native-coin key whose history lists unlisted ether: it is placed (rules 27 and 28) at every
   step that reaches this point; a placement that fails ends the key (rule 28).
5. The history is replayed (rules 5, 7, 8) and the hop-limit lead updated (rule 6).

**5. Matching traced inflows to the history (forward).** Traced inflows at the hop limit are
left out of the replay: their transfers count as other funds there. The others, in key order,
are each matched to the first incoming transfer of the history (in history order), not matched
yet, with the same transaction, block, index and sender; then each one still unmatched, again in
key order, to the first incoming transfer (in history order) of the same transaction from the
same sender, of at least the traced inflow's amount, that no other traced inflow matched. The
replay then takes the history in order: an incoming transfer is its traced inflow, if one
matched it, for at most the transfer's amount, followed by the rest of the transfer, if any, as
other funds; an outgoing transfer or a fee is an outflow. A traced inflow that matched nothing
(its source should list it) is added for its whole amount at its own position, sorted in as an
incoming transfer of its own transaction after the movements that order the same. Last, route
order (Terms) moves the traced part of an inflow right after the last movement of an earlier
transaction of its route, where that is later. Each piece of other unlisted ether that the step's
placement gave (rule 28) is an incoming transfer of other funds after every movement of its last
block (rule 29); and at a key whose history lists unlisted ether, a traced inflow missing from
the history (rule 27) is a whole transfer that arrived unlisted, so the rest of that transfer
beyond the traced amount is an incoming transfer of other funds at the inflow's own position,
right after it (it is not moved by route order). The inflow's whole seed equivalent is shared
over where it went (rule 7), also when it is more than its amount.

**6. Hop limit (forward).** Traced inflows that reached a key `max-hops` transfers after the seed
are not followed. A key keeps one lead "Not followed: hop limit reached" holding exactly its
traced inflows at the limit (the sums of their amounts, seed equivalents and `certain` parts),
updated at every work step at the key that does not end it; it can drop to nothing when a
shorter route reached one of them (a lead of nothing is dropped at the end). It is made at the
first work step at the key that finds any (rule 4 step 3 or 5), after that step's funds-at-rest
lead. When it is made and at every update, its route (hop count, path, transaction, other side
and time) is that of the one with the fewest hops among the inflows it holds then (of equal ones
the first in key order), so that it never names a transfer whose funds were followed: when that
inflow leaves the hop limit, the lead takes the route of one it still holds, and a lead that
holds none keeps the route it had. Its mixing point is the first one's among them that has one;
it keeps the first mixing point it gets, also when the inflow that gave it leaves the lead (the
amount stays an allocation; later ones: §6).

**7. Following payments.** Each work step replays the whole history afresh with all the traced
inflows below the hop limit (§5.1). Each traced inflow's seed equivalent is apportioned (§5.1)
over its parts: the outflows it has a part in, in replay order, then what it still holds at the
end (possibly 0). Then for each outflow carrying traced funds, in replay order (an outflow
carrying none this time is passed over, whatever an earlier step sent on it):
- Its traced amount *A* is the sum of its parts; its seed equivalent *E* is the sum of those
  traced inflows' equivalent parts at it. An outflow is known across steps by its position,
  transaction and recipient (none for a fee); what earlier steps sent on it is *SA* (amount),
  *SE* (equivalent) and *SC* (certain), 0 at first.
- The **increase** is *dA* = *A* − *SA* and *dE* = *E* − *SE*, each at least 0; if both are 0,
  nothing more happens. Its sure part is the lower of *A* and the outflow's bound (§5.1), and
  *dC* = (sure − *SC*, at least 0), at most *dA*. Then *SA* becomes the larger of *SA* and *A*,
  *SE* the larger of *SE* and *E*, and *SC* grows by *dC*.
- The traced inflow with the largest part in it (of equal ones the latest in key order) gives
  it its hop, plus 1, and its path, plus this transaction unless that is already last. Its
  **mixing point**: §6.
- A **fee**: *dE* is added to fees, whatever its size. Nothing else.
- An **outgoing transfer** whose *dE* is below the minimum branch is a small branch (its
  transaction, this address, the recipient, the key's asset, *dA*, *dE*, hop, mixing point),
  and *dE* is added
  to below-threshold. Each step's increase is judged on its own: there is no adding of small
  amounts to an endpoint. Otherwise, if it is a swap (rule 16; this reads the recipient's
  facts, rule 13), it is followed as one. Else it is a flow (role payment: the transfer's
  transaction, time and amount, the key's asset, *dA*, *dE*, *dC*; no note, no swap) and a
  traced inflow of the
  recipient's key with *dA*, *dE*, *dC*, that route and mixing point, at the position this
  history gives the transfer, other side this address, numbered by a history.

After the outflows, the key's part of `over_allocated` is set (it replaces the key's earlier
part; `over_allocated` is the sum of all keys' parts): over every outflow anything was ever sent
on, *SE* less the *E* it carries in this replay (0 if it carries no traced funds now), each at
least 0. A later replay can move traced funds away from a payment already followed (rounding,
or traced funds that now arrive elsewhere in the replay); what was sent on stays sent, and this
part says by how much it exceeds what the payments now carry.

**8. Funds at rest.** What the replay leaves held of the traced inflows is, at each key, one
lead "Funds at rest (still held as of block N)" ("Funds at rest (still held)" without an as-of
block): amount = what the traced inflows still hold, seed equivalent = their equivalent parts
at the end, `certain` = the end's bound (§5.1), at most the amount. It is made at the first
step that leaves something held (an amount or an equivalent above 0); its route is that of the
held traced inflow with the fewest hops (of equal ones the first in key order), or, if none is
held, of the first traced inflow below the hop limit (key order). Later steps update only its
amount, equivalent and `certain` (possibly to nothing: then it is dropped at the end), and its
mixing point (§6). Its route is kept even when a later step leaves nothing held of the inflow it
came from, because that inflow's traced funds did reach the address and stay in what every
replay there pools (an inflow below the hop limit never leaves it), and which inflow's funds are
the ones still held is only the rule's choice, never a fact (the lower bound, §5.1, pools them
too), whereas a hop-limit lead holds exactly the transfers that were not followed (rule 6). Its
kind is `at_rest`; it is a fact unless it is an allocation (§6).

**9. Ending a key.** A key ends when it is busy, out of budget, a data error, the zero address,
at a label that stops (rule 20), when its address's facts end it (rule 14), forward when it is a
deposit address (rule 15), when its unlisted ether cannot be placed (rules 27 and 28), or
(backward) when all its traced outflows are at the hop limit. It gets one lead holding every
traced amount that reached it (forward its traced inflows, those at the hop limit included;
backward its traced outflows) less what earlier steps sent on from it (forward, every outflow's
*SA*, fees and small branches included) or traced back (backward, traced outflows passed
through a swap included, rule 17), and less what is at rest
there, at least 0; the seed equivalent likewise; `certain` = the sum of the `certain` parts
less the same amounts, at least 0 and at most the amount. The key's part of `over_allocated`
(rule 7) becomes what it sent on or traced back plus what is at rest there, in seed equivalent,
less the seed equivalent of everything that reached it, if above 0. Its route is that of the
one with the fewest hops (of equal ones the first in key order forward, in target order
backward), but its time is the earliest of them all; its mixing point is the first one's that
has one. Its hop-limit lead, if any, is emptied into it. Traced funds that reach it later are
added on its next step: the lead is recomputed the same way, its hop count, path, transaction
and other side unchanged, but its time again the earliest of all the traced amounts that
reached it, the later ones included (a traced amount that reached it later can be from an
earlier block, and the lead's time is then that block's); mixing point §6.
Leads (with the report's kind): "Not followed: budget used up", "Not followed: data error (…)",
"Not followed: hop limit reached" (`unexplored`, stop `budget`, `error`, `hop_limit`; claims
§6); "Likely service (busy wallet)" (`endpoint`, category unidentified service, an inference,
Medium, whatever the mixing); "Destroyed: …" (`burned`, a fact); "Newly issued *symbol*"
(`mined`, a fact); "Brought from Ethereum: …" (`mined`, a fact, rule 26); "Not followed: *text*…"
for unlisted ether (`unexplored`, stop `unlisted`, claims §6; rules 27 to 29). With labels on, a
label that stops ends a key at the label (rule 20): `endpoint`, the label's title and category,
its attribution as claim and confidence whatever the mixing; and a deposit address of a labelled
wallet takes the label's title, category and confidence (rule 21). With address checks on, the
leads of rules 14 and 15 also end keys: "Sent to
a contract …" (`account.contract`), "Likely service (busy wallet)" by activity counts
(`service.busy_wallet`) and "Likely service: deposit address" (`account.deposit_address`), all
`endpoint`, category unidentified service, inferences whose confidence is their own whatever the
mixing (they are never made facts, rule 12). A busy history (rule 2) is judged only where the
checks did not end the key; its lead is "Likely service (busy wallet)" at Medium with the
evidence "the address has more than N movements of *symbol* (busy wallet)", whatever the stop
confidence. The seed address forward is never a busy wallet (rule 4).

**10. Tracing back.** A work step backward:
0. A swap key (rule 17): the swap test of rule 17 on its traced outflows.
1. A key that has ended: its lead is recomputed (rule 9).
2. At its first step only: the zero address ends as "Newly issued *symbol*" (on OP Mainnet and
   Base, at a native-coin key, "Brought from Ethereum: …", rule 26).
2a. At its first step only, also when its traced outflows are all at the hop limit: its label
   (rule 20, with labels on), then the address checks of rule 14 (no address is exempt). A key
   that ends as "Sent to a contract", or at a label that stops as a DEX or DeFi protocol with
   facts that say it is a contract that is not a smart-contract wallet (rule 17), becomes a swap
   key and gets the swap test of rule 17 before its lead is made.
3. If every traced outflow of the key is at the hop limit, the key ends "Not followed: hop limit
   reached" (rule 9; traced funds reaching it later join that lead).
4. Its history is read as forward; no address is exempt, so a busy seed sender is a "Likely
   service (busy wallet)" (unless its label is followed through, rule 20).
4b. A native-coin key whose history lists unlisted ether: it is placed (rules 27 and 28); a
   placement that fails ends the key (rule 28).
5. The replay (§5.1): every incoming transfer is a source of its own, in history order, and so
   is each piece of other unlisted ether the placement gave (rule 29); every outgoing transfer
   and fee is an outflow. Other funds are only credits the history lacks.
   Then each traced outflow below the hop limit, in target order:
   - Its **outflow** is the first outgoing transfer of the history (history order) with the
     same transaction, block, index and recipient, else the first outgoing transfer of the same
     transaction to the same recipient, whatever its amount; there may be none.
   - Its increase: *dA* is the lower of its amount and the outflow's amount, less the lower of
     what earlier steps traced back of its amount and the outflow's amount, at least 0 (with no
     outflow: its amount less what was traced back, at least 0); *dE* is its seed equivalent
     less what was traced back of it, at least 0 (in full: a traced outflow reached twice can
     have more seed equivalent than amount). Both 0: skip. *dC* is the lower of its `certain`
     and the outflow's amount (with no outflow: its `certain`), less what was traced back as
     certain, at least 0, at most *dA*. Its whole amount and equivalent are then recorded as
     traced back, and *dC* is added to what was traced back as certain.
   - With no outflow: a lead "Credited without a transfer" for *dA* and *dE*, made as the
     credit part's lead below but with the evidence "the transfer is not in the sender's
     history" (no shortfall counted). Nothing else.
   - The outflow's sources: route order (Terms) first; if it moves no incoming transfer, the
     shared replay is used, else this outflow's own replay with those transfers moved right
     after it (§5.1, for this outflow only). Weights: what each source put into the outflow
     under the rule, in source order, then the **credit part**: the outflow's amount less all
     the sources' parts. *dA* is split (§5.1, Split) and *dE* apportioned (§5.1, Apportion)
     over these weights, so no part is more than its source put in.
   - Each source part with an amount or equivalent above 0 gets `certain` = *dC* + least − the
     outflow's amount, at least 0 and at most its amount, where *least* is the outflow's bound
     with only that source's inflow counted as sure (§5.1), in the same replay as the weights.
     Hop + 1; path plus the source's transaction unless it is already last; mixing point: §6.
     If its equivalent is below the minimum branch it is a small branch (the source's
     transaction, from its sender to this address, the key's asset), counted in
     below-threshold; else a flow (role source: the source's transaction and time, its sender
     to this address, the key's asset, the part, the
     transfer's amount, its equivalent and `certain`) and a traced outflow of the sender's key,
     at the position this history gives the transfer, other side this address, numbered by a
     history.
   - A credit part above 0 (amount or equivalent) is its own lead "Credited without a
     transfer" (`mined`) at this address, with the traced outflow's route (hops, path,
     transaction, other side, time) and mixing point, `certain` 0, an inference (Medium,
     `account.unexplained_credit`, evidence "credited without a transfer the history shows
     (rewards, withdrawals or other credits)"), and counts one shortfall: one lead per traced
     outflow per step.
At the end, keys in the order they were first reached: each that did not end and has traced
outflows at the hop limit gets one lead "Not followed: hop limit reached" holding them all
(sums; the route of the one with the fewest hops, of equal ones the first in target order; the
first mixing point among them). A key that ended at the hop limit is final: traced outflows
with fewer hops that reach it later join its lead instead of being traced back (this cannot
happen with 2 hops and one seed transfer; it can with several seed transfers).

**11. Credits the history lacks.** An outflow larger than what the address held under the
rule needs a credit the history does not show (staking, rewards, other credits; §5.1 says how
each rule adds it). Forward, each work step whose replay needed one counts one shortfall,
whether or not traced funds were involved; the credit is other funds. Backward, rule 10.

**12. The report.** Leads holding no amount and no seed equivalent are dropped; every lead's
`certain` is cut to its amount; funds at rest and not-followed leads whose claim is an
allocation and whose `certain` equals their amount (above 0) become facts (§6). Leads are listed
by seed equivalent, largest first, then by fewer hops, else in the order they were made; flows
and small branches in the order they were made. The statistics a reference reproduces:
histories, fees, below-threshold, shortfalls, `over_allocated`, `budget_exhausted`, `swaps`
(rules 16 and 17), `addresses_checked` (rule 13) and `unlisted_placed` (rule 28) (requests count
lookups and depend on what was already read); and the labels seen (rule 22). Then, forward, the
leads at bridges get their exits (rule 23). Accounting: leads + fees + small branches
= the traced amount + `over_allocated`, exactly, under every rule but Poison (rules 7 and 9;
backward `over_allocated` is always 0).

**13. Address checks.** With address checks on, the trace reads an address's **facts**: whether
it holds contract code (on Tron: is a contract account), its verified contract name and where
that name came from (when the source says), the hash of its code (Ethereum, when read), its
counts of transactions and of token transfers over its whole history to date (not as of the
trace's block), and whether each count is only a lower bound. Facts are per address and read at
most once in a trace: the first read's answer is kept and used at every later check of that
address, by every key. A read is made only while fewer reads than the **check budget** have been
made: `max-addresses` × 4, at least 20 (`ACCOUNT_CHECKS_PER_ADDRESS`). Each read adds 1 to the
report's `addresses_checked`. Once the budget is spent, an address not read yet has no facts and
is not read later either; with address checks off no address has facts. Every check that needs
facts passes when there are none: the address is not a contract, not busy by its counts, not a
service wallet (rule 15), and a payment to it is not a swap. Facts are read at five moments, in
the order the trace comes to them:
- (a) at a key's first work step, its address, after the zero-address test (rule 4 step 2, rule
  10 step 2: the zero address is never read there) and the label (rule 20: not read when the
  key ends at its label), before anything else of the step;
- (b) forward, in the deposit check of a key whose address is not the seed address (rule 15
  step 2): the one address all the key's outgoing transfers went to, when there is one, before
  the sweep test (not read when its label stops, rule 21);
- (c) forward, for each outgoing transfer that rule 7 follows (its *dE* at least the minimum
  branch), its recipient, in replay order, before the swap test (rule 16). These include
  recipients that never become keys (a swap's contract), the zero address and plain wallets.
  Fees and small branches read nothing. Not read when the recipient's label stops and is
  neither a DEX nor a DeFi protocol (rule 21).
- (d) backward, at a key's first step that ends it at a label that stops as a DEX or DeFi
  protocol (rule 20), its address, for the swap-key test (rule 17).
- (e) at a placement of unlisted ether (rule 27), the key's address, for placing only: it uses
  the facts (a) to (d) read, if they did; else it reads the address once for placing, whether
  address checks are on or off and whatever the budget, without counting in
  `addresses_checked`. What (e) reads is kept apart: no check at (a) to (d) ever uses it (with
  address checks off, nothing it reads ends a key or names a swap), and a later check of the
  address reads it as if (e) had not.
Backward only (a), (d) and (e) read. An address already read (at any moment, for any key) is not read again
and does not count again. A failed read (which a reference never meets, see the first paragraph)
counts and is kept like any other: at (b) the candidate is then not a service wallet; at (c) the
payment is not a swap and reaches the recipient's key; at (d) the key is not a swap key; at (e)
the pieces are not placed (rule 27); at (a), whenever the address is a key's, the key ends as a
data error (rule 14 step 1).

**14. An address's facts at a key's first step** (rule 4 step 2a, rule 10 step 2a), after its
label (rule 20, which changes steps 2 and 3 with labels on), in this order:
1. A failed read ends the key "Not followed: data error (could not check *address*: *error*)"
   (rule 9; the seed address too). A reference never meets it (see the first paragraph).
2. A contract that is not a smart-contract wallet ends "Sent to a contract: *name* (not
   identified)", or "Sent to a contract (not identified)" without a verified name (rule 9): kind
   `endpoint`, category unidentified service, an inference (`account.contract`, High) with the
   evidence, in this order: "the address holds contract code: funds sent to it are pooled by
   the contract"; then, only with a name, "name in its verified source code: *name* (*source*)"
   when the facts say where the name came from (*source*, as the facts give it), else "verified
   contract name: *name*" (*name* exactly as the facts give it). This holds for the seed address
   forward and the seed sender backward too. A **smart-contract wallet** is a contract whose
   code hash, in lower case, is one of `SAFE_PROXY_CODE_HASHES` (the code of Safe proxies,
   ADR-0024: `0xf8fffcb9b9c73fbc4ffb6dc52f0001fa998951e0d4177894b1b899f7732b6eaf` v1.0.0,
   `0xaea7d4252f6245f301e540cfbee27d3a88de543af8e49c5c62405d5499fab7e5` v1.1.1,
   `0xb89c1b3bdf2cf8827818646bce9a8f6e372885f8c55e5c07acbd307cb133b000` v1.3.0,
   `0xd7d408ebcd99b2b70be43e20253d6d92a8ea8fab29bd3be7f55b10032331fb4c` v1.4.1), or whose name
   comes from no
   stated source (older recordings) and is, with white space around it removed, one of
   `CONTRACT_WALLET_NAMES` (`GnosisSafeProxy`, `SafeProxy`); a name from a stated source is
   never enough. A smart-contract wallet goes on to step 3 like a plain address.
3. Busy by its counts, except the seed address forward (backward no address is exempt) and an
   address followed through by its label (rule 20): the
   activity is the larger of the two counts; at least `ACCOUNT_SERVICE_HIGH` (10,000) is High,
   at least `ACCOUNT_SERVICE_MEDIUM` (1,000) Medium, else nothing. The key ends only if that
   level is at least the trace's stop confidence (Medium by default; the order is Low, Medium,
   High, Certain): "Likely service (busy wallet)", kind `endpoint`, category unidentified
   service, an inference (`service.busy_wallet`) at that level, with the evidence "address has
   *T* transactions and *K* token transfers (busy wallet)" and "counted over the address's whole
   history to date, not only up to this transfer", where *T* and *K* are the counts in decimal
   digits without separators, each preceded by "at least " when it is a lower bound.
4. Otherwise, or without facts, the step goes on.
Each such lead is made by rule 9: it holds everything that reached the key, those at the hop
limit included (a hop-limit lead of the key, if any, is emptied into it), with rule 9's route,
time and mixing point; its claim and confidence are the ones above whatever the mixing. With
several keys at one address, each key is checked at its own first step with the same facts, so
all end alike (except where rule 15 or a busy history is per key).

**15. Deposit addresses (forward).** At each forward work step of a key whose address is not the
seed address, after its history is read (rule 4 step 4) and before it is replayed:
1. The history's outgoing transfers (rule 2: up to the as-of block, transfers to itself left out;
   fees are not transfers) are looked at. With none, or with two different recipients among
   them, the key is not a deposit address and the check ends.
2. Their one recipient *D* is the candidate collecting wallet. With labels on, its label decides
   first (rule 21). Else its facts are read (rule 13 b).
   *D* is a **service wallet** when it has facts, holds no contract code (a smart-contract wallet
   is not one either) and its activity (rule 14 step 3) is at least `ACCOUNT_SERVICE_MEDIUM`
   (1,000), whatever the stop confidence.
3. The sweep test, on the whole history in order (traced or not; fees left out): a balance starts
   at 0. An incoming transfer adds its amount (if the balance would pass 2¹²⁸ − 1, the key is not
   a deposit address), and its sender is noted if not noted yet. An outgoing transfer of *P*:
   what is left is the balance less *P*, at least 0; if what is left × 1,000 is more than *P* ×
   `SWEEP_LEFTOVER_PER_MILLE` (10) (products exact), the key is not a deposit address; else the
   balance becomes what is left and it is one **sweep**. The **outside senders** are the noted
   senders other than *D*. The key is a deposit address when there is at least one sweep, at
   least one outside sender, and *D* is a service wallet.
4. Confidence: High with at least `DEPOSIT_HIGH_SWEEPS` (3) sweeps and at least
   `DEPOSIT_HIGH_SENDERS` (2) outside senders, else Medium. Evidence, in this order: "every
   payment from this address (*s*) forwarded its whole balance to *D*", "it received from *n*
   other address(es)", "*D* is a busy or labelled service wallet" (*s* the sweeps, *n* the
   outside senders, in decimal digits; *D* as the report writes addresses).
5. **Gas funding**, for a token key only (never the native coin): the first page of the address's
   native-coin history is read (the page a native history read starts with, as the source pages
   it; only that page). Of its transfers into the address from another address, of more than 0,
   in a block at or before the as-of block, the one with the lowest position (block, then the
   transaction's position in it, then index; of equal ones the first the page lists) names the
   **funder**. If the funder is *D*, the evidence "its first *native* (for fees) came from *D*
   too" is added and the confidence becomes High; if another address *F*, "its first *native*
   (for fees) came from *F*" is added and the confidence stays (*native* is ETH on Ethereum, TRX
   on Tron). With no such transfer nothing is added. This page is not a history read: it counts
   neither toward `max-addresses` nor in the report's histories, and it is read again at every
   step that reaches this point (requests only).
6. The key ends "Likely service: deposit address" (rule 9): kind `endpoint`, category
   unidentified service, an inference (`account.deposit_address`) at that confidence with that
   evidence (with labels on, when *D*'s label stops: rule 21's title, category, confidence and
   evidence).
The history and *D*'s facts do not change during a trace, so the outcome is the same at every
step: it decides at the first step that reaches it. Keys of the seed address are never checked.

**16. Swaps forward.** An outgoing transfer from the key's address *A* to *C*, followed by rule 7
(*dE* at least the minimum branch), is a **swap** when *C*'s label does not stop, or stops as a
DEX or DeFi protocol (labels on, rule 21; else *C*'s facts are not read and it is not a swap),
*C*'s facts (rule 13 c) say it is a contract that is not a smart-contract wallet, and the lookup
of the transfer's transaction lists at least one transfer to *A* (from any sender, not only *C*)
of more than 0 in an asset other than the key's (Terms, "same asset"). Those are the **received** transfers, in lookup order. A
small branch is never tested (it stays a small branch to *C*). Otherwise rule 7's plain flow and
traced inflow of *C*'s key follow (a payment to a contract that paid nothing back reaches *C*'s
key, which then ends by rule 14). A swap, with this transfer's increase *dA*, *dE*, *dC* (rule
7), hop *h* (the hop of the traced inflow with the largest part in it, as rule 7 chooses it,
plus 1) and path *p* (that inflow's path, plus this transaction unless it is already last):
1. **Sent** is the sum of the lookup's transfers from *A* in the key's asset in this transaction
   (to anyone; the sum stops at 2¹²⁸ − 1, §5.1), or the transfer's own amount (as its history
   gives it) if that is larger.
2. It is counted in the report's `swaps` once per transaction, address *A* and contract *C*, however
   many replays or outflows pass through it.
3. **Via** is, with labels off, *C*'s verified contract name, else "contract *C*". The swap marker
   (`swap` on flows) is *C* with the verified name (none without one). With labels on, *C*'s label
   title comes first in both (rule 21).
4. Its **mixing point** *m* is the payment's own (§6, "A payment") or, if that is none, this
   transaction.
5. A flow (role payment): this transaction, hop *h*, the transfer's time (from the history), from
   *A* to *C*, the key's asset, amount *dA*, transfer amount the transfer's, seed equivalent *dE*,
   `certain` *dC*, note "swapped via *via*", mixing point *m*, the swap marker. No traced inflow
   of *C*'s key is made: the contract is not reached.
6. *dE* is apportioned (§5.1) over the received transfers with equal weights: each gets *dE* ÷ *n*
   rounded down, and the remainder goes to the first. The transfers' amounts and values do not
   weigh.
7. For each received transfer *r*, in lookup order: its **amount** is *r*'s amount × *dA* ÷ sent,
   rounded down. A flow (role swap): this transaction, hop *h*, the same time as the payment flow,
   from *r*'s sender to *A*, *r*'s asset, that amount, transfer amount *r*'s, seed equivalent its
   share, `certain` 0, note "*S* funds swapped for *R* via *via*: the traced share of what was
   sent, applied to what came back" (*S* the symbol of the key's asset, *R* of *r*'s), mixing
   point *m*, the swap marker. Then a traced inflow of *A*'s key in *r*'s asset (a key not yet
   reached takes *r*'s asset and is placed last in the order of keys, rule 3): position from the lookup, other side *r*'s sender, time
   *r*'s, that amount, its share, `certain` 0, hop *h*, path *p*, mixing point *m*, transfer amount
   *r*'s, numbered by the lookup. It joins a traced inflow the key already has as in "Reaching a
   key again" (Terms) and adds its share, at least 1, to the key's pending amount (rule 3).
The payment flow comes first, then for each received transfer its flow and its traced inflow. The
new key is worked on like any other: rule 14 at its first step (its address is *A*, already
read, so nothing is read and it ends only if *A*'s other keys would), its own history, rule 15
unless *A* is the seed address, and the replay, where rule 5 matches its traced inflow (by the
first pass where the history numbers the transfer as the lookup does, as Ethereum token and WETH
histories do; else by the second). A later replay that raises the same outflow's increase makes
it a swap again with the new increase: new flows and shares, whose traced inflows join those made
before (their amounts add up to at most each received transfer, their seed equivalents in full);
`swaps` does not grow.

**17. Swaps backward.** A key that rule 14 ends as "Sent to a contract" (a contract that is not a
smart-contract wallet) is a **swap key**; with labels on, so is a key that rule 20 ends at a
label that stops as a DEX or DeFi protocol when its facts (rule 13 d, or read before) say it is a
contract that is not a smart-contract wallet. A key ended at any other label that stops never
is. Its swap test is made at its first step before its lead is made (rule 10 step 2a), and
again at every later step of the key, before its lead is recomputed (rule 10 step 0). A busy wallet, a data error or the zero address is never a swap key,
nor is an address without facts (checks off, or the check budget spent before its first step):
it is followed as a plain address (its history traced back) and never becomes a swap key later.
A swap key's later tests use the facts read at its first step: the budget never changes them.
The test takes the key's traced outflows in target order; for each:
1. It is passed over if its amount and its seed equivalent are both at most what was already
   traced back of it (by an earlier test).
2. Its recipient *R* is its other side. The **given** transfers are the lookup's transfers of its
   transaction from *R* (to anyone, not only to this contract) of more than 0 in an asset other
   than the key's, in lookup order. With none, it is not a swap: it stays in the key's lead.
3. A swap is counted in `swaps` once per transaction, *R* and this key's address. The traced
   outflow's whole amount and seed equivalent are recorded as traced back (what was traced back
   as certain does not change). Its increase is *a* = its amount less what was traced back of its
   amount before, at least 0, and *e* likewise for its seed equivalent. **Received** is the sum of
   the lookup's transfers to *R* in the key's asset in this transaction (from anyone; the sum
   stops at 2¹²⁸ − 1, §5.1), or *a* if that is larger. *e* is apportioned over the given transfers with equal weights (the remainder
   to the first).
4. For each given transfer *g*, in lookup order: its amount is *g*'s amount × *a* ÷ received,
   rounded down (0 when received is 0, which happens only when *a* is 0). A flow (role swap): this
   transaction, hop the traced outflow's (not plus 1), *g*'s time, from *R* to *g*'s recipient,
   *g*'s asset, that amount, transfer amount *g*'s, seed equivalent its share, `certain` 0, note
   "*S* came out of a swap: traced back through the *G* given for it" (*S* the symbol of the
   key's asset, *G* of *g*'s), mixing point the traced outflow's or, if it has none, this
   transaction, swap marker *g*'s recipient (named by its label's title when it has a label,
   rule 19, with labels on; else from its facts if a check read them before, at (a) to (d),
   never (e); else unnamed). Then a traced outflow of *R*'s key in *g*'s asset (a key not yet reached takes
   *g*'s asset and is placed last in the order of keys, rule 3):
   position from the lookup, other side *g*'s recipient, time *g*'s, that amount, its share,
   `certain` 0, the traced outflow's hop and path unchanged, that mixing point, transfer amount
   *g*'s, numbered by the lookup; it joins as in "Reaching a key again" and adds its share, at
   least 1, to *R*'s key's pending amount.
No minimum-branch test and no hop-limit test is made here: a share below the minimum branch is
still a flow and a traced outflow (rule 10 may make it a small branch one step back, at *R*), and
a traced outflow at the hop limit passes through and ends at *R*'s key, whose traced outflows are
then at the hop limit. The key's lead (rule 9) holds what reached it less what was traced back,
so swapped traced outflows leave it; its route, time and mixing point are still taken from all
of them. If every traced outflow was a swap, it holds nothing and is dropped (rule 12).

**18. Wrapping and unwrapping ether (Ethereum).** No rule of its own: wraps and unwraps are swaps
at the WETH contract under rules 16 and 17, because of how the data shows them. In the lookup,
WETH's `Deposit(dst, wad)` is a WETH transfer of *wad* from the WETH contract to *dst* and
`Withdrawal(src, wad)` a WETH transfer of *wad* from *src* to the contract, numbered by log index
like token transfers (asset WETH, 18 decimals), and the ether is listed as ether transfers (the
value sent to the contract, the ether it pays back as an internal transfer). In an address's WETH
history the same moves are WETH transfers from and to the contract, never a mint or a burn; its
ether history lists the ether it sent to the contract and the ether the contract paid back. So
forward, ether paid to the WETH contract in a transaction that pays the address WETH is a swap
into its WETH key, and WETH paid to the contract in a transaction that pays it ether back is a
swap into its ether key; backward, ether or WETH that the WETH contract paid is traced back
through the WETH or ether its recipient gave. A wrap or unwrap made by a router credits or debits
the router, not its caller. Tron has no such events: a payment there is a swap only as rule 16
reads the lookup.

**19. Labels (data).** With labels on, the trace looks addresses up in a label index. A lookup
returns at most one label: the address, an **entity** (a name; may be empty), a **category**, a
**note** (or none) and a claim, which is an attribution: a **source** (the id of the pack it came
from), a confidence, an **as of** date (the pack's, or none) and a **url** (where it can be
checked). These rules take the answers as data: the recording keeps every address the trace
looked up and its answer, a label or none (`labels`, keyed by address), and a reference reads
them from there, never from the packs. An address looked up that the recording has no answer for
is a missing read. A recording made before labels were kept has no `labels`: the reference
refuses it with labels on (the app's replay then asks the label index it is given). How the
app's index answers, below, says where the recorded answers came from.
- The built-in index is every pack in `data/labels/*.toml`, loaded in file-name order (byte
  order). A pack has a `[pack]` table (`id`, `source`, `category`, `confidence`, optional `as_of`)
  and `[[group]]` tables (`entity`, optional `category`, `confidence`, `source` and `note`, and
  address lists per chain: `bitcoin`, `ethereum`, `tron`, `arbitrum`, `optimism`, `base`). Each
  address of a group is one label of that chain only (an Ethereum-form address is kept in lower
  case; the same hex address on Ethereum and on a rollup is two addresses): entity, the group's
  category, confidence and source where it states them, else the pack's; note the group's; url
  that source; as of the pack's. A label equal in every field to one the address already has from
  the same pack is not added again. A pack whose id was already loaded replaces it: the old
  pack's labels are removed and the new ones added after all others. The app loads the user's
  own packs (pack id `user`) and an updated OFAC list (pack id `ofac-sdn`, replacing the built-in
  snapshot) after the built-in packs; a recording made with them needs them too.
- Of an address's labels the lookup returns the first by: higher confidence (Certain, High,
  Medium, Low); then category sanctioned before any other; then pack `user` before any other;
  then the order they were added.
- Category names, as titles show them: exchange, token issuer, mixer, bridge, DEX, DeFi protocol,
  swap service, payment processor, wallet service, mining pool, gambling, darknet market, scam,
  ransomware, hack / theft, terrorist financing, sanctioned, individual, unidentified service
  (in pack files `exchange`, `token_issuer`, … `unknown_service`, snake case).
- A category is an **endpoint** unless it is individual, ransomware, hack / theft, scam or
  terrorist financing. A label is a **sanctioned person's** when its category is sanctioned and
  its note, split at `;`, has a part that is `Individual` once white space around it is removed.
  A label **stops** when its category is an endpoint, it is not a sanctioned person's, and its
  confidence is at least the trace's stop confidence. It is **followed through** when its
  category is not an endpoint or it is a sanctioned person's, and its confidence is at least the
  stop confidence. A label below the stop confidence does neither.
- A label's **title** is "*entity* (*category*)", or "*category*" when the entity is empty. Its
  **evidence** is "labelled *entity* by *source*" ("labelled by *source*" when the entity is
  empty), then " (as of *as of*)" when it has a date, then ": *url*" when it has a url.

**20. Labels at a key's first step** (rule 4 step 2a, rule 10 step 2a), after the zero-address
test and before the facts of rule 14. Forward the seed address is **exempt**; backward no
address is.
1. The key's address is looked up (rule 19).
2. A label that stops, at an address that is not exempt: the label is added to the labels seen
   (rule 22) and the key ends at it (rule 9): kind `endpoint`, title the label's title, category
   the label's, claim the label's attribution and confidence the label's, whatever the mixing.
   No facts are read (rule 13 a). Backward, rule 17's swap-key test follows (a key ended at a
   label that stops as a DEX or DeFi protocol can be a swap key).
3. Otherwise a label that stops (at the exempt seed address) is kept as the **start label**; the
   address is **followed through** when its label is; any label found is added to the labels
   seen; and rule 14 follows, changed in two places: at its step 2 a contract that is not a
   smart-contract wallet ends at the start label, made as in step 2 of this rule, where there is
   one (a trace started at a bridge contract ends at the bridge, rule 23), else as "Sent to a
   contract"; its step 3 (busy by counts) is skipped also at an address followed through.
   Without facts (address checks off, or the check budget spent) the start label is never used:
   the seed address is then followed like a plain address whatever its label (kept as it is: a
   trace started at a labelled bridge or other stopping contract with checks off follows the
   contract, and usually ends at the history limit, rule 4 step 4).
An address followed through is followed whatever its activity: a busy history (rule 4 step 4,
rule 10 step 4) ends its key "Not followed: data error (the address has more than N movements of
*symbol*; raise the history limit)" as at the seed address forward, never as a busy wallet. Its
deposit check (rule 15) is made as at any address other than the seed address.

**21. Labels elsewhere in the trace.**
- **Deposit check** (rule 15 step 2): the candidate *D* is looked up. If its label stops and its
  category is not one that collects deposits (exchange, token issuer, swap service, payment
  processor, wallet service, gambling, darknet market, sanctioned, unidentified service), the key
  is not a deposit address and the check ends; *D*'s facts are not read. If its label stops and
  its category collects deposits, *D* is a service wallet and its facts are not read. Otherwise
  (no label, or one that does not stop) rule 15 step 2 decides. A key that then ends as a
  deposit address of a *D* whose label stops gets the title "Likely *title*: deposit address"
  (*title* the label's title), the label's category, and the confidence of rule 15 (after gas
  funding) or the label's, whichever is lower; its evidence is rule 15's (gas funding included)
  followed by the label's evidence; heuristic `account.deposit_address`. Only then is *D*'s label
  added to the labels seen.
- **Swaps forward** (rule 16): when the recipient *C*'s label stops and its category is neither
  DEX nor DeFi protocol, the payment is not tested for a swap: *C*'s facts are not read (rule 13
  c) and the payment is rule 7's plain flow and traced inflow of *C*'s key (which then ends at
  the label, rule 20, unless *C* is the seed address). Otherwise the test is rule 16's, and its
  *via* and swap marker are named by *C*'s label (any category, any confidence): *via* is the
  label's title, else the verified contract name, else "contract *C*"; the marker's name is the
  label's title, else the verified name, else none.
- **Swaps backward** (rule 17): see that rule; the swap marker of a given transfer is named by
  its recipient's label title first.
- **Bridges**: rules 23 and 24 read the labels of the bridge and of the contracts in its
  records.
Labels are read nowhere else. A label found at a swap contract, at a bridge record's contract, or
at a deposit check that does not end its key is not added to the labels seen.

**22. Labels seen.** The report lists the labels added (rule 20 steps 2 and 3, rule 21's deposit
address), one per address (the first added; a later one at the same address is not listed), in
the order first added: address, entity, category, claim.

**23. Bridge exits (forward).** After the leads are put in order (rule 12), each lead of kind
`endpoint` and category bridge (a key ended at a bridge label that stops, rule 20; a deposit
address is never of category bridge, rule 21), in lead order, gets its **exits**. Let *B* be the
lead's address and *X* its asset (token contract).
1. Its transfers into the bridge, in order. First, if *B* is the seed address and *X* is the seed
   asset (same token contract): each seed transfer whose share is above 0 (rule 1), in seed
   order, as (seed transaction, its sender, its transfer amount, its share). Then each flow of
   the report, in report order, whose recipient is *B*, whose asset is *X* and whose amount is
   above 0. Each entry is one transfer: a seed transfer is numbered by the lookup, a flow's
   transfer as rule 7 (or rule 16) numbered it (a payment by the sender's history, a swap's by
   the lookup). A flow joins the entry already listed that is the same transfer: same
   transaction and sender, and the same index when both are numbered alike, or the same
   transfer amount when one is numbered by the lookup and the other by a history (§4, "Same
   transfer, two sources"). Its traced part then grows by the flow's amount (the sum stops at
   2¹²⁸ − 1). Else it is listed last as (its transaction, its sender, its transfer amount, its
   amount). Two transfers are never one entry, whatever their amounts.
2. Each entry is one exit: its transaction, sender, *B* as bridge, the lead's asset, its traced
   part, its transfer amount, the outcome of rule 24 for it (from that transaction's lookup), and
   no arrival (rule 25).
The lead (its amounts, claim and route) does not change: the exits only say what the bridge
recorded. A lookup read here that the trace had not read is not a history read. Backward traces
have no exits; leads of any other kind or category have none.

**24. A bridge's record of a transfer** (§4.4). The data are the transaction's lookup: its chain;
its transfers in lookup order, each with its asset (token contract; none for the native coin),
sender, recipient, amount and **index** (log index for tokens and WETH; for ether, the order its
source gives); whether its source lists ether moved by contracts there (`internal_unlisted`,
Arbitrum One and OP Mainnet); and its **records** (`bridge_deposits`): the deposit and
withdrawal records its source decoded from the receipt, in its order, each with its log index,
protocol, recording **contract**, **relay** contract (or none), **depositor** (or none),
recipient, token (none for ether), the token there, amount, **fee** (a stated amount or none, and
whether the bridge took a fee the record does not state, its **unstated** fee), arrival
reference, withdrawal reference, chain, the swap it asks for, and Wormhole's message (its
sequence and message fee among the rest) — or no records (read without them). Decoding records
from a receipt is data reading, not tracing (§4.4; "Verify facts" checks it with its own
decoder); these rules take the records as given. One exit is matched: sender *F*, bridge *B*,
asset *X*, transfer amount *k*. All numbers in texts are in decimal digits.

Terms of this rule:
- An address's **bridge label** is its label (rule 19) when the category is bridge, the entity
  is not empty, and its confidence is at least the trace's stop confidence (as the lead's label
  must be to stop). *N* is the entity of *B*'s bridge label; an address is **of the bridge**
  when its bridge label's entity is *N* (a weaker label of the same entity, or one without an
  entity, never makes an address of the bridge).
- *R* is the records whose contract is of the bridge and whose relay is none or of the bridge,
  in record order.
- A record **covers** an amount *a* when its amount plus its stated fee (0 if none) is *a* (a sum
  past 2¹²⁸ − 1 covers nothing), or, with an unstated fee, when *a* is at least its amount.
- A record **names** *F* when it has no depositor, when its depositor is *F*, or, for a record
  that is neither a withdrawal nor Wormhole's, when its depositor is *F*'s alias: *F* plus
  `0x1111000000000000000000000000000000001111` modulo 2¹⁶⁰, written `0x` and 40 lower-case hex
  digits.
- **Wormhole's** records are those of protocol Wormhole or Wormhole transfer-with-payload.
- **into**(*Y*, *a*): the lookup's transfers in asset *Y* of amount *a* whose recipient is of the
  bridge and whose sender is not, in lookup order.
- *W* is the chain's WETH9 when *X* is the native coin: Ethereum
  `0xc02aaa39b223fe8d0a0e5c4f27ead9083c756cc2`, OP Mainnet and Base
  `0x4200000000000000000000000000000000000006`; none on Arbitrum One and Tron, and none when *X*
  is a token.
The first step that gives an outcome ends the rule; "not recorded: …" gives that reason.
1. The chain is not Ethereum, Arbitrum One, OP Mainnet or Base: not recorded: "bridge records are
   not read on *chain*" (*chain* "Tron").
2. *B* has no bridge label: not recorded: when *B*'s label is of category bridge with an empty
   entity, "*B*'s bridge label names no bridge (its entity is empty): which contracts are the
   same bridge, and so which records are its, is not known"; else "*B* is not a labelled
   bridge".
3. The lookup has no records: not recorded: "the transaction was read without its deposit
   records (read again to see them)".
4. *M* is the records of *R* in asset *X* that cover *k* and name *F*, in record order.
5. If a record of *M* has no depositor, *M* becomes the result of pairing by amount (24a) in *X*
   for *k*. Else, if a record of *M* is Wormhole's (it then has a depositor), *M* becomes the
   result of 24b.
6. If *W* exists and *M* is empty: if *R* has a record of Wormhole's, *M* and the **wrap** come
   from 24d; else, if *R* has a record of token *W* without a depositor that covers *k*, from 24c.
7. If a record of *M* has an unstated fee: let *c* be the number of the lookup's transfers in *X*
   from *F* to an address of the bridge (any amount). If *c* is more than 1 or *M* has more than
   one record: not recorded: "*N* recorded *m* deposit(s) by this sender without stating its fee,
   and the sender made *c* transfer(s) of the asset into it in the transaction: which record is
   this transfer's is not shown" (*m* the records in *M*).
8. *M* is empty: not recorded, with the first that applies: the lookup's list of records is
   empty: "the transaction has no deposit record this app reads (a bridge, a version of one or a
   method it does not decode, or not a deposit)"; *R* is empty: "the transaction's *n* deposit record(s)
   are not by contracts of *N*" (*n* all the lookup's records); no record of *R* is in *X* nor,
   where *W* exists, in *W*: "*N*'s *n* deposit record(s) in the transaction that this app read
   are all of another asset than this transfer's: a deposit of funds converted first (a swap) is
   not paired with the transfer" (*n* the records of *R*); else: "none of *N*'s *n* deposit
   record(s) in the transaction is for this transfer (asset, amount and depositor)" (*n* the
   records of *R*).
9. Two records **say the same** when they agree in every field but their log index, arrival
   reference, withdrawal reference and Wormhole sequence. If a record of *M* does not say the
   same as the first: **ambiguous**, with the recipients of *M*, sorted as text, each once.
10. Else **recorded**: destination the entity of the bridge label of the first record's contract,
    destination claim that label's claim (an attribution), the record the first of *M*,
    `identical` the number of other records in *M*, and the wrap of step 6 if any.
The report holds the outcome (`recorded`, `ambiguous` or `not_recorded`, as above); "recorded for
0x… through *bridge*" is how the app shows a recorded one, not a text of the report. A recorded
outcome states what the bridge's contract recorded (its recipient and amount are facts of the
record); its destination is the label's attribution.

**24a. Pairing by amount** (in asset *Y* for amount *a*; ADR-0031):
1. *U* is the records of *R* in *Y* that cover *a* (whatever they name). If one has no depositor
   and an unstated fee: not recorded: "a record of *N* names neither the depositor nor the fee:
   which transfer paid it is not shown". Else, if one has a depositor: not recorded: "*N*
   recorded deposits of this amount of the asset in the transaction that name the depositor and
   others that do not: which is this transfer's is not shown".
2. *Y* is the native coin and the lookup is `internal_unlisted`: not recorded: "*N*'s record does
   not name the depositor, and the source lists no ether moved by contracts on *chain*: how many
   transfers of the amount went into it is not known".
3. *I* = into(*Y*, *a*). No transfer of *I* is from *F* to *B*: not recorded: "*N*'s record does
   not name the depositor, and this transfer is not among the transaction's transfers of the
   asset into it from outside it".
4. *I* and *U* differ in number: not recorded: "*N* recorded *u* deposit(s) of this amount of the
   asset in the transaction, not naming the depositor, and the transaction made *i* transfer(s)
   of that amount into it from outside it: a record that does not name the depositor is paired
   with a transfer only when there are as many of each".
5. The bridge must pass on *Y* (24e). The result is *U*.

**24b. Wormhole's records that name their caller** (ADR-0033), in *X* for *k*:
1. *V* is the records of *R* in *X* that cover *k*. If one has no depositor: not recorded: "*N*
   recorded deposits of this amount of the asset in the transaction that name the depositor and
   others that do not: which is this transfer's is not shown". *Mine* is those whose depositor is
   *F* itself (never its alias).
2. *I* = into(*X*, *k*). No transfer of *I* is from *F* to *B*: not recorded: "this transfer is
   not among the transaction's transfers of the asset into *N* from outside it".
3. *o*, the transfers of *I* from *F*, differs from the number of *Mine*: not recorded: "*N*
   recorded *m* deposit(s) of this amount of the asset naming this sender as its depositor, and
   the sender made *o* transfer(s) of that amount into it in the transaction: a record is paired
   with a transfer only when there are as many of each".
4. *I* and *V* differ in number: not recorded: "*N* recorded *v* deposit(s) of this amount of the
   asset in the transaction, and the transaction made *i* transfer(s) of that amount into it from
   outside it: a record is paired with a transfer only when there are as many of each".
5. The bridge must pass on *X* (24e). The result is *Mine*.

**24c. Ether paid for records of WETH** (ADR-0032 point 3), for *k*:
1. *U* as 24a step 1 in *W* for *k* (with its two reasons).
2. The lookup is `internal_unlisted`: not recorded: "*N*'s record is of WETH and does not name the
   depositor, and the source lists no ether moved by contracts on *chain*: whether its contracts
   wrapped this ether is not known".
3. *W* is of the bridge: not recorded: "*N*'s record is of WETH, and the WETH contract is labelled
   as one of its contracts: not paired".
4. *E* = into(native, *k*). No transfer of *E* is from *F* to *B*: not recorded: "*N*'s record is
   of WETH and does not name the depositor, and this transfer is not among the transaction's
   transfers of ether into it from outside it".
5. The **wraps** are the lookup's transfers of token *W* from *W*, of amount *k*, to an address of
   the bridge, in lookup order. Their number differs from *E*'s: not recorded: "*N*'s record is of
   WETH, and its contracts were credited *w* wrap(s) of this amount of ether in the transaction,
   which made *e* transfer(s) of that amount of ether into it from outside it: ether is paired
   with a wrap only when there are as many of each".
6. For each contract the wraps credit, in text order: if *R* has a record of ether (any amount)
   made by it: not recorded: "*N*'s contract *c* was credited a wrap of this amount and also
   recorded a deposit of ether in the transaction: whether the ether it wrapped is this transfer's
   is not shown"; if its ether transfers to *W* of amount *k* are fewer than its wraps: not
   recorded: "*N*'s contract *c* was credited *w* wrap(s) of this amount and paid the WETH contract
   *p* transfer(s) of that amount of ether in the transaction: what it wrapped is not shown".
7. The bridge must pass on ether (24e).
8. *I* = into(*W*, *k*); its number differs from *U*'s: not recorded: "*N* recorded *u* deposit(s)
   of this amount of WETH in the transaction, not naming the depositor, and the transaction made
   *i* transfer(s) of that amount of WETH into it from outside it (its wraps among them): a record
   that does not name the depositor is paired only when there are as many of each".
9. The bridge must pass on *W* (24e). The result is *U*, and the wrap: WETH *W*, the first wrap's
   index and recipient (`credited`), `others` the number of wraps less 1, nothing returned, no
   message fee.

**24d. Ether into Wormhole's token bridge** (ADR-0033), for *k*:
1. *H* is Wormhole's records of *R*, in record order; *T* the first's contract (the token bridge).
   One made by another contract: not recorded: "*N*'s records in the transaction were made by more
   than one contract: not paired".
2. *B* is not *T*: not recorded: "*N*'s records are its token bridge's (*T*), which wraps the ether
   paid into it; this ether went to *B*, another of its contracts: not paired".
3. The lookup is `internal_unlisted`: not recorded: "the source lists no ether moved by contracts
   on *chain*: whether *N*'s token bridge wrapped this ether is not known".
4. *W* is of the bridge: not recorded: "*N*'s records are of WETH, and the WETH contract is
   labelled as one of its contracts: not paired".
5. The **core** is the first record's relay, and *f* the message fee: unless the core exists and
   every record of *H* has the same message fee, stated (a record without Wormhole's message, or
   whose fee is not stated, counts as one without), not recorded: "the message fee of *N*'s core
   contract at the block was not read the same before the block and after it: how much of the
   ether the token bridge passed on to it is not known".
6. The **split** of *a* wei: with *n* = *a* − *f* (none if *a* < *f*) and *r* = *n* mod 10¹⁰, it
   is (*r* sent back, *n* − *r* wrapped) when *n* > *r*, else none.
7. The **moves** are the lookup's ether transfers to or from *T* whose sender is not their
   recipient, in lookup order. For each move to *T*, in order: its sender is of the bridge: not
   recorded: "*N*'s contract *s* sent ether to its token bridge in the transaction: how the token
   bridge's ether was used is not shown"; its amount is *f* and *f* > 0: (core, *f*) is
   **expected**; else its split is none: not recorded: "*N*'s token bridge was paid *a* wei by *s*
   in the transaction, which it does not wrap (not more than one of Wormhole's units, 10^10 wei,
   beyond the core's message fee of *f* wei): how its ether was used is not shown"; else with its
   split (*r*, *w*): (its sender, *r*) is expected when *r* > 0, (*W*, *w*) is expected, (core,
   *f*) is expected when *f* > 0, and *w* is a **wrap amount**.
8. The moves from *T*, as (recipient, amount), differ from the expected ones as multisets: not
   recorded: "*N*'s token bridge's moves of ether in the transaction are not those its code makes
   for the ether paid into it (to each caller the part below Wormhole's units of 10^10 wei, the
   core's message fee of *f* wei to the core, the rest to WETH): how its ether was used is not
   shown".
9. The **credits** are the lookup's transfers of token *W* from *W* to an address of the bridge.
   Their amounts differ from the wrap amounts as multisets, or one credits another address than
   *T*: not recorded: "*N*'s contracts were credited *c* wrap(s) by WETH in the transaction, not
   the *w* its token bridge's code makes of the ether paid into it, of the same amounts: what it
   wrapped is not shown".
10. No move is from *F* to *T* of amount *k*: not recorded: "this transfer is not among the
    transaction's transfers of ether into *N*'s token bridge: not paired".
11. *f* > 0 and *k* = *f*: not recorded: "this ether is the message fee of *N*'s core contract at
    the block (*f* wei, read from it), which the token bridge passed on to the core, as it does
    with a message it publishes: not a deposit".
12. (*r*, *w*) is *k*'s split. *Wrapped* is "*N*'s token bridge sent *r* wei of this ether back and
    wrapped *w* wei" when *r* > 0, else "*N*'s token bridge wrapped *w* wei of this ether". *V* is
    the records of *H* of token *W* that cover *w*. None: not recorded: "*wrapped* as WETH, and none
    of its records in the transaction is of that amount of WETH (with its fee)".
13. *I* = into(*W*, *w*). If a record of *V* has a depositor: if another has none, not recorded:
    "*wrapped* as WETH, and *N* recorded deposits of that amount of WETH that name the depositor
    and others that do not: which is this transfer's is not shown"; *Mine* is those whose
    depositor is *F*; *o* is the transfers of *I* from *F* plus *F*'s ether transfers to *T* whose
    split wraps *w*; *o* differs from the number of *Mine*: not recorded: "*wrapped* as WETH, and
    *N* recorded *m* deposit(s) of that amount of WETH naming this sender as its depositor, which
    paid it *o* such amount(s) of ether or WETH in the transaction: a record is paired only when
    there are as many of each"; the paired records are *Mine*. Else they are *V*.
14. *I* and *V* differ in number: not recorded: "*wrapped* as WETH, and *N* recorded *v*
    deposit(s) of that amount of WETH in the transaction, which made *i* transfer(s) of that
    amount of WETH into it from outside it (its wraps among them): a record is paired only when
    there are as many of each".
15. The bridge must pass on *W* (24e). The result is the paired records and the wrap: WETH *W*,
    of the credits of *w* the one with the lowest index (of equal ones the first in lookup order)
    for its index, `credited` *T*, `others` the credits of *w* less 1, `returned` *r* when *r* > 0,
    `message_fee` *f* when *f* > 0.

**24e. The bridge passes on asset *Y*** (ADR-0032 point 2), or not recorded with the first reason:
1. The **moves** are the lookup's transfers in *Y* whose sender is not their recipient and whose
   sender or recipient is of the bridge, ordered by index (equal indexes in lookup order). The
   **recording contracts** are the contracts of *R*'s records in *Y*.
2. The first move from a recording contract to an address of the bridge: "*N*'s contract *s*,
   which made a record of the asset, sent some of it to its contract *t* in the transaction: what
   paid the records is not shown".
3. For each recording contract *c*, in text order: for each of its records in *Y*, in record
   order, what it took is its amount plus its stated fee; a record with an unstated fee (or whose
   sum passes 2¹²⁸ − 1): "*N*'s contract *c* made a record of the asset that does not state what
   it took: what paid its records is not shown". Then if what its records took and the amounts of
   the moves to *c* differ as multisets: "*N*'s contract *c* made *r* record(s) of the asset and
   received *p* transfer(s) of it in the transaction, not one of each record's amount: what paid
   its records is not shown".
4. Every other contract of the bridge keeps a list of amounts, empty at first. Through the moves
   in order: a move from such a contract removes one entry equal to its amount from the sender's
   list, and with none: "*N*'s contract *s*, which made no record of the asset, did not pass on
   what it received of it: it sent an amount it had not received before in the transaction (from
   a balance it held): what paid the records is not shown"; then a move to such a contract adds
   its amount to the recipient's list.
5. The first contract, in text order, whose list is not empty: "*N*'s contract *c*, which made no
   record of the asset, did not pass on all it received of it in the transaction: what paid the
   records is not shown".

**25. Arrivals.** Reading where a recorded deposit or withdrawal arrived (§4.4, ADR-0026,
ADR-0027) is not part of the trace: the app does it after the trace, on the other chain, from the
record's own references (`read_arrivals`), and it sets each exit's arrival. These rules give the
report as the trace makes it, every exit without an arrival. A reference may add one case: an
exit recorded with `identical` above 0 whose record has a withdrawal reference or an arrival
reference gets the arrival "not known": "the transaction has *n* identical *withdrawals* (with a
withdrawal reference) or *deposits* (else), each with its own transaction on *chain*: which of
them is this transfer's is not known" (*n* = `identical` + 1; *chain* the withdrawal's chain, else
the arrival reference's). Every other outcome (arrived, not delivered, not known with another
reason) is a fact of the other chain that the recording does not hold in full (it keeps only the
arrivals found, `arrivals`, without what was read to find them or the other outcomes): it is
outside these rules and is checked by "Verify facts" there.

**26. Arbitrum One, OP Mainnet and Base.** Traced as Ethereum by rules 1 to 25 (Ethereum's
history order, the zero address `0x0000000000000000000000000000000000000000`, native coin ETH;
with labels, only the labels listed for that chain, rule 19; bridge records there are
withdrawals to Ethereum, matched by rule 24 like deposits, never by alias), except:
- Backward, on OP Mainnet and Base, the zero address at a native-coin key ends "Brought from
  Ethereum: ETH credited by a deposit through the *chain* portal" (*chain* "OP Mainnet" or
  "Base"), kind `mined`, a fact, instead of "Newly issued ETH" (on Arbitrum One, and for tokens,
  "Newly issued *symbol*").
- A native history may list unlisted ether (rules 27 to 29). Their sources list it on Arbitrum
  One and OP Mainnet, where they do not list ether moved by contracts; the rules apply wherever a
  page lists some, on any chain.

**27. Unlisted ether.** A page of a native-coin history may list **pieces** of unlisted ether:
a run of blocks (first and last), whether more ether reached the address than the page lists
(in) or more left (out), and how much. A history keeps the pieces of every page read, in page
order and within a page in its order, less those whose first block is after the as-of block (a
later last block is cut by rule 28). A traced inflow is **missing** from the history when the
history has no incoming transfer of its transaction from its sender (its other side) of its
transfer's amount; placing then counts that transfer's whole amount, whatever share of it is
traced. Placing counts the same traced inflows as the replay: those below the hop limit (an
inflow at the limit is other funds in the replay, rule 5, so its ether is placed like any other
untraced inflow). A native-coin key whose
history has pieces is **placed** at every work step that reaches rule 4 step 4b or rule 10 step
4b; a token key, or one without pieces, never is.
1. The address's facts are read first (rule 13 e). If they say it holds contract code (a
   smart-contract wallet too), or the read failed, its pieces are not placed, since its ether can
   also leave unlisted. Each piece, in the key's order, is **explained** when it is in and its
   amount equals the sum (stopping at 2¹²⁸ − 1) of the transfer amounts of the key's traced
   inflows below the hop limit that are missing from the history and in a block from its first
   to its last (backward a key has no traced inflows: the sum is 0); the first piece not explained ends
   the key "Not followed: *text*, so when it moved is unknown" (rule 29, the piece as the key
   holds it, its last block not cut to the as-of block); with every piece explained the step
   goes on with no placed pieces.
2. Otherwise the pieces are placed by balance (rule 28).

**28. Placing by balance.** The data are the address's native balance after a block, as the
source gave it (recorded in `balances`). The balance before block 0 is 0 and is not read. Each
balance is read once per address and kept for the whole trace; at most `MAX_BALANCE_READS` (200)
are read per address over the whole trace, and a balance needed after that, not read before,
makes the placement fail as **too many**.
- The **listed movements** are the history's movements (rule 2) with their block: an incoming
  transfer adds its amount, an outgoing transfer or a fee takes its amount. The **markers** are
  the blocks of the outgoing transfers and fees; backward, unless the rule is pro rata or poison,
  also of the incoming transfers; forward, also of every traced inflow of the key below the hop
  limit, each of which counts its transfer's amount as **missing** when it is missing from the
  history (rule 27), else 0. Markers are sorted, each block once.
- The unlisted amount of blocks *a* to *b* is the balance after *b*, less the balance after
  *a* − 1, less the sum of the listed movements in *a* to *b* (the balance after *a* − 1 is read
  before the one after *b*). This arithmetic is signed; amounts and balances past 2¹²⁷ − 1 count
  as 2¹²⁷ − 1, and the sums and differences stop at ±(2¹²⁷ − 1), never wrap.
- A work list holds runs (*a*, *b*, *P*), started with the key's pieces in order, each its own
  *P*, the **piece being placed**; the first is taken first. Taking (*a*, *b*, *P*): *b* is cut
  to the as-of block, and if *a* > *b* the run is dropped. *d* is the unlisted amount of *a* to *b*
  (a read that fails or is too many makes the placement fail, naming *P*, whose amount is known,
  and the run *a* to *b* being read, whose amount is not). *d* = 0: the run is dropped. Else *p* is the
  piece (*a*, *b*, in when *d* > 0 else out, |*d*|). An out piece makes the placement fail as
  **left**, naming *p*. When the missing amounts of the traced inflows in blocks *a* to *b* add up
  to *p*'s amount, *p* is **kept** (it is those inflows, already added where they arrived, rule
  5). Else, with no marker in *a* to *b*, *p* is kept and is **other** ether (an untraced
  inflow). Else if *a* = *b*, the placement fails as **same block**, naming *p*. Else, with *m*
  the marker at 0-based position ⌊*n* ÷ 2⌋ of the *n* markers in *a* to *b*, the runs (*a*,
  *m* − 1, *p*) if *m* > *a*, (*m*, *m*, *p*) and (*m* + 1, *b*, *p*) if *m* < *b* are taken next,
  in that order, before the rest of the list.
- A placement that succeeds: the kept pieces, in the order kept, become the key's pieces (the
  next placement starts from them), and the other ones are what the replay uses (rule 29). The
  first placement of an address that gives at least one other piece adds 1 to the report's
  `unlisted_placed` (once per address). A placement that fails ends the key "Not followed:
  *text*" (rule 29) followed by: same block ", in a block where the address also moved ether or
  traced funds reached it: their order within the block is unknown"; left ", so when it moved is
  unknown" (both with *p* as the piece); too many ", and placing it in *run* would take more than
  200 balance reads"; a failed read ", and its balance could not be read to place it in *run*
  (*error*)" (both with *P* as the piece; *run* "block *a*" or "blocks *a* to *b*", the run being
  read; a reference never meets a failed read: the recording lacks the balance). The key's pieces
  are then unchanged; the balances read stay read.

**29. Placed ether in the replay, and its texts.** The *text* of a piece is "*amount* *symbol*
more reached this address" (in) or "*amount* *symbol* more left this address" (out), then " in
block *a*" when its first and last block are one, else " in blocks *a* to *b*", then " than its
listed transfers show (its balance says so); *source* does not list ether moved by contracts".
*amount* is in the key's asset's decimals, with a decimal point only when needed and no trailing
zeros (1500000000000000000 wei of ETH is "1.5"); *source* is the name of the trace's data source
(`AccountProvider::name`: in a recording its `tx_source`, so a replay names the source the live
trace named; a recording without `tx_source` names "replay"). A lead whose title is "Not followed: …"
from rules 27 to 29 has kind `unexplored` with stop `unlisted` and, as its detail, the title
after "Not followed: "; it is made by rule 9 (ending a key) or below, and its claims are §6's for
leads not followed.
- **Forward** (rule 5): each other piece is an incoming transfer of other funds, after every
  movement of its last block (and after the traced inflows rule 5 sorts in or moves there). Its
  funds are other funds under every rule and in the lower bound (§5.1).
- **Backward** (rule 10 step 5): each other piece is a source. Sources are numbered: the
  history's incoming transfers in history order, then the other pieces in order of their last
  block (of equal ones, the order kept); this numbering is "source order" and "first"/"latest" in
  §5.1 (this numbering, not the replay's order, decides pro rata's remainder and those ties; it
  is kept as it is). In the replay a piece comes after every movement of the history in a block up to its last
  block and before the movements of later blocks; pieces between the same two movements come in
  numbering order. Route order (Terms) moves only the history's incoming transfers. A piece's part
  of a traced outflow is computed as any source's (weights, `certain`, mixing point). If its seed
  equivalent is below the minimum branch it is added to below-threshold, and no small branch is
  listed. Otherwise it is a lead at this key: "Not followed: *text*, so who paid it is unknown",
  with the part's amount, seed equivalent, `certain` and mixing point; a source one hop back, as a
  source flow is: hop count the traced outflow's plus 1, its path (no transaction added: who paid
  is not listed), transaction, other side and time the traced outflow's. A key has one such lead
  per title: a later part with the same title (the same piece, of any traced outflow, at any
  step) joins it: amounts, seed equivalents and `certain` parts add up (each sum stops at
  2¹²⁸ − 1); when the part's hop count is lower, the lead takes the part's hop count, path,
  transaction and other side (of equal ones the first stays); its time becomes the earlier; it
  takes the part's mixing point if it had none (its claim then becomes the allocation inference
  of §6).

## 5. Allocation in mixed wallets

When traced funds land in a wallet that also holds other money, which outgoing payments
carry the traced funds? Selectable rules:

| Rule | Meaning |
|---|---|
| **FIFO** | First in, first out |
| **LIFO** | Last in, first out |
| **Pro-rata (haircut)** | Each outgoing payment carries a proportional share |
| **Poison** | Every outgoing payment counts as fully tainted (upper bound) |
| **LIBR** | Lowest intermediate balance rule |

The default for automatic tracing is **pro-rata** (no single payment is overstated). On
Bitcoin every rule but pro-rata is planned; on Ethereum and Tron all five are implemented
(`ct_trace::account::allocate`, exact `u128` arithmetic with 256-bit intermediate products;
exact rules in §5.1).
On Bitcoin a transaction's traced amount is shared pro rata over its outputs (forward) or
its inputs (backward): each part is the amount traced into the transaction so far, times the
part's value, divided by the transaction's total, rounded down to the satoshi; a coin traced
in later adds only what it raises each part by. So no part is credited with more than its
coin's value, a transaction whose inputs are all traced passes on exactly its outputs'
values, and the order in which coins reach a transaction does not change what each part gets.
What rounding loses is counted as fees, so amounts can be a few satoshis below a coin's value
when only some of a transaction's inputs are traced.

Exactly, on Bitcoin, for each transaction the trace keeps *T*, the traced amount that has
entered it so far, over all parts and all traced coins (backward: over all its traced outputs
and branches). Let *W* be its total input value (at least 1). Forward the parts are its outputs
that are not OP_RETURN, backward its inputs, each with its value *w*; a part is owed
floor(min(*T*, *W*) × *w* ÷ *W*). When more traced funds enter, *T* grows and each part
receives what it is owed now less what it already received (never less than 0). Only a part
that receives more than 0 is passed on (forward an output's coin and edge; backward an
input's edge and share). The transaction's loss is *T* less everything owed: forward the
fee's share, any OP_RETURN value and rounding, backward only rounding. The report's fee
total is the sum of the losses as they stand: when *T* grows, the fee total takes the change
in the loss, which can also be a decrease. Backward, the traced outputs of a branch enter one
after another in the order they joined it, and an input's share for the branch is the sum of
what they raised it by. Three amounts are not shared this way and give nothing to fees: a
forward CoinJoin's matched change, kept per participant's input with *W* the input's value
and the change as the only part (§3.3); what enters a CoinJoin or a service (the whole rest of
the coin or branch is the lead); and a backward CoinJoin change, passed whole to its input. A
High Tx0's premix outputs are owed their parts as above, and the parts are added into one
lead. A continuation's share is spread over several seed outputs rounded down, with what that
leaves added to the first (§2, exact rules).

The rule used is recorded with every trace. Under Poison, once other funds have been
counted as traced (they arrived while traced funds were held, or were held when traced
funds arrived), every later amount from that address is an upper bound, never a fact.

**Rule-independent lower bound (account chains).** However the rules disagree, a payment
can carry other funds only up to what the address could hold of them when it paid: that is
most if every earlier payment took the traced funds first. So at least *payment − the most
other funds it could have held* of each payment is traced funds under **every** rule
(`ct_trace::account::lower_bounds`; tested against all five rules). The bound is carried
from address to address on the certain parts only (the uncertain part of a traced inflow
counts as other funds), so it holds for the whole path. Backward, the least each source
must have paid into an outflow is found the same way, per source. A swap's output has no
bound (amounts after a swap are allocations, ADR-0012). Leads report it as `certain`:
- `certain` = amount: the amount is an on-chain fact whatever the rule. This is the usual
  case after **dust** from look-alike addresses (address poisoning): the few units cannot
  have replaced the traced funds. Funds at rest and branches not followed are then facts
  (Certain); identifications keep their own claim.
- 0 < `certain` < amount: the amount is an allocation; "at least `certain` of it whatever
  the rule" is shown next to it.
- `certain` = 0: nothing is certain (the other funds could have covered the whole payment).

### 5.1 Exact rules on account chains

All amounts are whole base units; every product is exact (256 bits wide) before it is divided,
and every division rounds down. Sums that would pass 2¹²⁸ − 1 (spam tokens) stop at 2¹²⁸ − 1.
These are all the sums of a trace: here, every rule's balance, holdings and other funds (Poison's
absorbed funds included), lots taken, held totals, shortfalls and end holdings, the lower bound's
*S* and *O*, and the weights' total *W* of Split and Apportion; in §4.5, a joined traced inflow's
or outflow's amount, seed equivalent and `certain` ("Reaching a key again"), an outflow's traced
amount *A* and equivalent *E* (rule 7), what a replay leaves held, its seed equivalent and a
key's part of `over_allocated` (rules 7 and 8), the sums of a hop-limit lead (rules 6 and 10)
and of an ending lead with what was sent on, traced back and held there (rule 9), what the
sources funded of an outflow (rule 10), a swap's sent and received sums (rules 16 and 17), a
bridge exit's traced part (rule 23), the missing amounts placing compares (rules 27 and 28) and a
merged unlisted-source lead's sums (rule 29); and rule 15's balance, which instead makes the key
no deposit address. Placing's signed balance arithmetic (rule 28) stops at ±(2¹²⁷ − 1). Where *W* stopped there, Split's and Apportion's rounded parts are cut, first
to last, so that together they are at most *A* (each part at most what is left of *A* after the
parts before it), and only what is then left is handed out as the remainder. Below 2¹²⁸ nothing
changes.

**Two integer splits.**
- **Split** (dividing an outflow among what is held; backward, also the amount traced back of
  an outflow over what each source put into it): amount *A* over weights *w₁…wₙ* with total
  *W* (*A* ≤ *W*). Each part is *A* × *wᵢ* ÷ *W*, rounded down. The remainder goes to the
  parts in order of weight, largest first (of equal weights the first), each taking as much as
  it can without passing its own weight, until none is left. No part exceeds its weight.
- **Apportion** (sharing an amount over parts that need not add up to it: the seed's shares,
  seed equivalents): each part is *A* × *wᵢ* ÷ *W*, rounded down, and the
  whole remainder goes to the largest weight (of equal weights the first). If every weight is
  0, all of *A* goes to the first part.

**The replay.** A history replay is a list of events in order: inflows, each a traced inflow
(forward: one per matched or added traced inflow, §4.5 rule 5; backward: every incoming
transfer, each its own source) or other funds, and outflows (transfers and fees). Traced
inflows are numbered in key order forward and in history order backward; "first" and "latest"
below refer to that numbering. For each outflow the rule gives its part of each traced inflow
(only parts above 0 count), whether it is **mixed** (it left while the address also held other
funds, so its traced part is the rule's choice), and any **credit** it needed: an outflow
larger than everything held needs the difference as a credit the history lacks, added as
other funds just before it (one shortfall per step forward, §4.5 rule 11). At the end the rule
gives what each traced inflow still holds and whether that is mixed. Backward, a traced
outflow whose route order moves incoming transfers (§4.5, Terms) gets its parts, its mixing and
its bounds from a replay of its own with those transfers moved; every other outflow uses the
shared replay.

- **Pro rata.** Each traced inflow has a holding, the other funds one more. An inflow adds to
  its own. An outflow is mixed if some traced holding and the other funds are both above 0
  (after any credit); it is split (above) over the traced holdings in order, then the other
  funds, and each holding gives its part. The end is mixed if something traced and other funds
  are both held.
- **Poison.** Pro rata, except that other funds become traced on contact: a traced inflow takes
  every other fund held when it arrives into its holding; other funds arriving while any traced
  holding is above 0 join the largest traced holding (of equal ones the latest). Credits stay
  other funds. Once either has happened in a replay, every later outflow made while traced
  funds are held is mixed, and so is the end if traced funds are held. The amounts are upper
  bounds: they can add up to more than the traced funds.
- **FIFO / LIFO.** Every inflow above 0 is a lot, in arrival order: a traced inflow's lot or a
  lot of other funds. A credit is a lot of other funds added as the oldest. An outflow is mixed
  if lots of both kinds are held (after any credit); it takes from the oldest lot (FIFO) or the
  newest (LIFO), lot by lot, each traced lot giving its part. The end is mixed if lots of both
  kinds are left.
- **LIBR.** The balance and each traced inflow's holding. An inflow adds to the balance and to
  its holding. A credit raises the balance to the outflow. An outflow is mixed if the balance
  before it (after any credit) is above everything traced held and that is above 0. The balance
  then falls by the outflow; if what is traced held is now above the balance, the excess
  leaves, split (above) over the traced holdings. The end is mixed if something traced is held
  and the balance is above it.

**The lower bound** (`certain`; ADR-0012). The same events, each inflow counted as **sure** funds
and **other** funds: forward, a traced inflow's sure part is the lower of its `certain` and the
amount replayed for it, the rest of it is other funds, and other inflows are other funds;
backward, for one source, that source's inflow is sure and every other inflow other. Sure
funds *S* and other funds *O* start at 0. An inflow adds to both (bound 0). An outflow of *A*:
if *A* > *S* + *O*, *O* grows by the difference (a credit is other funds); the outflow's bound
is *A* − *O*, at least 0; then it is paid from sure funds first (the lower of *S* and *A*) and
the rest from other funds. The end's bound is the *S* left. So each bound is what must be
traced funds whatever the rule, and every rule's traced part is at least its bound.

## 6. Confidence

| Level | Meaning |
|---|---|
| Certain | On-chain fact |
| High | Deterministic protocol match or multiple strong signals agree |
| Medium | One strong signal, or several weak ones agree |
| Low | Weak or single weak signal; shown but never followed automatically |

A path's confidence is the **lowest** confidence of any hop on it.

**Amounts after mixing are allocations, not facts.** On Bitcoin (account chains below), a
lead's amount is an on-chain fact only if the traced funds were never mixed with other funds on
the way (forward: every input of each transaction was a coin wholly made of traced funds that
were never mixed — a coin only partly traced, or a share after mixing, counts as other funds;
backward: every output with value was traced; fees are not other funds). A trace continued with
only part of an output starts as an allocation. After mixing, amounts are pro-rata shares: the
lead records the transaction where the funds were first mixed (`mixed_in`), shows "pro-rata
share", and a lead that would be a fact (funds at rest, not followed) becomes an inference
about the amount (Medium) whose evidence names that transaction. Identifications (labels,
service and CoinJoin detection) keep their own confidence; the amount basis is shown next to
them.

**Account chains** (§4, exact rules §4.5). Every flow, small branch and lead records a mixing
point (`mixed_in`), the transaction the trace names for where its funds were mixed with other
funds, or nothing. An amount is an allocation under the rule (§5) when it has a mixing point
and not all of it is traced funds whatever the rule (`certain` below the amount); otherwise it
is a fact. An amount above its `certain` part always has a mixing point (the rules below make
sure of it), so above 0 an amount is a fact exactly when all of it is `certain`, mixed or not
(mixed only with dust, §5: the mixing point is still shown). An amount of 0 (seed equivalent
only) is a fact when it has no mixing point. The mixing point:
- **A payment** (forward): the mixing point of the first traced inflow in it (key order) that
  has one; else, if the payment is mixed under the rule (§5.1) or its sure part is below its
  traced amount (§4.5 rule 7), the payment's own transaction: the funds it carries were mixed
  by then, at the address that made it.
- **A source part** (backward): the traced outflow's mixing point; else, if that outflow is
  mixed under the rule, was paid from more than one source, or this part's `certain` is below
  its amount, the outflow's own transaction: mixed by then, at the address that made it.
- **A swap** (§4.5 rules 16 and 17): forward, the payment into the swap, the transfers it paid
  back and the traced inflows they become take the payment's mixing point (above) or, if it has
  none, the swap's transaction, so they always have one; backward, the transfers given for the
  swap and the traced outflows they become take the swapped traced outflow's mixing point or, if
  it has none, the swap's transaction. Their `certain` is 0 (a swap's output has no bound, §5),
  except the forward payment's own (§4.5 rule 7's *dC*): its amount stays a fact when all of it
  is `certain`, with the swap's mixing point shown.
- **Funds at rest:** the mixing point of the first held traced inflow (key order) that has one;
  else, if any outflow of the replay or the end is mixed under the rule, or the `certain` held is
  below the amount held, the transaction of the held traced inflow with the fewest hops at that
  step (of equal ones the first in key order; the first traced inflow below the hop limit, in
  key order, if none is held), which on the step that made the lead is the one whose route it
  took (§4.5 rule 8). The funds were mixed **in or after** that transaction (the replay does
  not name the moment).
- **Hop-limit and ending leads:** the first mixing point among their traced inflows (backward:
  traced outflows).
- A traced inflow or outflow keeps the first mixing point it gets, and so does a lead: a lead
  updated later that had none takes the new one, and if it was a fact (funds at rest, not
  followed) it becomes an allocation.

Claims: funds at rest and leads not followed (hop limit, budget, data error) are facts
(Certain) without a mixing point, else inferences about the amount (`allocation.<rule>`,
Medium); at the end, those whose amount is above 0 and all `certain` are facts again
(Certain), the mixing point still shown. The evidence of such an inference names the mixing point
without saying when the mixing happened (that depends on the kind of mixing point, above):
funds at rest, whether the step that made the lead or a later step gave it its mixing point,
"the traced funds were mixed with other funds (mixing point: transaction *m*); the amount
still held is their share under the *rule* rule", every other lead "the traced
funds were mixed with other funds (mixing point: transaction *m*); amounts are their share
under the *rule* rule" (*rule* as in `allocation.<rule>`). "Likely service (busy
wallet)" is an inference (Medium, `service.busy_wallet`) whatever the mixing. "Destroyed" and
"Newly issued" are facts about the burn or the issue; their amount is still an allocation by
the rule above, and the mixing point is shown next to them. "Credited without a transfer" is
an inference (Medium, `account.unexplained_credit`) with `certain` 0. Flows and small branches
carry no claim of their own: their amount is a fact or an allocation by the rule above.

**Exactly, on Bitcoin.** Every hop of a Bitcoin route is an on-chain fact under pro rata (each
output gets its share whatever change detection says; the change guess only names an edge
and decides peel steps), so a lead's confidence is its own claim's, lowered only by mixing
and by an unconfirmed route (§2, exact rules).
- Forward, a coin counts as wholly traced funds never mixed when it is a seed output of a
  trace that does not start mixed, or any output of a transaction that a part went through as
  an ordinary transaction (§2, exact rules, step 11) without mixing. This is decided as the
  trace goes, from what it has followed so far: an input whose own transaction no part has
  gone through yet counts as other funds at that moment, so the order of work matters. A part
  going through an ordinary transaction is mixed there unless it came unmixed and every input
  of the transaction is such a coin; a channel close (§3.3) always mixes. A part keeps the
  first mixing on its way (`mixed_in`: where it happened).
- Backward, a branch going back through an ordinary transaction is mixed there unless it came
  unmixed and every output of the transaction that is not an OP_RETURN and holds more than
  0 sats is among the branch's traced outputs as it is taken from the queue (a whole
  transaction traced back counts as all traced); a channel close always mixes.
- Neither a CoinJoin nor a service mixes what reaches it: their leads take the coin's or the
  branch's mixing. A CoinJoin's matched change is mixed in the CoinJoin, in both directions,
  since identifying it is an inference. A High Tx0's lead is mixed as an ordinary transaction
  would be there.
- A lead is mixed if its first part was, or becomes mixed when a later part is (§2, one lead
  per kind and place). When mixed, a fact (funds at rest, not followed, newly mined) becomes
  an inference about the amount ("allocation.pro_rata"), Medium, whose evidence names the
  transaction; an inference keeps its level and adds that evidence; a label's claim is
  unchanged. Edges and small branches carry their own mixing.
- The levels, then: funds at rest, not followed and newly mined are facts (Certain) unless
  mixed (Medium); funds at rest in an unconfirmed coin are Medium; a busy wallet is Medium or
  High (§3.3a); a service by shape has its shape's level; a mining pool payout High or Medium
  (§3.3); a CoinJoin its kind's level; a High Tx0 High. A lead reached through an unconfirmed
  transaction is at most Medium.

**Continuing a trace.** A continuation follows only the share the earlier trace carried
(`seed_share`), keeps its earlier mixing (`mixed_in`) and records the earlier trace's seed
(`continued_from`) so exports can be followed back to it; the record does not change what
is traced. Continuing from an address on the way uses the largest transfer into it
(forward) or out of it (backward); the UI says when other transfers would be separate traces.

## 7. Golden cases

`crates/ct-trace/tests/golden/` holds fund flows documented by US government sources,
replayed offline from recorded chain data on every test run:

| Case | Document | What the trace must reproduce | Verified against the document |
|---|---|---|---|
| Colonial Pipeline (2021) | Seizure affidavit 3:21-mj-70945-LB, ¶¶ 28–33 | every hop of the affidavit's trail to the FBI's "Subject Address", amounts to within fees | Yes: each address ends with the suffix the (redacted) affidavit prints |
| Silk Road "Individual X" (2020) | Forfeiture complaint 3:20-cv-07811-VC, ¶¶ 15–17 | 69,370 BTC → the two 2012 recipient addresses (47,458 / 22,013 BTC) | Yes: full addresses and amounts verbatim |
| Bitfinex hack (2016/2022) | Statement of facts 1:22-mj-00022-RMM, ¶¶ 4–6 | stolen coins → the 2022 seizure wallet, through the thief's own consolidations | Partly: hack and seizure confirmed, addresses not named (regression test for the dormancy rule) |
| Lazarus exchange hack (2018): peel chain | Forfeiture complaint 1:20-cv-00606, ¶¶ 44–45, Attachment A | Address B's 3,800 BTC peel chain → the VCE5 and VCE6 accounts (Defendant Properties 68, 59) and Address F (1,800 BTC) | Partly: the two accounts are the complaint's addresses; B and F are matched on chain by amount and time |
| Lazarus exchange hack (2018): regathering | Same, ¶ 44 | a funding coin of the 80-address transfer reaches Address B (regathering rule, not a service sweep) | Partly: the transaction matches ¶44's description (80 addresses, 3,800 BTC, 11 July 2018) |

Account chains (`tests/golden/account/`, recorded with `chaintrail eth|tron trace …
--no-labels --record`; the runner counts the seed amount at the seed address forward):

| Case | Document | What the trace must reproduce | Verified against the document |
|---|---|---|---|
| Exchange 10 hack (2019), Ethereum USDT | Forfeiture complaint 1:20-cv-02396 (D.D.C.), ¶¶ 50, 59, Attachment A | 194,591.33 USDT → Defendant Property 170 → DP171 (194,491.33; 100 went elsewhere), then a busy wallet | Yes: full addresses in Attachment A |
| Exchange 3 hack (2019), Ethereum YEE token | Same complaint, ¶ 35 | 4,342,294.43 YEE → DP5 → DP6 (a busy exchange wallet) | Yes: full addresses in Attachment A |
| SDNY Tether seizure (2025), Tron USDT, backward | Verified complaint, US v. All USD Tether held in ten TRON addresses, ¶ 51c | 12.5M USDT into TVmYF… traced back: 9M of it from the TWzSi… "Entity A" address through a pass-through | Partly: the complaint prints address prefixes; the full address is matched on chain |
| Hamas donations (2025), Tron USDT | Seizure affidavit, ¶ 76 | TP36's 43,700.50 USDT → about 23,600 to Binance user 419517072 (TP37) and about 20,000 to Binance user 128863638, both found as deposit addresses of one busy wallet, gas-funded by one wallet; after the look-alike dust, at least 23,605.965029 USDT to TP37 whatever the rule | Partly: TP35–37 are the affidavit's addresses; the second deposit address is matched by amount and time |

The first real Ethereum run found that a seed transfer was counted twice (token lists give
no position in the block); the first real Tron runs found that one rate-limited reply could
lose every branch. Both are fixed and covered by tests.

Each case file quotes the document and states exactly what is and is not verified.

## 8. Known limits

- **Monero, shielded Zcash:** not traceable. The trace records the entry point.
- **Off-chain exchanges / instant swappers:** the link between deposit and withdrawal is
  inside the service. Matching by amount and time is reported as *probable* at best.
- **Tron token histories cost extra requests on the free APIs:** TronGrid's TRC-20 lists
  give no block numbers, so the heights of incoming transfers come from Tronscan's transfer
  list (50 a request, about 1 a second) and, where Tronscan does not list them, one lookup
  each (about 2 a second). A first trace through busy Tron addresses can still take a
  minute or more; the local cache makes repeats instant.
- **Ether moved by contracts on Arbitrum One and OP Mainnet** (ADR-0026): the free source
  does not list internal transfers there. Each native history page is checked against the
  address's balance. Forward, an ordinary wallet's unlisted ether is placed by its balance at
  blocks (ADR-0026 point 9): split at the blocks of its own outflows and fees and of traced
  arrivals until each piece is a traced arrival or lies between them, where it counts as
  other funds. The branch stops ("Not followed", with how much and in which block or
  blocks) where unlisted ether shares a block with the wallet's own movement or a traced
  arrival, at contracts holding unlisted ether, and past 200 balance reads for one
  address (`MAX_BALANCE_READS`). Backward (ADR-0026 point 10), each placed piece is a source
  of its own (split also at the wallet's listed inflows, except under pro rata and poison):
  what a traced payment took from it is "Not followed" at the wallet, since who paid it is not
  listed; the listed sources are followed as usual. Tokens and Base are unaffected. Exact
  rules: §4.5 rules 27 to 29.
- **TRX through Tron's Bancor exchanges** (ADR-0039; 2018 to about 2020): TRX paid into or
  taken out of an exchange's pool (a creation, an injection, a withdrawal, or a sale of TRX or
  for TRX) has no address on its other side. The history states each one (amount, direction,
  exchange, transaction), read from the node; the branch stops at the address ("Not followed",
  with all of that said), forward and backward, whenever its native history up to the as-of
  block holds one, since what it held afterwards cannot be replayed from transfers. TRX paid for
  a TRC-10 token at its sale (`ParticipateAssetIssueContract`) is an ordinary transfer to the
  token's issuer, which the chain requires it to be. The TRC-10 tokens themselves are not traced.
- **Account-chain balances the history does not show** (staking, rewards, Tether's
  destruction of frozen funds, which emits no transfer) appear as "Credited without a
  transfer" backward, or as a shortfall in the replay.
- **Traced funds going round inside one Tron transaction:** a transaction's incoming
  transfers are taken before its outgoing ones, and route order (§4) does not reorder within
  one transaction. Funds that leave an address and come back to it in the same transaction
  are therefore traced round again through the transfer that brought them. A transfer
  carries at most its own amount (§4.5), so the later rounds carry seed equivalent only (flows
  of amount 0, each with a mixing point): the leads still account for the whole seed
  equivalent, but their amounts can add up to less than the traced amount, and under some
  rules (LIFO) the rounds go on until the budget is used up ("Not followed: budget used up").
- **What the release gate's live checks leave out** (ADR-0035): the short-trace set runs with
  labels off and, on Ethereum and Tron, address checks off; the golden cases also run without
  labels. Neither covers the label rules, bridge deposits and arrivals, swaps, the rollups,
  Ethereum transactions before Byzantium, Tron transfers recorded without a result as starting
  points (they are still read and checked inside traces), or Bitcoin address counts below what
  the verifier can bound (it checks only that a recorded count is not above both hosts'). The
  account golden cases keep the address checks live.
- **On-demand analysis:** clusters are built from what the trace touched, not from the
  whole chain, so they can be smaller than the true wallet. This under-merges (safe)
  rather than over-merges (dangerous).

## Measured error rates

<!-- Written by `cargo test -p ct-verify --test error_rates` (CT_WRITE_ERROR_RATES=1) from crates/ct-verify/tests/error_rates/; do not edit by hand. -->

Each row shows how one decision of the engine came out on the cases listed, judged against the source named, on the date given. It is not the chance that a lead in your trace is right. The cases were chosen because a source says who controls the addresses, and such wallets (an exchange's own wallets, wallets that courts listed, a CoinJoin coordinator's rounds) do not behave like most wallets. Confidence levels (§6) are an order, not probabilities: counts are given per level, and they are not the level's accuracy. A percentage and its 95% Wilson interval are given only when at least 35 cases from at least 5 independent entities were measured and no entity supplies more than a quarter of them, entities counted as a lower bound (what may be one entity counts as one; the Entities column gives the lower and upper bounds); otherwise the row gives the counts and says why there is no rate. "Not measured" means nothing is known about that error beyond §3–4. Labels are off in every measurement: the engine decides with its heuristics alone.

How the rows are made (ADR-0035 Part B): every chain fact a Bitcoin case uses was read from mempool.space and blockstream.info, which had to agree; an Ethereum or Tron case's facts were read through the app's own reader and checked by "Verify facts" against another operator (B.7). All of it is committed in `crates/ct-verify/tests/error_rates/` with each truth source's whole population, the cases drawn from it and the reason for each member left out (sources in its `SOURCES.md`; rebuilt with `cargo run -p ct-verify --example error_rates`). An offline test recomputes every row with the heuristics and engine being shipped and fails unless this section is exactly what it computes, or if a row's errors rise above, or its decided cases fall below, those in `baseline.json`, beyond what an accepted ADR cited for the row allows (it must state "`<row>`: k of n"). Compared against `baseline.json` (as of release 0.4.0, the first release since the rates were measured: the counts measured after the audits of 2026-12-10, unchanged; the court rows were redefined then (ADR-0035 B.2), so the first measurement's counts do not apply to them; the Ethereum and Tron rows as first measured, 2026-12-11 (B.7), after release 0.4.0): `coinjoin-wasabi-1x` 0 of 400; `service-stop-court-accounts` 27 of 37; `service-stop-court-own` 0 of 44; `deposit-court-accounts-eth` 3 of 16; `busy-bitfinex-hot` 0 of 3; `busy-bitfinex-cold` 2 of 3; `busy-bitfinex-accounts-hot` 0 of 3; `busy-bitfinex-accounts-cold` 0 of 3.

| Row | Errors | Rate | Entities |
|---|---|---|---|
| CoinJoin detection: Wasabi 1.x coordinator rounds (the family the rule was tuned on) | 0 of 400 | none (see the row) | 1 |
| Service stop at exchange accounts named in forfeiture complaints | 27 of 37 | none (see the row) | 7 |
| No service stop at addresses the complaints call the defendants' own (none came near a stop rule: the row cannot show an error) | 0 of 44 | none (see the row) | 1–2 |
| Service stop at Ethereum exchange accounts named in forfeiture complaints | 3 of 16 | none (see the row) | 6–9 |
| Busy-wallet detection: Bitfinex's hot wallets | 0 of 3 | none (see the row) | 1 |
| Busy-wallet detection: Bitfinex's cold wallets | 2 of 3 | none (see the row) | 1 |
| Busy-wallet detection on Ethereum and Tron: Bitfinex's hot wallets | 0 of 3 | none (see the row) | 1 |
| Busy-wallet detection on Ethereum and Tron: Bitfinex's cold wallets | 0 of 3 | none (see the row) | 1 |

### CoinJoin detection: Wasabi 1.x coordinator rounds (the family the rule was tuned on)

- **Decision, and what an error does:** Whether a transaction is a CoinJoin (§3.3; `classify`, which the engine applies to every transaction it reaches). Forward, a CoinJoin of any level ends the branch at a mixer lead ("Likely mixed in …"). An error leaves a round to its other readings (§3.3a): a batch payout or a sweep becomes a "Likely service" lead, anything else is followed as one owner's payment, into other participants' coins.
- **Level:** Any: a CoinJoin of any level ends a forward branch (§3.3 gives Generic Medium, High with 5 or more equal outputs); the counts per kind and level are under Result.
- **Question:** Is a transaction that pays the Wasabi 1.x coordinator's fee address classified as a CoinJoin? Anything else is an error (a Whirlpool Tx0 too).
- **Cases:** One case is one transaction. Population: every confirmed transaction with an output to one of the coordinator's two fee addresses, 8,563 in all: 5,354 to `bc1qs604c7jv6amk4cxqlnvuxv26hv3e48cds4m0ew` (blocks 532,660–593,826; named in releases v0.7.0 (2018-07-09) to v1.1.6 (2019-07-07)); 3,209 to `bc1qa24tsgchvuxsaccp8vrnkfd85hrcpafg20kmjw` (blocks 591,419–615,415; named in releases v1.1.7 (2019-09-11) to v1.1.10.3 (2020-03-03)); read 2026-12-10. Drawn in the order of SHA-256("chaintrail/error-rates/v1/wasabi/" + txid) until 400 were admitted; none was left out. The admitted transactions were confirmed from 2018-11-05 to 2020-01-31. The population starts before the v1.0 tag (2018-10-31): the first address was paid from block 532,660 on, and release v0.7.0 (2018-07-09), the earliest read, already names it. The address `bc1qa24tsgchvuxsaccp8vrnkfd85hrcpafg20kmjw` was paid from block 591,419 on: 4 of the admitted transactions paying it (from 2019-09-08) are dated before v1.1.7 (2019-09-11), the earliest release read that names it, and no file read names it for those dates. The addresses' histories hold 49 more transactions, which spend from a fee address without paying one: not rounds by this source, and not in the population.
- **Truth source and its limits:** Wasabi's own source code (zkSNACKs/WalletWasabi, MIT, pinned files in `SOURCES.md`): `Constants.cs` names the coordinator's address (`GetCoordinatorAddress`), and the round code (`CcjRound.cs` at v0.7.0, v1.0, v1.1.6 and v1.1.9) pays the coordinator's fee to it in every round whose fee is above 0.0003 BTC, together with any denomination output a participant failed to claim. Limits: the source says rounds pay that address, not that only rounds do (anyone can pay it; a miss below may be such a payment and is listed so it can be checked); rounds with a smaller fee and nothing unclaimed pay nothing there and are not in the population. Independent of the rule's inputs: the CoinJoin rule reads output values and counts and input addresses, never this address, and labels are off. Not held out: the generic rule's Wasabi 1.x clause (several groups of equal outputs count as mixed outputs, §3.3) was added (commit 62e3626, 2026-11-27) after a Wasabi 1.x round paying the first address was read as a batch payout, so this row checks the rule on the family it was tuned on: it is a regression check, not a held-out error rate (ADR-0035 B.6). With that clause reverted (`n_out <= 2 * equal_count + 1`), 187 of these 400 are missed, each read as a batch payout (measured 2026-12-10).
- **Result:** 0 of 400 not classified as a CoinJoin. Classified: CoinJoin (equal-output pattern), high: 400. Missed: none.
- **Rate:** None printed: 1 independent entity, fewer than 5.
- **Entities:** 1: the Wasabi 1.x coordinator (400); one coordinator and one implementation, so the cases are not independent of each other.
- **Not covered:** Wasabi 2.x (WabiSabi), Whirlpool, JoinMarket and any other implementation; Wasabi 1.x rounds of release v1.1.11 (April 2020) and later, which pay a new address each round derived from an extended public key (v1.1.11's and v1.1.13.1's constants and round code pinned); rounds that paid no fee to the address; how other families fare under a rule tuned on this one; and false positives, ordinary transactions taken for CoinJoins (see Not measured).

### Service stop at exchange accounts named in forfeiture complaints

- **Decision, and what an error does:** Whether a forward trace stops at a service where coins reach an exchange account: by the address's activity (busy wallet) or by the shape of the transaction that spent the coin (sweep, service spend, batch payout, with the dormancy, post-mix and regathering rules), §3.3a. An error means the trace follows the exchange's own sweep as if it were the depositor's next move: the lead is the exchange's next wallet, a "Likely service" one transaction later when that wallet is busy (counted under Result), otherwise a wallet that looks like the depositor's.
- **Level:** Medium or High (the engine's stop level; Low is noted and followed). Stops per rule and level are under Result.
- **Question:** Traced forward with the app's default settings (`TraceConfig::default()`: a budget of 100 transactions, branches under 0.1% of the amount not followed, stops at Medium or above, address checks on, up to 250 peel-chain steps outside the budget) except at most 2 transactions from the start instead of 8, so that the transaction S that spent the coin is decided; labels off, does the trace stop at a service at the address: by the address's activity, or by the shape of S? Anything else is an error (followed on, or taken for a CoinJoin).
- **Cases:** One case is one Bitcoin address in a complaint's Attachment A that the complaint describes as an account or deposit address at an exchange. Population: 38 such addresses (1:20-cv-00606: 37; 1:20-cv-02396: 1); 1 left out (1: the deposits the complaint describes were Tether (¶34: "These two deposits were in a different cryptocurrency, Tether ("USDT")."; ¶36: Deposit Number 4 "in the form of USDT"), which at a Bitcoin address moves on the Omni Layer; the bitcoin the address ever received, 40,126 sats in 5 outputs (both hosts, 2026-12-10), are small payments such as fee top-ups, not a deposit the complaint describes). Each is reached one transaction in, as a trace of the funds would reach it, never as the trace's start: the trace starts at the coin a receipt R of the address spends as its largest input, so R is the trace's first transaction and the coin R paid to the address is followed into the transaction S that spent it. R is the first transfer the complaint documents into the address (its time and amount) for 4 cases (1:20-cv-00606 DP57, 58, 59, 68), and the fixed rule's for 33, 1 of them because the documented transfer is not among the address's receipts (1:20-cv-00606 DP65; the corpus says why). The fixed rule takes the oldest of the address's first 40 receipts that pays it without spending from it and whose coin there was spent, preferring one where that coin is R's largest output (the engine follows the largest first). Chain read 2026-12-10.
- **Truth source and its limits:** US v. 113 Virtual Currency Accounts (1:20-cv-00606, D.D.C., filed 2 March 2020) and US v. 280 Virtual Currency Accounts (1:20-cv-02396, D.D.C., filed 27 August 2020), forfeiture complaints that say which Defendant Properties are accounts at (pseudonymous) exchanges; the corpus quotes the paragraph for each address. Limits: allegations, not findings; for the account at VCE3 (¶40), as for those at VCE1 (¶¶38–39, not Bitcoin addresses), they cite know-your-customer submissions, which only the exchanges hold; they say the address was an exchange's when the laundered funds arrived, not when a receipt chosen by the fixed rule did; the exchanges are pseudonyms per document. Independent of the rules' inputs: the complaints rest on the investigation (account information, the funds' path), the rules read only activity and transaction shape. Not held out: rules were added to the engine from 1:20-cv-00606 (commit e302ee1, 2026-11-28): the service-spend clause (a spend of many addresses to a few recipients is a sweep, §3.3a; its test transaction `dd35bce5…` is the one that spent the 2nd transfer ¶44 documents into DP68), the regathering rule (§3.3a, made for the subjects' own 79-address transfer to Address B), the listed-holder rule (labels, off here) and peel-chain steps outside the hop limit and the budget (§3.4); the golden cases `lazarus-2018-peel-chain` and `lazarus-2018-regather` (§7) hold transactions paying DP57–61, 68 and 69. So this row is not a held-out error rate for those rules (ADR-0035 B.6). Turned off one at a time (measured 2026-12-10, the corpus replayed): the regathering rule and the peel-chain exemption change no case, no documented transfer and no receipt count below. Without the service-spend clause, the 33 cases that can still be replayed decide as here (10 stops, 23 errors); 4 (DP57, 58, 72, 104), errors here, and the 7 other documented transfers paid to DP68's address cannot be replayed (the engine then reads more than the corpus holds); DP59's other transfer decides as here. The clause only adds sweeps, so removing it cannot add a stop, and none of the row's 10 stops rests on it alone, so without it the row would still count 27 errors of 37. All 4 stops among the other documented transfers rest on it alone (S is a sweep only by the clause; marked below): without it, S has no service shape there, and the trace would not stop at S.
- **Result:** 27 errors of 37. Stopped at a service: by the spending transaction's shape, medium: 10. Not stopped: followed on, no stop in the next transaction: 22; followed on, then stopped at a busy wallet the next transaction paid: 5. Errors: 1:20-cv-00606 DP50, 55, 57, 58, 59, 60, 61, 65, 66, 68, 69, 72, 73, 84, 98, 99, 100, 101, 102, 103, 104, 105, 108, 109, 110, 111, 112. The spending transaction of each error: a batch payout to 20–49 addresses (Low: noted, followed): 2; a sweep of 20–49 input addresses (Low: noted, followed): 5; a sweep of 50 or more input addresses, followed by the dormancy rule: 1; no service shape (not a sweep: fewer than 20 input addresses, or more than one recipient per 5 of them; not a batch payout: fewer than 20 output addresses, or no fewer inputs than output addresses): 19. Not decided, and not in n: none. The 37 decided coins were spent in 37 distinct transactions (addresses of one wallet are often swept together, so cases are not independent). Other documented transfers: a case is traced from the first transfer the complaint documents into its address; the others, traced the same way from each (not in n), show how much the result depends on the transfer traced: 1:20-cv-00606 DP59: the first, the case (`7afaa711…`, 20 BTC, block of 2018-07-12 01:00 UTC): followed on; the 2nd of 2 documented into DP59 (`de30a78c…`, 30 BTC, block of 2018-07-12 02:02 UTC): followed on. 1:20-cv-00606 DP68: the first, the case (`b996b0f5…`, 30 BTC, block of 2018-07-12 01:00 UTC): followed on, then stopped at a busy wallet S paid; the 2nd of 6 documented into DP68 (`aa3fec69…`, 20 BTC, block of 2018-07-12 02:02 UTC): stopped (by the shape of S, medium; a sweep only by the service-spend clause: 155 input addresses to 17 recipients); the 3rd of 6 documented into DP68 (`abc14ff8…`, 10 BTC, block of 2018-07-14 00:59 UTC): stopped (by the shape of S, medium; a sweep only by the service-spend clause: 240 input addresses to 11 recipients); the 4th of 6 documented into DP68 (`58864813…`, 39 BTC, block of 2018-07-14 02:21 UTC): followed on; the 5th of 6 documented into DP68 (`48cbcd26…`, 30 BTC, block of 2018-07-15 02:12 UTC): followed on; the 6th of 6 documented into DP68 (`bf9b20fb…`, 20 BTC, block of 2018-07-15 02:25 UTC): stopped (by the shape of S, medium; a sweep only by the service-spend clause: 146 input addresses to 15 recipients); the one documented into DP65 (also at VCE5), which the chain shows paid to DP68's address (`c317a9b7…`, 25 BTC, block of 2018-07-14 01:40 UTC): stopped (by the shape of S, medium; a sweep only by the service-spend clause: 178 input addresses to 13 recipients). Of these 9 documented transfers, 4 stop, all only by the service-spend clause. Receipts: every receipt among the first 40 of each of the 37 addresses that pays it without spending from it (the ones the fixed rule looks at) was read with what spent its coins there, 661 in all. Of the 661 whose coins there were all spent, by the shape of the transaction that spent them alone (`classify`, §3.3a): 126 (19%) a sweep or batch payout of Medium or above, which stops; 535 no stop shape. That is an upper bound on the engine's stops from those receipts: the dormancy, post-mix and regathering rules, not replayed for them, can only follow a sweep on. 22 of the 37 addresses have receipts of both kinds; by the majority of its receipts at most 8 would stop (3 ties); the receipts traced here stop at 10 (27%). So a case's result is that of the receipt traced, not of the address; the count over the row is what this section measures. Closest to a threshold (§3.3a): among the errors, the largest sweeps read as Low had 48 (DP72), 47 (DP112) input addresses (a sweep stops from 50); the largest batch payouts read as Low paid 36 (DP84) addresses (one stops from 50); S with 20 or more input addresses but too many recipients for a sweep: DP65: 34 to 8 recipients, DP69: 47 to 23 recipients (a spend to more than two recipients is a sweep with at most one recipient per 5 input addresses); DP102's sweep was followed by the dormancy rule ("3 of 5 sampled inputs had been unspent for over 90 days (median 101 days)"; it holds when more than half of the sampled inputs are that old); the busiest address had 722 transactions and 369 spent outputs (DP66; a busy wallet needs 1,000 and 100). Among the stops, the smallest sweep had 53 input addresses (DP80). A change of a threshold that makes the engine read more than these traces did cannot be replayed from the corpus: the test then asks for a rebuild. Labels: 20 of the 37 decided addresses are in the built-in sanction packs (`ofac-sdn`: 20, `gs-lazarus-ofac`: 20), as a sanctioned person's or the Lazarus Group's: with labels on, such an address is followed through, not stopped by label. With labels on (the app's default), by the rules of §2 ("Labels during a trace") and §3.3a ("Listed holders of deposits"), not replayed (the corpus holds what the traces read with labels off): S of DP72 (a sweep of 48 input addresses, 1 listed as a sanctioned person's) would be raised to Medium, so the trace would stop there as that person's deposit unless the dormancy, post-mix or regathering rule follows it.
- **Rate:** None printed: VCE4 in 1:20-cv-00606: 14 of the 37 cases, more than a quarter from one entity.
- **Entities:** 7: VCE2 in 1:20-cv-00606 (1), VCE3 in 1:20-cv-00606 (1), VCE4 in 1:20-cv-00606 (14), VCE5 in 1:20-cv-00606 (4), VCE6 in 1:20-cv-00606 (6), VCE7 in 1:20-cv-00606 (1), VCE8 in 1:20-cv-00606 (10); the exchange whose wallet spends the deposit (S is its transaction), as each complaint names it (VCE1–VCE12; Exchange 1–13): the upper bound counts each document's pseudonyms apart; the lower bound, which the printing rule uses, counts another document's pseudonyms with the largest group, as they may be the same exchanges. A holder is not an entity here (it decides which coins reach an address, not how the exchange spends them), but the cases cluster by holder too (¶98: two individuals the complaint names "maintained" DP55–62, 65–80 and 83–84, at VCE5–8: 21 of these 37; ¶41: the account at VCE2 (DP112) "was linked to the account at VCE4" (DP98–111): 15 of these 37), and within one exchange: VCE4's addresses are one account's (¶36), VCE8's one person's (¶71).
- **Not covered:** Deposit addresses of other exchanges and other users (these are accounts launderers for one North Korean group used in 2018–2019); the complaints' accounts that are not Bitcoin addresses (exchange account numbers, Ethereum addresses); stops by labels (off; see Result); whether the stop names the right exchange (it names none: "unknown service"); traces that reach the address after more than one transaction.

### No service stop at addresses the complaints call the defendants' own (none came near a stop rule: the row cannot show an error)

- **Decision, and what an error does:** The same decision at addresses that are not a service. An error (a stop, or a CoinJoin reading, which ends the branch too) ends the forward trace early, at a "Likely service" or mixer lead, while the funds are still in the launderers' hands.
- **Level:** Medium or High (the engine's stop level); a CoinJoin of any level. Stops per rule and level are under Result.
- **Question:** Traced forward with the app's default settings (`TraceConfig::default()`: a budget of 100 transactions, branches under 0.1% of the amount not followed, stops at Medium or above, address checks on, up to 250 peel-chain steps outside the budget) except at most 2 transactions from the start instead of 8, so that the transaction S that spent the coin is decided; labels off, does the trace stop at a service at the address: by the address's activity, or by the shape of S? A stop is an error, and so is a CoinJoin reading; followed on is not.
- **Cases:** One case is one Bitcoin address in a complaint's Attachment A that the complaint describes as the defendants' own, in words of ownership or control (1:20-cv-00606 ¶¶ 88–89: "illustrate the common ownership", "From these 18 clusters, the subjects began to layer"; 1:20-cv-02396 ¶ 44: "further illustrating common ownership"). Population: 51 such addresses (1:20-cv-00606: 35; 1:20-cv-02396: 16); none left out. Not in the population: 155 addresses the complaints only connect to the laundering ("withdrawn to four BTC clusters", "connected via cluster 1LEvp", "has transacted with", "maintained a balance of BTC traceable to the theft"), without saying whose they are: there is no truth for whether a trace should stop there, so they are left out with that reason. Each is reached one transaction in, as a trace of the funds would reach it, never as the trace's start: the trace starts at the coin a receipt R of the address spends as its largest input, so R is the trace's first transaction and the coin R paid to the address is followed into the transaction S that spent it. R is the fixed rule's for all 51 cases: the complaints give the time of day and amount of bitcoin transfers only into exchange accounts (1:20-cv-00606 ¶44); 1:20-cv-02396 ¶42 gives the date and total of three withdrawals into cluster 1BHnp ("On or about July 1, 2019", "approximately 0.46306721 BTC"), not the time or which address received each. The fixed rule takes the oldest of the address's first 40 receipts that pays it without spending from it and whose coin there was spent, preferring one where that coin is R's largest output (the engine follows the largest first). Chain read 2026-12-10.
- **Truth source and its limits:** The same complaints, which describe these addresses in words of ownership or control (quoted per address in the corpus). Limits: allegations, not findings; the clusters were partly found by common-input ownership (§3.1), which the service rules do not use, but a cluster can hold an address that was not the launderers' when the receipt traced here arrived. Not held out: rules were added to the engine from 1:20-cv-00606 (commit e302ee1, 2026-11-28): the service-spend clause (a spend of many addresses to a few recipients is a sweep, §3.3a; its test transaction `dd35bce5…` is the one that spent the 2nd transfer ¶44 documents into DP68), the regathering rule (§3.3a, made for the subjects' own 79-address transfer to Address B), the listed-holder rule (labels, off here) and peel-chain steps outside the hop limit and the budget (§3.4); the golden cases `lazarus-2018-peel-chain` and `lazarus-2018-regather` (§7) hold transactions paying DP57–61, 68 and 69. Turned off one at a time (measured 2026-12-10, the corpus replayed), none of the three that act with labels off changes a case here.
- **Result:** 0 errors of 44. Stopped at a service: none. Not stopped (correct): followed on, no stop in the next transaction: 44. Not decided, and not in n: below the trace's minimum amount: 2 (1:20-cv-00606 DP23; 1:20-cv-02396 DP11); the spending transaction also spends from the address the trace starts at, where no shape is a service stop (§2): 5 (1:20-cv-02396 DP9, 12, 14, 19, 22). The 44 decided coins were spent in 23 distinct transactions (addresses of one wallet are often swept together, so cases are not independent). Closest to a stop rule: the spending transactions had at most 11 distinct input addresses (a sweep is noted from 20 and stops from 50), at most 2 distinct output addresses (a batch payout is noted from 20 and stops from 50) and no two outputs of one value (a CoinJoin needs 3 or more); the busiest address had 429 transactions and 400 spent outputs (a busy wallet needs 1,000 and 100). No case came within half of a stop rule's thresholds (for a busy wallet, of both counts) or had two outputs of one value, so this row cannot show a wrong stop or a wrong CoinJoin reading: it shows only that these wallets, traced as here, did not look like services, not that the rules would not stop at a launderer's larger or busier wallet. Labels: none of the 44 decided addresses is in the built-in sanction packs (`ofac-sdn`, `gs-lazarus-ofac`). With labels on (the app's default), by the rules of §2 ("Labels during a trace") and §3.3a ("Listed holders of deposits"), not replayed (the corpus holds what the traces read with labels off): no decision here would change (no address or S here carries a label that stops a trace or a listed address).
- **Rate:** None printed: at least 1 independent entity (counting as one what may be one), fewer than 5.
- **Entities:** At least 1, at most 2: the defendants in 1:20-cv-00606 (34), the defendants in 1:20-cv-02396 (10) (counted as one: the defendants of the complaints (44)); the defendants of each complaint (upper bound); both complaints describe laundering for North Korean actors and 1:20-cv-02396 ¶62 connects its clusters to addresses named in 1:20-cv-00606, so the lower bound, which the printing rule uses, counts them as one.
- **Not covered:** Ordinary users' wallets and other launderers' wallets; wallets busy or sweeping enough to come near a stop rule (see Result); addresses reached after more than one transaction; stops by labels (off).

### Service stop at Ethereum exchange accounts named in forfeiture complaints

- **Decision, and what an error does:** Whether a trace that reaches an address stops there as a service: by the deposit-address rule (§4.1: every payment of the asset to one busy or custodial wallet, at most 1% left behind, received from another address; Medium, High with 3 sweeps from 2 senders or gas funded by the collecting wallet) or by the address's own activity (§4, busy). An error lets the trace go on through the exchange's wallets as if the account holder still held the funds.
- **Level:** Medium or above (the engine's stop level); each case's level is under Result.
- **Question:** Does a forward trace with the app's defaults (hop limit 2, labels off), started at the sender of a receipt R of the address from the last transfer of the asset it received before R, stop at the address? Followed on is an error; a trace that ends before deciding there (the start not followed, the funds still held, too small) is listed and not counted.
- **Cases:** One case is one Ethereum address a complaint describes as an account (or a deposit address) at an exchange. The documents print 31 Ethereum addresses in full: 20 accounts, 11 connected only (left out: no truth either way). Of the accounts, 20 were traced; none left out. R is the transfer the complaint documents where it gives the amount and date and exactly one receipt matches (3 cases, 0 of them errors), else the oldest receipt of the asset the complaint names, in the period it gives. Read 2026-12-11 through the app's own reader (Alchemy) and checked by "Verify facts" against Infura's and publicnode's nodes; every trace replays from its recording to the same report.
- **Truth source and its limits:** Three US forfeiture complaints: 1:20-cv-00606 and 1:20-cv-02396 (D.D.C., 2020, the 2018–2019 exchange hacks) and 1:25-cv-01907 (D.D.C., 2025, confidence scams, deposit addresses of OKX accounts). Limits: allegations, not findings; the exchanges are pseudonyms in the 2020 complaints (VCE1–12, Exchange 1–13), so one exchange can count twice; the addresses are those of laundering accounts, not typical deposits. Independent of the rule: the complaints rest on the exchanges' records; the rule reads only the address's payments and its destination's counts.
- **Result:** 3 errors of 16 (busy, high 1, busy, medium 1, contract 5, deposit address, high 2, deposit address, medium 4, followed 3). 1:20-cv-00606 DP48 (`0x8bdd991a7b8e2fe1bfcb6b19ac3cf3e146cba415`), from R `0xda6210…` (the oldest receipt of ether): stopped: deposit address, medium; 1:20-cv-00606 DP51 (`0xc4f9ee31626c8dee0ec02744732051e8b416e63e`), from R `0xda9425…` (the oldest receipt of ether): stopped: a contract ("sent to a contract", not a service); 1:20-cv-00606 DP82 (`0x01facd1477e6df9e27fe9f0a459aaa0769c9af82`), from R `0x4835fa…` (the oldest receipt of ether): stopped: deposit address, high; 1:20-cv-00606 DP85 (`0x7175d1fa4461676ab8831483770ff84483f26501`), from R `0x3da203…` (the oldest receipt of ether): stopped: a contract ("sent to a contract", not a service); 1:20-cv-00606 DP87 (`0x93d8edbc42e547c571ce5af95f70c291d706925c`), from R `0xd93ca0…` (the oldest receipt of ether): stopped: a contract ("sent to a contract", not a service); 1:20-cv-00606 DP89 (`0xb35dff36ff3d686a63353fa01327f3ff4874cf21`), from R `0xf6f69f…` (the oldest receipt of ether): stopped: a contract ("sent to a contract", not a service); 1:20-cv-00606 DP92 (`0x81b34f7a426b31e77e875b8d00d830f8a5b044cb`), from R `0x65978d…` (the oldest receipt of ether): stopped: deposit address, medium; 1:20-cv-00606 DP94 (`0xfc3d6aee062c45b31e946ba49a7aa5addf1b53c6`), from R `0xece54e…` (the oldest receipt of ether): stopped: deposit address, high; 1:20-cv-00606 DP113 (`0xc137c3135eb8e94aa303d52c607296ba470e1a57`), from R `0x339afc…` (the documented transfer: the only receipt of 5 ETH on 2019-12-04 or the next day (UTC)): stopped: deposit address, medium; 1:20-cv-02396 DP2 (`0x52cbb6be7ad204904486f89e264029c94525966d`), from R `0x4dbc11…` (the documented transfer: the only receipt of 17829785.00 PXG on 2019-07-01 or the next day (UTC)): stopped: deposit address, medium; 1:20-cv-02396 DP3 (`0xeda8b016efa8b1161208cf041cd86972eee0f31e`), from R `0xe8f424…` (0 receipts match the documented transfer (137793.98 IHT on 2019-07-01 or the next day), so by the fixed rule: the oldest receipt of IHT): stopped: a contract ("sent to a contract", not a service); 1:20-cv-02396 DP6 (`0x46705dfff24256421a05d056c29e81bdc09723b8`), from R `0xd65b41…` (the documented transfer: the only receipt of 4342294.43 YEE on 2019-07-02 or the next day (UTC)): stopped: busy, high; 1:25-cv-01907 ¶178 (`0x7f2de657ab21f269ea8e37eea1a9245af6d2e669`), from R `0xb6198e…` (the oldest receipt in the period the document gives (2023-03-18 to 2023-03-19) of USDT): followed on: an error; 1:25-cv-01907 ¶180 (`0x3d60b144585958fcf0887ec7f3e0fa9eaeacb82a`), from R `0x705a95…` (the oldest receipt in the period the document gives (2023-01-04 to 2023-01-04) of USDT): followed on: an error; 1:25-cv-01907 ¶184 (`0xb7306f55e4832b3e687784784cd163519084c0dc`), from R `0x2b3266…` (the oldest receipt in the period the document gives (2023-05-21 to 2023-05-21) of USDT): followed on: an error; 1:25-cv-01907 ¶186 (`0x029b12327a9b5b1964d3da841a376c9934d5bbf4`), from R `0xa570f5…` (the oldest receipt in the period the document gives (2023-05-13 to 2023-05-14) of USDT): stopped: busy, medium. Not decided, not counted (4): 1:20-cv-00606 DP63 (`0xa4b994f1ba984371ecca18556fe1531412d5c337`): not decided: the trace did not reach it; 1:20-cv-00606 DP96 (`0xbd72f2cfb28ed38b7cea94e26603983ce028c927`): not decided: the trace did not reach it; 1:20-cv-02396 DP169 (`0xeb0e94dcb4a8be477e11ca35b043be4b301f735e`): not decided: the trace did not reach it; 1:25-cv-01907 ¶182 (`0x6f7b333af41dffe89c10820243327a71d1926b0f`): not decided: the trace did not reach it.
- **Rate:** None printed: 16 cases, fewer than 35; VCE11 in 1:20-cv-00606: 10 of the 16 cases, more than a quarter from one entity.
- **Entities:** At least 6, at most 9: Exchange 4 in 1:20-cv-02396 (2), Exchange 6 in 1:20-cv-02396 (1), OKX in 1:25-cv-01907 (4), VCE10 in 1:20-cv-00606 (1), VCE11 in 1:20-cv-00606 (3), VCE3 in 1:20-cv-00606 (1), VCE4 in 1:20-cv-00606 (2), VCE9 in 1:20-cv-00606 (1), another exchange (¶83) in 1:20-cv-00606 (1) (counted as one: VCE10 in 1:20-cv-00606 (1), VCE11 in 1:20-cv-00606 (10), VCE3 in 1:20-cv-00606 (1), VCE4 in 1:20-cv-00606 (2), VCE9 in 1:20-cv-00606 (1), another exchange (¶83) in 1:20-cv-00606 (1)); the exchange whose wallets collect the account's deposits; pseudonyms in the 2020 complaints (VCE in one, Exchange in the other) and OKX in the 2025 one may name the same exchange, so the lower bound counts another document's with the largest group.
- **Not covered:** Tron (no complaint read prints a Tron exchange account in full); Arbitrum, OP Mainnet and Base; exchanges that credit deposits to a shared address with a memo; whether the rule wrongly stops at a wallet that is its owner's own (no complaint read describes an Ethereum address in words of ownership).

### Busy-wallet detection: Bitfinex's hot wallets

- **Decision, and what an error does:** Whether an address's activity marks it as a service (§3.3a busy address: 1,000 transactions and 100 spent outputs for Medium, 10,000 and 1,000 for High). Forward, a busy address ends the branch at an "unknown service" lead; an error lets the trace go on through the exchange's wallet as if it were the sender's.
- **Level:** Medium or above (the engine's stop level); each case's level is under Result.
- **Question:** Do the address's counts over its whole history, as both hosts gave them, make it busy at the stop level (`service_from_summary`, as the engine calls it)? Not busy is an error.
- **Cases:** One case is one address that Bitfinex's list marks as a hot wallet on the Bitcoin chain (bitcoin or Omni Layer tokens). The list has 135 lines: 129 are other chains (Bitcoin Cash, Bitcoin SV, Liquid and others, some with addresses that look like Bitcoin's); the rest are the 3 hot and 3 cold cases. Counts read 2026-12-10.
- **Truth source and its limits:** Bitfinex's own list of its wallets (`wallets.txt` in its public `pub` repository, commit of 12 December 2022), each line an address and a label with "hot" or "cold". Limits: the exchange's own statement, not audited; as of its date (an address can have been retired since, and the counts run to the date read); one exchange's practice. Independent of the rule: the rule reads only the address's counts.
- **Result:** 0 errors of 3. `1Kr6QSydW9bFQG1mXiPNNu6WpJGmUa9i1g` (bitcoin): 494,735 transactions, 480,829 spent outputs: busy, high; `1BzjoD8rMvCjTDHhc7mUzG3ZB7idTjfW6U` (Omni Layer tokens): 1,159 transactions, 1,272 spent outputs: busy, medium; `1KYiKJEfdJtap9QX2v9BXJMpz2SfU4pgZw` (Omni Layer tokens): 145,850 transactions, 137,353 spent outputs: busy, high. Closest to the threshold (1,000 transactions and 100 spent outputs for Medium): the least active busy wallet had 1,159 transactions and 1,272 spent outputs (`1BzjoD8rMvCjTDHhc7mUzG3ZB7idTjfW6U`).
- **Rate:** None printed: 3 cases, fewer than 35; 1 independent entity, fewer than 5.
- **Entities:** 1: Bitfinex (3); one exchange.
- **Not covered:** Other exchanges' wallets; deposit addresses (the list names none); a wallet's counts at the time of a traced transfer (the rule uses the whole history to date, §3.3a).

### Busy-wallet detection: Bitfinex's cold wallets

- **Decision, and what an error does:** Whether an address's activity marks it as a service (§3.3a busy address: 1,000 transactions and 100 spent outputs for Medium, 10,000 and 1,000 for High). Forward, a busy address ends the branch at an "unknown service" lead; an error lets the trace go on through the exchange's wallet as if it were the sender's.
- **Level:** Medium or above (the engine's stop level); each case's level is under Result.
- **Question:** Do the address's counts over its whole history, as both hosts gave them, make it busy at the stop level (`service_from_summary`, as the engine calls it)? Not busy is an error.
- **Cases:** One case is one address that Bitfinex's list marks as a cold wallet on the Bitcoin chain (bitcoin or Omni Layer tokens). The list has 135 lines: 129 are other chains (Bitcoin Cash, Bitcoin SV, Liquid and others, some with addresses that look like Bitcoin's); the rest are the 3 hot and 3 cold cases. Counts read 2026-12-10.
- **Truth source and its limits:** Bitfinex's own list of its wallets (`wallets.txt` in its public `pub` repository, commit of 12 December 2022), each line an address and a label with "hot" or "cold". Limits: the exchange's own statement, not audited; as of its date (an address can have been retired since, and the counts run to the date read); one exchange's practice. Independent of the rule: the rule reads only the address's counts.
- **Result:** 2 errors of 3. `3JZq4atUahhuA9rLhXLMhhTo133J9rF97j` (bitcoin): 6,145 transactions, 5,992 spent outputs: busy, medium; `bc1qgdjqv0av3q56jvd82tkdjpy7gdp9ut8tlqmgrpmv24sq90ecnvqqjwvw97` (bitcoin): 357 transactions, 296 spent outputs: not busy; `191GkfPrxGuwdt5xsx3YXrVYVB8BT2FUx2` (Omni Layer tokens): 16 transactions, 0 spent outputs: not busy. Closest to the threshold (1,000 transactions and 100 spent outputs for Medium): the least active busy wallet had 6,145 transactions and 5,992 spent outputs (`3JZq4atUahhuA9rLhXLMhhTo133J9rF97j`); the most active wallet not busy had 357 transactions and 296 spent outputs (`bc1qgdjqv0av3q56jvd82tkdjpy7gdp9ut8tlqmgrpmv24sq90ecnvqqjwvw97`).
- **Rate:** None printed: 3 cases, fewer than 35; 1 independent entity, fewer than 5.
- **Entities:** 1: Bitfinex (3); one exchange.
- **Not covered:** Other exchanges' wallets. A cold wallet moves rarely by design, so the rule is not expected to catch a little-used one: the row shows how often it does.

### Busy-wallet detection on Ethereum and Tron: Bitfinex's hot wallets

- **Decision, and what an error does:** Whether an address's activity marks it as a service (§4, busy address: 1,000 transactions or token transfers, whichever is larger, for Medium, 10,000 for High). A trace that reaches a busy address ends there at an "unknown service" lead; an error lets it go on through the exchange's wallet as if it were the sender's. The same counts decide whether a wallet that always pays one address is a deposit address (§4.1: the destination busy and not a contract), which this row does not measure.
- **Level:** Medium or above (the engine's stop level); each case's level is under Result.
- **Question:** Do the address's counts over its whole history, as the app's reader gave them, make it busy at the stop level (`service_from_account`, as the engine calls it, after its contract check)? Not busy is an error.
- **Cases:** One case is one address that Bitfinex's list marks as a hot wallet on Ethereum ("ETH/ERC20": ether and its tokens) or Tron ("Tron TRX/TRC10/TRC20"). The list has 135 lines: 6 are on the Bitcoin chain (measured in the Bitcoin rows above), 123 are other chains (Ethereum Classic, Polygon and others, some with addresses that look like Ethereum's); the rest are the 3 hot and 3 cold cases. Counts read 2026-12-10 through the app's own reader (Alchemy on Ethereum, Tronscan and TronGrid on Tron) and checked by "Verify facts" against another operator (Ethereum: Infura's and publicnode's nodes, whose nonce counts only the transactions an address sent; Tron: TronGrid's lists, and Tronscan's): a case is admitted only when nothing contradicts the reader, and what could not be confirmed is listed with it.
- **Truth source and its limits:** Bitfinex's own list of its wallets (`wallets.txt` in its public `pub` repository, commit of 12 December 2022), each line an address and a label with "hot" or "cold". Limits: the exchange's own statement, not audited; as of its date (an address can have been retired since, and the counts run to the date read); one exchange's practice. Independent of the rule: the rule reads only the address's counts.
- **Result:** 0 errors of 3 (high 3). `0x77134cbc06cb00b66f4c7e623d5fdbf6777635ec` (Ethereum, "ETH/ERC20 hot wallet"): at least 10,000 transactions, at least 10,000 token transfers (read from eth-mainnet.g.alchemy.com at block 26,603,188; confirmed by mainnet.infura.io and ethereum-rpc.publicnode.com): busy, high; `0x876eabf441b2ee5b5b0554fd502a8e0600950cfa` (Ethereum, "ETH/ERC20 (old) hot wallet"): at least 10,000 transactions, at least 10,000 token transfers (read from eth-mainnet.g.alchemy.com at block 26,603,190; confirmed by mainnet.infura.io and ethereum-rpc.publicnode.com): busy, high; `TXFBqBbqJommqZf7BV8NNYzePh97UmJodJ` (Tron, "Tron TRX/TRC10/TRC20 hot wallet"): 2,540,356 transactions, 1,887,079 token transfers (read from Tronscan, or TronGrid where it fails at block 88,757,298; confirmed by api.trongrid.io (node API) and apilist.tronscanapi.com): busy, high.
- **Rate:** None printed: 3 cases, fewer than 35; 1 independent entity, fewer than 5.
- **Entities:** 1: Bitfinex (3); one exchange.
- **Not covered:** Other exchanges' wallets; Arbitrum, OP Mainnet and Base (the list names none); deposit addresses (the list names none); a wallet's counts at the time of a traced transfer (the rule uses the whole history to date, §4).

### Busy-wallet detection on Ethereum and Tron: Bitfinex's cold wallets

- **Decision, and what an error does:** Whether an address's activity marks it as a service (§4, busy address: 1,000 transactions or token transfers, whichever is larger, for Medium, 10,000 for High). A trace that reaches a busy address ends there at an "unknown service" lead; an error lets it go on through the exchange's wallet as if it were the sender's. The same counts decide whether a wallet that always pays one address is a deposit address (§4.1: the destination busy and not a contract), which this row does not measure.
- **Level:** Medium or above (the engine's stop level); each case's level is under Result.
- **Question:** Do the address's counts over its whole history, as the app's reader gave them, make it busy at the stop level (`service_from_account`, as the engine calls it, after its contract check)? Not busy is an error.
- **Cases:** One case is one address that Bitfinex's list marks as a cold wallet on Ethereum ("ETH/ERC20": ether and its tokens) or Tron ("Tron TRX/TRC10/TRC20"). The list has 135 lines: 6 are on the Bitcoin chain (measured in the Bitcoin rows above), 123 are other chains (Ethereum Classic, Polygon and others, some with addresses that look like Ethereum's); the rest are the 3 hot and 3 cold cases. Counts read 2026-12-10 through the app's own reader (Alchemy on Ethereum, Tronscan and TronGrid on Tron) and checked by "Verify facts" against another operator (Ethereum: Infura's and publicnode's nodes, whose nonce counts only the transactions an address sent; Tron: TronGrid's lists, and Tronscan's): a case is admitted only when nothing contradicts the reader, and what could not be confirmed is listed with it.
- **Truth source and its limits:** Bitfinex's own list of its wallets (`wallets.txt` in its public `pub` repository, commit of 12 December 2022), each line an address and a label with "hot" or "cold". Limits: the exchange's own statement, not audited; as of its date (an address can have been retired since, and the counts run to the date read); one exchange's practice. Independent of the rule: the rule reads only the address's counts.
- **Result:** 0 errors of 3 (high 2, medium 1). `0x742d35cc6634c0532925a3b844bc454e4438f44e` (Ethereum, "ETH/ERC20 cold wallet"): at least 10,000 transactions, at least 10,000 token transfers (read from eth-mainnet.g.alchemy.com at block 26,603,189; checked against mainnet.infura.io and ethereum-rpc.publicnode.com, which noted: Unverified: activity: recorded at least 10000 transactions and at least 10000 token transfers (10,000 movements or more (busy wallet, High)); mainnet.infura.io counts 3111 sent by block 26603189, and nothing counts the transactions and token transfers it received): busy, high; `0xc61b9bb3a7a0767e3179713f3a5c7a9aedce193c` (Ethereum, "ETH/ERC20 cold wallet"): 87 transactions, at least 1,000 token transfers (read from eth-mainnet.g.alchemy.com at block 26,603,190; checked against mainnet.infura.io and ethereum-rpc.publicnode.com, which noted: Unverified: activity: recorded 87 transactions and at least 1000 token transfers (1,000 to 9,999 movements (busy wallet, Medium)); not checked: no source counts a contract's activity (its nonce counts only the contracts it created); contract name Proxy not checked: no source looks names up; gap: activity counts (the busy-wallet check): not checked (no source other than the one the trace read could list or count them)): busy, medium; `TMhJviFWiaxvqKLdng9dmsi1H5H5yTGEeu` (Tron, "Tron TRX/TRC10/TRC20 cold wallet"): 10,791 transactions, 7,209 token transfers (read from Tronscan, or TronGrid where it fails at block 88,757,375; confirmed by api.trongrid.io (node API) and apilist.tronscanapi.com): busy, high.
- **Rate:** None printed: 3 cases, fewer than 35; 1 independent entity, fewer than 5.
- **Entities:** 1: Bitfinex (3); one exchange.
- **Not covered:** Other exchanges' wallets; Arbitrum, OP Mainnet and Base. A cold wallet moves rarely by design, so the rule is not expected to catch a little-used one: the row shows how often it does.

### Not measured

| Decision | Why it is not measured |
|---|---|
| Change detection (§3.2) | The only independent truth, change paid back to an address the sender is known to control, is the address-reuse signal the rule itself uses: measuring against it would be circular. |
| CoinJoin false positives (§3.3) | It needs single-owner transactions that meet the rule's preconditions (3 or more equal outputs to distinct addresses, inputs from 2 or more addresses) with an independent statement of the owner; no allowed source found lists them in useful numbers. |
| Peel steps (§3.4) | No allowed source says which transfers in a chain are one owner's, except court narratives of a few chains, which the golden cases (§7) replay. |
| Whirlpool and WabiSabi rounds (§3.3) | No coordinator's own list of rounds or fee addresses was found in useful numbers: Samourai's coordinator was shut down in April 2024, and Wasabi's source names a fixed fee address only up to release v1.1.10.3: v1.1.11 and the last 1.x release, v1.1.13.1 (both pinned), name an extended public key, from which the round code derives a new address each round; the source of Wasabi 2.x (WabiSabi) was not read. |
| JoinMarket rounds (§3.3) | It has no coordinator and no fee address, and no allowed source found lists its rounds. |
| Lightning channel closes (§3.3) | Not in the first set (ADR-0035 B.2). The independent truth would be the channels announced in Lightning gossip, which leaves out private channels; the corpus builder reads no gossip source yet. |
| Mining pool payouts (§3.3) | It needs a pool's own statement of its payout transactions or addresses, and none was found in an allowed source; the coinbase transactions are facts, but which batch payout is a pool's is the question. |
| Deposit addresses on Tron (§4.1) | No complaint read prints a Tron address in full as an account at an exchange: the recent ones print Tron addresses as wallets whose USDT the issuer froze, which they do not describe as anyone's account (ADR-0035 B.7). |
| Wrong service stops on Ethereum and Tron (§4, §4.1) | It needs addresses a document describes in words of their owner's own control (as the Bitcoin own-address row has); no complaint read describes an Ethereum or Tron address so, and an issuer's freeze list says nothing of who holds a wallet. |
| Arbitrum, OP Mainnet and Base (§4) | No truth source read names exchange wallets or deposit addresses on them. |
| Label accuracy (§2) | Whether a label names the real owner: no source independent of the label sources exists. Labels are off in every row above. |
