# Tracing methodology

What the engine does, how it decides, and how it reports uncertainty.
This document is the reference; code comments link back to the section that justifies them.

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
   "below value threshold". An amount below the threshold that reaches an address already
   known as an endpoint in the same trace (a label, or an address check already made) still
   counts toward that endpoint, e.g. a small test payment before the main deposit. No extra
   lookups are made for small amounts.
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
histories leave out every later movement. The seed must be confirmed at or below the block.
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
  Medium. Then a mixed lead whose
  mixing transaction is neither on its path, nor its own transaction, nor the mixing the
  trace started with, says in its evidence that the mixing happened on another route.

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
Planned: fresh-address and fiat-round signals. Weights are initial values to be calibrated.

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
Exactly: the input's witness script, as the data source prints it, is the seven items
`OP_PUSHNUM_2 OP_PUSHBYTES_33 ‹key› OP_PUSHBYTES_33 ‹key› OP_PUSHNUM_2 OP_CHECKMULTISIG`; it is
a force close when the transaction's locktime has 0x20 as its top byte and the input's
sequence 0x80 as its top byte, else a mutual close when it has at most two outputs that are
not OP_RETURN. A channel close followed as an ordinary transaction mixes, in both
directions (§6).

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
  fact again.
- **Endpoints.** Labels that stop (§2); contracts (funds sent to a contract are pooled:
  "Sent to a contract", named from labels or the verified contract name), except
  smart-contract wallets, which hold their owners' funds like a plain address and are
  followed through (Safe multisigs: on Ethereum by the hash of their code, identical for
  every proxy a Safe factory creates, `SAFE_PROXY_CODE_HASHES`, ADR-0024; a name alone
  from verified source is not enough, a v1.1.1 proxy's source calls it `Proxy`; on Tron by the
  explorer's contract name `GnosisSafeProxy` or `SafeProxy`, `CONTRACT_WALLET_NAMES`); busy addresses
  (1,000+ transactions or token transfers: Medium, 10,000+: High, `ACCOUNT_SERVICE_*`; or a
  history longer than the trace's history limit); deposit addresses (§4.1). Perpetrators'
  and persons' wallets are followed. Backward, tokens issued by the zero address (Tron:
  its "black hole" address) end as "Newly issued", and credits the history does not show as
  "Credited without a transfer". Forward, funds sent to the zero address are "Destroyed"
  (burned; a fact). The address a trace starts at is followed whatever its label (it was
  chosen), unless it is a contract other than a contract wallet: then it ends there like any
  contract, as its label's endpoint when that label stops (a bridge: its record of the
  starting transfer is read, §4.4). The zero address is recognised before labels (a label on
  it would hide every mint and burn).
- **Same transfer, two sources.** A transfer is recognised by its transaction, block and
  index within it, not by its position in the block: token transfer lists (TronGrid's,
  for one) do not say where a transaction sits in its block, while the transaction
  lookup does. When the indexes differ too (TronGrid's TRC-20 lists number an address's own
  transfers in a transaction, its lookups number event logs; Tronscan uses its own order),
  the transfer is the one of the same transaction with the same counterparty (and at least
  the amount).
- **Order within a Tron block.** Tron sources do not give the order of transactions in a
  block, so within one block incoming transfers are taken to come first, then fees, then
  outgoing transfers (an address cannot spend what it has not received). Ethereum
  histories are in exact chain order.
- **Swaps** (§4.3) continue in the asset received.
- **Accounting.** Every lead says how much of the seed amount it stands for
  (`seed_equivalent`, equal to its amount unless swapped): leads + fees + small branches
  = the traced amount, except under Poison. A tiny replay correction that cannot be taken
  back is counted in `over_allocated`.
- **Limits.** Max hops (transfers from the seed), max addresses (histories read) and the
  history limit per address (default 2,000 movements).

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

Implemented: when traced funds leave an address to a contract and the same transaction
pays that address another asset, the trace continues at the address in the received asset:
the traced share of what was sent, applied to what came back (an allocation, Medium). The
graph shows the swap through the contract; the edge names it from labels or the verified
contract name; both sides of the swap carry the contract (`swap` on flows and graph
edges). Backward, funds that came out of a swap are traced back through what the
recipient gave in the same transaction. Swaps that pay a different address (swap and send)
end at the contract. Wrapping ether into WETH and unwrapping it are swaps at the WETH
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
(`ct_trace::account::allocate`, exact `u128` arithmetic with 256-bit intermediate products).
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

## 6. Confidence

| Level | Meaning |
|---|---|
| Certain | On-chain fact |
| High | Deterministic protocol match or multiple strong signals agree |
| Medium | One strong signal, or several weak ones agree |
| Low | Weak or single weak signal; shown but never followed automatically |

A path's confidence is the **lowest** confidence of any hop on it.

**Amounts after mixing are allocations, not facts.** A lead's amount is an on-chain fact
only if the traced funds were never mixed with other funds on the way (forward: every input
of each transaction was a coin wholly made of traced funds that were never mixed — a coin
only partly traced, or a share after mixing, counts as other funds; backward: every output
with value was traced; fees are not other funds). A trace continued with only part of an output starts as an
allocation. After mixing, amounts are pro-rata shares: the lead records the transaction where the
funds were first mixed (`mixed_in`), shows "pro-rata share", and a lead that would be a
fact (funds at rest, not followed) becomes an inference about the amount (Medium) whose
evidence names that transaction. Identifications (labels, service and CoinJoin detection)
keep their own confidence; the amount basis is shown next to them.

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
  listed; the listed sources are followed as usual. Tokens and Base are unaffected.
- **Account-chain balances the history does not show** (staking, rewards, Tether's
  destruction of frozen funds, which emits no transfer) appear as "Credited without a
  transfer" backward, or as a shortfall in the replay.
- **On-demand analysis:** clusters are built from what the trace touched, not from the
  whole chain, so they can be smaller than the true wallet. This under-merges (safe)
  rather than over-merges (dangerous).
