# Bitcoin reference: disagreements with the engine

The reference (`reference.rs`, `rules.rs`) computes a Bitcoin report from `docs/TRACING.md`
alone (ADR-0035 A.8); `../reference_btc.rs` compares it with the engine's report, exactly, on
every recording of the `bitcoin` and `bitcoin-scenarios` sets and on the synthetic graphs of
`generator.rs`. Each disagreement below is OPEN until an adjudicator, who may read the engine,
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

- **Status:** OPEN (raised by a reviewer who read the engine, after the round-1 re-run; for the
  blind builder to re-read §2 "The start" and re-run).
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

## Interpretations

Places where TRACING.md left a choice; the reference takes the reading given. Those marked
with a coverage key are counted in the synthetic run (`INTERPRETED` in `../reference_btc.rs`)
and each is reached at least once; "agrees" means no compared case differs on it.

1. **Channel-close items** (§3.3, "Lightning channels", "seven items separated by spaces"):
   one or more spaces separate two items, so an item is never empty and two spaces in a row
   are one separator (the data source prints one). The two ‹key› items are not examined (the
   text now says so; D1, resolved), which the synthetic run reaches under the rule key
   "channel-close key item not 66 hex characters". Key: "witness script items separated by
   several spaces". Agrees; the reading is tested, not idle: splitting at every single space
   (two spaces making an empty item) makes 5 of the default 2,400 synthetic cases differ.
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
