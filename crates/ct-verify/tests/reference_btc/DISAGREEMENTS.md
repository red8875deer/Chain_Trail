# Bitcoin reference: disagreements with the engine

The reference (`reference.rs`, `rules.rs`) computes a Bitcoin report from `docs/TRACING.md`
alone (ADR-0035 A.8); `../reference_btc.rs` compares it with the engine's report, exactly, on
every recording of the `bitcoin` and `bitcoin-scenarios` sets and on the synthetic graphs of
`generator.rs` (with the boundary modes of `boundaries.rs`). Each disagreement below is OPEN
until an adjudicator, who may read the engine,
adds an "Adjudication": ENGINE BUG (engine fixed), DOC GAP (TRACING.md changed) or REFERENCE BUG
(the sentence misread).

Round 1: 161 of 161 recordings compared, no difference. Synthetic (default 2,400 graphs,
`CT_REFERENCE_CASES` raises it): every difference is D1 (cases 824 and 1725 of the default run;
9 of 10,000 with `CT_REFERENCE_CASES=10000`: 824, 1725, 3746, 4544, 5525, 6103, 8264, 9264,
9424). Each differing case prints the readings below it used; all nine used only
"witness script key not 33 bytes".

Re-run after the round-1 adjudication (the reference updated to §3.3 "Lightning channels" as it
now reads: the two key items are not examined): 161 of 161 recordings compared, no difference;
synthetic, default 2,400 graphs (2,142 compared, 258 refused by both), no difference; 10,000
and 40,000 graphs (`CT_REFERENCE_CASES`), no difference. The generator now also gives
channel closes a key item of 64 or 68 hex characters or of other characters (`OP_0`, `zz`), and
two spaces between two items now and then. Every mutation is caught by a difference. Nothing
is OPEN.

Round 2 (the review after round 1). The reference now follows §2 "The start" as it reads
after D2 and §3.3's witness items as "separated by runs of whitespace" (Unicode whitespace,
none at the ends); 12 boundary modes (`boundaries.rs`, one case in 32 each) put every rule
boundary the review named exactly at, just under and just over the value, each with a
mutation in `rules.rs` and a "… decided" coverage key counting the cases where the boundary
changed the outcome (`RULES`; the rarer ones must be reached at least 5 times, `OFTEN_RULES`).
Newly compared: whether an edge has a note where §2 "Flows" says what the note is, the
transactions a lead's evidence must name (§2 "Two passes at the end", §6), and, when both
refuse, the rule that refused; each recording set must list at least one recording and
every listed one is compared. Results: 161 of 161 recordings compared (`bitcoin` 150,
`bitcoin-scenarios` 11), no difference. Synthetic, default 3,200 graphs: 2,936 compared, 264
refused by both (every one for a rule the reference refuses it by: as-of 155, minimum 69, no
seed output 25, share 15), 14 differ, every one only as D3 (cases 577, 867, 896, 900, 964,
1315, 1569, 1604, 1731, 2209, 2240, 2916, 3012, 3171). 10,000 graphs: 9,200 compared, 800
refused by both, 33 differ, every one only as D3. Each of the 44 mutations is caught by a
difference (the test prints the counts); "default minimum one sat higher" mostly by the
report's `min_amount` itself, while a part exactly at a default minimum of 100,000 sats
(100,000,000 traced; key "part exactly at a default minimum of 0.1%") is what "<= for < at the
minimum" turns around. D2 is resolved (the reference follows §2 as
changed; `d2_whole_transaction_burning_everything` passes). OPEN: D3.

Follow-up round 1 (D3 adjudicated: ENGINE BUG, the engine fixed). Re-run: 161 of 161
recordings compared, no difference; synthetic, default 3,200 graphs: 2,936 compared, 264
refused by both (as-of 155, minimum 69, no seed output 25, share 15), none differ; 10,000
graphs: 9,200 compared, 800 refused by both, none differ; every mutation is still caught.
Nothing is OPEN.

Follow-up round 2 (the reference updated to §2 "Two passes at the end" as it reads after D3).
For funds at rest in an unconfirmed coin the reference now requires the coin's own
transaction in the evidence as well as an earlier unconfirmed one, and, when the coin's own
is the first not confirmed, exactly once (interpretation 25; counted only where the text
fixes the count). `d3_smallest_case` runs the D3 graph and the same graph with U1 confirmed;
the coverage the test asserts gained "lead behind two unconfirmed transactions", "at rest
unconfirmed: its own transaction the first unconfirmed" and "at rest unconfirmed behind an
earlier unconfirmed transaction" (each at least 5 times in the default run) and the reading
"at rest unconfirmed, mixed in its own transaction"; three mutations were added: "last
unconfirmed transaction on the path named", "every unconfirmed transaction on the path
named" and "unconfirmed coin's own transaction named twice". The `(D3 only)` marking is
gone. Re-run: 161 of 161 recordings compared (`bitcoin` 150, `bitcoin-scenarios` 11), no
difference; synthetic, default 3,200 graphs: 2,936 compared, 264 refused by both (as-of 155,
minimum 69, no seed output 25, share 15), none differ; 10,000 graphs: 9,200 compared, 800
refused by both, none differ. Each of the 47 mutations is caught by a difference (the three
new ones in 18, 21 and 12 synthetic cases). Nothing is OPEN.

After the engine's "change" edges began to say what picked the output (ADR-0036 stage 4a:
`evidence` on the role, the signals that voted or the CoinJoin amount match). §2 "Flows" now
says so and calls it an explanation, not a rule, so `compare.rs` compares a change edge's role
and confidence and leaves that text out, as it leaves out the other evidence texts' wording.
`reference.rs` changed in one way only: the two places that make a change edge fill the new
field with nothing, because the engine's type now requires it; no rule was read from the
engine for it. The stored reports with a change edge were refreshed for the new field
(ADR-0035 A.13: `bitcoin` 40, `bitcoin-scenarios` 4; recordings kept). Re-run: 161 of 161
recordings compared (`bitcoin` 150, `bitcoin-scenarios` 11), no difference; synthetic, default
3,200 graphs: 2,936 compared, 264 refused by both, none differ; every mutation is still
caught. Nothing is OPEN.

## D1. A 2-of-2 witness script whose key is not 33 bytes is a channel close to the engine

- **Status:** RESOLVED (adjudicated in round 1: DOC GAP). The reference now follows §3.3 as
  changed: the third and fifth items are not examined, so `d1_case(64)` is a mutual channel
  close for both, and `d1_smallest_case` passes. (The generator draws more for a channel
  close now, so the case numbers above name other graphs; every synthetic case agrees.)
- **Smallest case:** `generator::d1_case(64)`, run by the test `d1_smallest_case`
  (`cargo test -p ct-verify --test reference_btc d1_smallest_case`). Transaction S (block 100)
  pays one output, 9,990,000 sats, to address A. Transaction C (block 101, locktime 0,
  sequence 0xffffffff) spends S:0 alone; the input's witness script is
  `OP_PUSHNUM_2 OP_PUSHBYTES_33 02 11…11 (66 hex characters) OP_PUSHBYTES_33 03 22…22
  (64 hex characters, 32 bytes) OP_PUSHNUM_2 OP_CHECKMULTISIG`; C has one output, 9,980,000
  sats to address B, unspent. Forward from the output S:0, `max_hops` 3, `max_txs` 10,
  address checks off, stop level Medium, no minimum, no as-of. The same graph with a second key
  of 66 hex characters (`d1_case(66)`) agrees: both see a channel close.
- **TRACING.md, §3.3 "Lightning channels":** "Exactly: the input's witness script, as the data
  source prints it, is the seven items `OP_PUSHNUM_2 OP_PUSHBYTES_33 ‹key› OP_PUSHBYTES_33 ‹key›
  OP_PUSHNUM_2 OP_CHECKMULTISIG`; it is a force close when the transaction's locktime has 0x20
  as its top byte and the input's sequence 0x80 as its top byte, else a mutual close when it
  has at most two outputs that are not OP_RETURN. A channel close followed as an ordinary
  transaction mixes, in both directions (§6)."
- **Reference expects:** `OP_PUSHBYTES_33 ‹key›` pushes 33 bytes, so each ‹key› is 66 hex
  characters as the data source prints it. A 64-character item after `OP_PUSHBYTES_33` is not
  that script, so C is no channel close: an ordinary one-owner payment. Lead "Funds at rest
  (unspent)" at B, C:0, 9,980,000 sats, a fact (confidence certain), `mixed_in` none; the flow
  S:0 → C:0 unmixed.
- **Engine gives:** C is a channel close. The same lead is `mixed_in` C with claim
  inference `allocation.pro_rata` Medium (confidence medium), and the flow S:0 → C:0 is mixed
  in C. Every other compared field agrees.

Adjudication (round 1): DOC GAP. The sentence names the five opcodes but not whether the two
‹key› items are checked, and both readings are fair: the reference's (a key pushed by
`OP_PUSHBYTES_33` is 33 bytes, so 66 hex characters) and the engine's (‹key› stands for
whatever item is there; only the five opcodes are compared). The engine's reading is
acceptable: the data source prints exactly the 33 bytes an `OP_PUSHBYTES_33` pushes, as 66 hex
characters, so on real data the two readings never differ (every one of the 851 two-of-two
witness scripts in the `bitcoin` and `bitcoin-scenarios` recordings, repeats counted, has two
66-character keys); only made-up data can put another item there. Where they differ, the
engine's answer is the cautious one (a likely channel close, an allocation at Medium, not a
fact), so it presents no guess as a fact, and the amounts are the same. The detection rule
is not changed. TRACING.md §3.3, "Lightning channels": the "Exactly" sentence now says the
script is seven items separated by spaces, the first, second, fourth, sixth and seventh
exactly those words, and the two ‹key› items (the third and fifth) not examined at all,
whatever their length or characters; an item of another length there does not stop the
match. With that reading, `d1_case(64)` is a mutual channel close like `d1_case(66)`. No
engine change, no short-trace report changed.

## D2. A whole-transaction start with nothing outside OP_RETURN

- **Status:** RESOLVED (DOC GAP: §2 "The start" changed, quoted below; no engine change). The
  reference used to refuse such a start ("no seed output"); it now follows the text: no seed
  outputs, forward an amount of 0 (refused under the default minimum or any minimum above 0,
  under a minimum of 0 traced with nothing queued and `txs_examined` 1), backward the sum of
  all outputs traced back like any whole transaction. Re-run: the fixed test
  `d2_whole_transaction_burning_everything` (both directions, the default minimum and a
  minimum of 0, with 990,000 sats or 0 sats paid to the OP_RETURN) agrees in all 8 settings,
  refusing the same 3 for the same rule (the minimum); the start mode of `boundaries.rs`
  draws such burns both ways (two OP_RETURNs and a 0-sat output, every output 0 sats, a
  coinbase with nothing outside OP_RETURN) under minimums of 0, 1 and the default, and a
  whole transaction with a 0-sat output among others: every one agrees. Coverage keys "whole
  transaction without seed outputs (forward)" / "(backward)", "a burn traced back", "whole
  transaction: a 0-sat output left out"; mutations "whole transaction with 0-sat seed outputs"
  and "burn traced back with amount 0" are caught.
- **Raised by** a reviewer who read the engine, after the round-1 re-run.
- **Case:** a coinbase (block 98) pays 1,000,000 sats to address A; transaction T (block 100)
  spends it alone and pays 990,000 sats to an OP_RETURN and 10,000 sats in fees, nothing else.
  From the whole transaction T: backward, 990,000 sats traced, `seed_outputs` empty, one lead
  "Newly mined coins (block 98)" of 990,000 sats, a fact; forward, refused under the default
  minimum, and under a minimum of 0 a report of 0 sats with no leads, flows or small branches.
- **TRACING.md §2 now says:** "A whole transaction none of whose outputs outside OP_RETURN holds
  more than 0 sats (a burn, say: all its value paid to an OP_RETURN) has no seed outputs, so
  `seed_outputs` is empty and no listed output carries the amount (what is left has no first
  output to go to). Forward, its amount is 0. Backward, its amount is still the sum of all its
  outputs (the OP_RETURNs' values), and the transaction is traced back with that amount like any
  whole transaction (a burn is traced back to the coins that paid for it). An amount of 0
  (forward always, backward when every output holds 0 sats) is refused under the default
  minimum, which is never under 1 sat, and under any minimum above 0 (a minimum larger than the
  traced amount), as is every continuation share (0, or more than the amount); under a minimum
  of 0 it is traced: forward nothing is queued, so the report has no leads, flows or small
  branches and `txs_examined` is 1 (the seed transaction); backward the transaction is the one
  branch, of 0 sats, taken by the rules below like any other."

## D3. Funds at rest in an unconfirmed coin, reached through an earlier unconfirmed transaction

- **Status:** RESOLVED (adjudicated in follow-up round 1: ENGINE BUG; the engine now names
  the first unconfirmed transaction on the path for these leads too, and the smallest case
  agrees). The reference follows §2 as changed (follow-up round 2): such a lead's evidence
  must name U1 and U2; with U1 confirmed, U2 exactly once. `d3_smallest_case` checks both
  graphs, the reference's names on its own and the engine against it; both agree.
- **Smallest case:** `boundaries::d3_case(false)`, run by the test `d3_smallest_case`
  (`cargo test -p ct-verify --test reference_btc d3_smallest_case`). Transaction S (block 199)
  pays one output X, 5,000,000 sats, to a fresh address; U1, not confirmed, spends X alone and
  pays Y 4,990,000 sats; U2, not confirmed, spends Y alone and pays Z 4,980,000 sats,
  unspent. Forward from the output S:0, `max_hops` 4, `max_txs` 50, minimum 1 sat, address
  checks off, stop level Medium, no as-of. (U1 is
  `19e2e66cb454334395759d13eaac4a2c6aa7327ddf84a4225f8af098a602d17e`, U2
  `1f28bb92486b699f69e9e80e69bf1d7175ea1486cca841383eae5328abcb9c93`.)
- **TRACING.md, §2 "Two passes at the end":** "A lead whose path holds a transaction the
  trace fetched to follow funds (not one only sampled) that is not confirmed (the first such
  on the path is named): a fact becomes a Medium inference ("unconfirmed"), an inference is at
  most Medium, a label's title says "(reached through an unconfirmed transaction)"; the
  lead's confidence is at most Medium." And §2 (the rules of the trace): "Any lead whose route
  passes through an unconfirmed transaction is at most Medium and says so (in its evidence, or
  for a label in its title: "reached through an unconfirmed transaction")."
- **Reference expects:** the lead "Funds at rest (unconfirmed)" at Z (U2:0, 4,980,000 sats, a
  Medium inference) is a lead whose path holds U1, the first transaction not confirmed on it,
  so its evidence names U1.
- **Engine gives:** the same lead, every compared field equal, but its evidence is only
  "transaction U2 is not confirmed yet: it can still be replaced or dropped, so the funds may
  not end up here": U1 is not named. (Leads of other kinds behind U1 do name it: "transaction
  U1 on the route is not confirmed yet".)
- **Where:** in the synthetic run only leads "Funds at rest (unconfirmed)" behind an earlier
  unconfirmed transaction differ, and only in the names their evidence must hold (a mixed one
  names the mixing transaction and misses the unconfirmed one): 14 of the default 3,200 cases,
  33 of 10,000 (the test marks such a case "(D3 only)"). No recording has such a lead.
- **Possible readings:** the pass names the first unconfirmed transaction on every lead's path,
  this one included (the reference); or a lead already Medium for its own unconfirmed coin,
  saying so in its evidence, is left as it is (the engine). The text does not except it, and
  it does not say whether the coin's own transaction counts as on its path; either way U1 is
  on it and comes first.

Adjudication (follow-up round 1): ENGINE BUG. The reference reads the sentence right: the
first transaction not confirmed on a lead's path is named, and the text makes no exception
for funds at rest in an unconfirmed coin. The engine left such a lead's evidence as it was
(naming only the coin's own transaction), a skip whose only purpose is not to name the
coin's own transaction twice when it is the first not confirmed. When an earlier
transaction on the path is not confirmed (U1 here), the skip dropped it with no reason,
although it is the one that matters first: if U1 is dropped or replaced, U2 goes with it,
and the funds never reach Z. The engine now names it: the lead at Z says that U2 is not
confirmed yet and that U1 on the route is not confirmed yet; when the coin's own
transaction is the first not confirmed, it is named once, as before. The lead's claim kind,
heuristic, confidence (Medium already) and amount are unchanged, so no guess becomes a fact
and the accounting is untouched; only the evidence gains the name. A test on the D3 graph
(and on the same graph with U1 confirmed, which must name U2 once and nothing else) failed
before the fix and passes after it. TRACING.md §2, "Two passes at the end", now says in
plain words that the rule holds for funds at rest in an unconfirmed coin too: the coin's own
transaction is on its path (last), an earlier unconfirmed one is named as well, and the
coin's own is named once. No recording, short-trace report or fixture has such a lead
(every short trace replays to its stored report), so none was refreshed. Re-run: the
counts above; every synthetic case that differed only as D3 now agrees.

## Interpretations

Places where TRACING.md left a choice; the reference takes the reading given. Those marked
with a coverage key are counted in the synthetic run (`INTERPRETED` in `../reference_btc.rs`)
and each is reached at least once; "agrees" means no compared case differs on it.

1. **Channel-close items** (§3.3, "Lightning channels"): no longer a reading. The text now says
   the items are "separated by runs of whitespace (one or more whitespace characters in a
   row, as Unicode counts them … make one separator; whitespace at the start or the end is
   ignored, so no item is ever empty)"; the reference splits with Rust's `split_whitespace`
   (Unicode White_Space). The boundary modes give closes items separated by tabs, line
   breaks, `\r\n`, U+00A0, U+2003, U+3000, U+0085 and U+2028, and whitespace at either end:
   rule key "channel close: whitespace other than spaces decided", mutation "witness items
   split at spaces only" (caught). The two ‹key› items are not examined (D1, resolved); rule
   key "channel-close key item not 66 hex characters". Agrees.
2. **Busy-address counts** (§3.3a table, "Busy address: transactions and spent outputs"): the
   address summary's `tx_count` and `spent_outputs` as given; its unconfirmed counts are not
   added. Exercised with 999 or 9,999 transactions plus 10 unconfirmed ones. Agrees.
3. **"The amount traced"** (§2 "The report", `seed_amount`; the default minimum is "0.1% of
   the traced amount"): with a continuation `seed_share`, that share; otherwise the seed
   outputs' amount. Agrees.
4. **Whole transaction traced back with an OP_RETURN value** (§2 "The start": "the sum of all
   its outputs (an OP_RETURN's value included)" and "what that leaves goes to the first"): the
   seed outputs (not OP_RETURN, more than 0) get value × traced ÷ amount, rounded down, and all
   that is left, the OP_RETURN's share included, goes to the first, so `seed_outputs[0]`'s part
   can exceed its value. Keys: "whole transaction back with an OP_RETURN value", "first seed
   output's part above its value". Agrees.
5. **A seed output whose part is 0** (§2 "The start": "Forward, every seed output is a coin of
   its own"): still queued; under the minimum it is a small branch of 0 sats. Key: "seed output
   with a part of 0". Agrees.
6. **"Already known as an endpoint"** (§2 forward step 1, "(an earlier address check found a
   busy wallet)"; backward step 8, "only against what is known"): only a busy-wallet result.
   An address whose check failed is not known as an endpoint, so a small part reaching it is a
   small branch, and at the budget it is "not followed: budget". Key: "small part to an address
   whose check failed". Agrees.
7. **As-of before "spent without the spending transaction"** (§2 forward step 4): a spend in a
   later block (or unconfirmed) is not made even when the record lacks the spending
   transaction, so the coin is at rest rather than a data error. Key: "spent without its
   transaction, after the as-of block". Agrees.
8. **A failed fetch** (§2 step 7; "Counts", `txs_examined`: "distinct transactions fetched"):
   fetched nothing, so it counts neither in `txs_examined` nor against the transaction budget.
   Key: "budget decided with a failed fetch not counted". Agrees.
9. **Role of backward edges from a transaction** (§2 "Flows": "one edge from the transaction
   to each of them" for a CoinJoin's other traced outputs, a service or a mining payout; only
   the ordinary edge is named "source"): these edges are role "source" too. Agrees.
10. **A backward CoinJoin at a whole-transaction seed** (§2 "Flows": "not to the transaction
    itself" is said of a service or mining payout only): a CoinJoin's edges skip the whole
    transaction's own traced output as well. Key: "backward CoinJoin at a whole-transaction
    seed". Agrees.
11. **`peel_steps` forward** ("each part going through a peel step"): one per coin taken
    through a peel-step transaction at step 11, whether or not that coin was on the chain.
    Agrees.
12. **Tx0 premix addresses** (§3.3 Tx0, "Every premix output goes to an address of its own"):
    the premix outputs' addresses are pairwise distinct; another (change or fee) output may
    pay one of them. Key: "Tx0 premix address shared with another output". Agrees.
13. **One-owner rules after a sample failure** (§3.3a: "The first that holds decides … the
    rules after it are not tried"; "A sample that cannot be read … stops the branch away from
    the start, even when a rule already holds"): a failed sample does not end the trying; the
    later rules are still tried on the samples read, and the first failure in reading order
    gives the stop reason. Key: "sample failure then another rule tried". Agrees.
14. **An unconfirmed route** (§2 "Two passes at the end": "an inference is at most Medium …
    the lead's confidence is at most Medium"): the claim's own confidence is lowered to Medium,
    not only the lead's `confidence` field. Key: "unconfirmed route lowers an inference".
    Agrees.
15. **Budget parts past 200** (§2 "Leads": "filed without address and output"): only the
    address and the output are dropped; `via`, hops and path stay as the part brought them.
    Agrees.
16. **A failed spends read** (§2 forward step 4: "read at once, the first time one is
    needed"): not remembered; read again when another coin of that transaction needs it (as
    a failed sample is). Spends that cannot be read are exercised; a second coin of such a
    transaction is not counted separately. Agrees.
17. **Held parts queued again** (§2 "Order of work"): they join an entry already in the queue
    like any arriving part. Agrees.
18. **Merged lead time** (§2 "Leads", "Merged parts keep the earliest; none for a transaction
    not confirmed"): the earliest known time; a part without a time does not clear a known one.
    Agrees.
19. **The traced coin's input in a CoinJoin** (§3.3 "Change in a CoinJoin", "for an input of
    value v"): the input whose previous output is the traced coin (txid and output). Agrees.
20. **Forward CoinJoin change "kept per input as in §5"**: the amount so far is capped at the
    input's value (§5's min(T, W)) before × change ÷ input; a later part passes on only what it
    raises that by. Keys: "CoinJoin change: a later part", "CoinJoin change of 0 sats queued".
    Agrees.
21. **High Tx0 lead** (§2 "Flows": "A High Tx0's premix parts, if more than 0, then give one
    payment edge"): the lead, like the edge, is made only when the premix parts add up to more
    than 0. Agrees.
22. **Which rule refused** (TRACING.md gives no refusal texts): when both refuse, the engine's
    refusal is read by the word its message uses: "minimum" the minimum, "share" the
    continuation share, "output", "address" or "not pay" a seed output that is not there,
    "block" or "confirmed" the as-of block; any error other than invalid input is the data
    source's (the seed transaction could not be read). The reference lists every rule that
    refuses the start (several can at once: an unpaid address under a minimum, say), and the
    engine's must be among them. Agrees in every refused case (the engine names one rule).
23. **A seed output that is not there** (§2 "The start" names the seed outputs of an output, an
    address or a whole transaction, but not what a seed naming an output the transaction does
    not have, or an address it does not pay, gives): refused, as there is nothing to trace.
    Keys: "refused: no such output", "refused: no output to the address". Agrees (both refuse,
    the engine with "transaction … does not pay …" or a message naming the output).
24. **Edge notes** (§2 "Flows": an ordinary transaction's edge carries "the channel close, else
    the verdict's note, else its shape when it has one"): only whether a note is there is
    compared, and only for the edges of a transaction followed as an ordinary one: a note for
    a channel close or a transaction with a shape (§3.3a; whatever its verdict, as the verdict's
    note or the shape is then there), none for a transaction of the ordinary kind (§3.3). Not
    compared: a Tx0 or a CoinJoin followed as an ordinary transaction (the text gives it no
    shape or verdict to note), and the edges of CoinJoins, Tx0 premixes, services and mining
    payouts (the text does not say what their note is). Agrees.
25. **Evidence** (TRACING.md gives no Bitcoin evidence text): a lead's inference must name, in
    its evidence, the mixing transaction (§6: "whose evidence names the transaction"; an
    inference "adds that evidence") and the first unconfirmed transaction on its path (§2 "Two
    passes at the end"); a name is a txid found in the evidence text (its strings taken
    together). Funds at rest in an unconfirmed coin (an `at_rest` lead whose coin's
    transaction is not confirmed) must name the coin's own transaction too (§2: "the evidence
    names that earlier one as well as the coin's own"); when the coin's own is the first not
    confirmed, the text says the evidence "names it, once", read as: its txid occurs exactly
    once in the evidence text. The count is compared only there, and not when the lead is mixed
    in that same transaction (§6 then names it as the mixing transaction as well, and the text
    does not say whether that is a second naming; key "at rest unconfirmed, mixed in its own
    transaction"). Evidence that names more than these is not a difference (the text does not
    say the evidence names nothing else), so a reference requiring fewer names would not be
    noticed: the mutations here each require a name or a count the engine must not give.
    Evidence saying "the mixing happened on another route" names no transaction the text
    fixes, so it is not compared. Agrees (it differed only as D3, now resolved).
26. **"Trace stopped by you"** (§2): the in-memory and replay providers used here cannot cancel
    a trace, so a stop by the user is not compared; nothing is read into it.
