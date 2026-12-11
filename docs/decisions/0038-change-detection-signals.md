# 0038: New change-detection signals: measured, neither adopted

**Status:** Proposed (2026-12-11). The owner chose to measure fresh-address before building
it (2026-12-11); the measurement (point 2) decided against it.

## Context
ROADMAP Phase 1 lists "Change detection: fresh-address and fiat-round-amount signals", and
TRACING.md §3.2 says both are planned. A change guess of Medium or more names a "change" edge and
can make a peel step (§3.4), so a new signal changes where traces go and what they report; it has
to be measured before it is trusted (ADR-0015, ADR-0035).

Both signals need data that no trace reads today:
- **Fresh address** ("the change goes to an address never used before; the payment to one that
  was"; Meiklejohn et al. 2013, Kappos et al. 2022) needs each output address's history up to the
  transaction: one or more Esplora requests per output.
- **Fiat-round amount** ("the payment is a round amount in dollars") needs the BTC price at the
  transaction's time. DATA_SOURCES.md names mempool.space's `/api/v1/historical-price`; nothing
  reads it yet.

So the stored recordings cannot test either. A trace that makes a request its recording lacks
fails to replay (ADR-0035 A.7), so adding either read to the engine means recording the Bitcoin
short-trace set again, which ADR-0035 A.1 calls a new version of the set, and hours of paced live
requests.

**What the stored data says about today's rules.** `crates/ct-verify/examples/change_eval.rs` runs
the rules over every Bitcoin transaction the repository already holds (the short-trace sets and
the golden recordings) with no request to any host. Two kinds of transaction have a change output
known without the signals being measured: one output pays an input's address (address reuse; the
other signals are measured on these with reuse left out), or one output is later spent together
with a coin of one of the first transaction's input addresses (co-spending, §3.1). On 2026-12-11,
883 transactions could get a guess; 309 got High, 244 Medium, 23 Low and 307 none.

| Known change by address reuse, reuse left out (207) | Names the change | Names another output |
|---|---|---|
| Script type | 70 | 0 |
| Round payment | 50 | 0 |
| Optimal change | 14 | 3 |
| **Combined:** High 29 right, 0 wrong; Medium 63 right, 0 wrong; Low 6 right, 3 wrong; no guess 106 | | |

Only 3 co-spent cases exist in the stored data; all three are named right (two at Medium, one
Low). Both kinds lean towards old wallets that reuse addresses, so these are counts for the
stored data, not error rates (ADR-0035 B prints a rate only above a minimum n and entity
diversity). What they show is that the rules that fire are rarely wrong; the gap is coverage:
about half of the reuse cases get no usable guess without reuse, and most of those are two-output
payments with one script type throughout, where only a signal from outside the transaction can
help.

## Decision
1. **Measure before changing.** `ct_heuristics::btc::change_votes` gives each signal's vote and
   `combine_votes` the guess (`detect_change` is the two together; no rule, weight or evidence
   text changes, and every stored report stays as it is). `change_eval` measures any signal, or
   any signal left out, on stored data. A new signal is adopted only with its counts from that
   tool on recordings that hold the data it needs.
2. **Fresh address is not adopted: measured, it adds no reliable guess.** Before building it
   (a new version of the Bitcoin short-trace set, hours of live requests), what it needs was read
   once for the stored transactions with two or three spendable outputs: `change_eval read`, from
   mempool.space alone at one request a second (2026-12-11, about 40 minutes), kept in
   `crates/ct-verify/tests/change_signals/fresh.json.gz` (338 KB: each output address's oldest
   confirmed transaction and those in the blocks asked about; the spends of the outputs and the
   spending transactions' relevant inputs). `change_eval` measures from that file, offline.
   The rule measured: an output's address is **fresh** when its whole confirmed history
   (mempool.space's `/txs/summary`, at most 5,000 transactions) holds nothing below T's block
   and nothing else in it, **used before** when it holds a transaction below T's block, else
   **unknown**; the signal votes when exactly one output is fresh and every other used before.
   On 2026-12-11, of 605 such transactions:
   - In the 36 where an output pays an input's address (a wallet that reuses its change
     address), it named the payee every time: the change is not fresh, the payee is. A vote
     against address reuse would also have turned 36 right High guesses into Low ones. So no
     vote where an output pays an input's address; with that, it votes in 166.
   - Where the other signals already guess, it agrees (High 59, Medium 69, Low 5) but once
     (Medium): it adds nothing there.
   - It adds a guess in 32 transactions with none. Co-spending (point 1's ground truth, now with
     the spends read: 32 transactions) checks 4 of them: **1 right, 3 wrong**. Where the
     others also guess it is 8 right, 0 wrong, which only repeats what they say.
   - Many transactions have two or more outputs fresh (135) or none provably fresh (209):
     modern wallets give the payee a fresh address too, so the signal is silent where help is
     needed, and the few votes it adds alone are not reliable.
   So the engine, TRACING.md §3.2's rules, the short-trace set and the references stay as they
   are, and no re-recording is spent on it. It can be looked at again with independent ground
   truth for the "alone" case (labelled wallet data, ADR-0035 B.6), using the same tool.
3. **Fiat-round amount is not adopted now.** With a daily price, a payment of a round dollar
   amount moves by several percent in a day, so the tolerance would have to be so wide that most
   amounts look round; wallets also convert at their own price. It is reconsidered only with
   prices at an hour or finer, read from a source whose terms allow keeping them in the app, and
   with a measured rate of round-looking amounts among known change outputs.

## Consequences
- No stored report changes with this record; the short-trace set and the references are untouched.
- No re-recording of the Bitcoin set and no extra requests per trace in the app (building
  fresh-address would have cost both: up to about six requests per two-output transaction).
- The fresh-address counts rest on 4 independently checked "alone" cases and one host's reading;
  they are a reason not to build, not an error rate (ADR-0035 B prints none below its minimum n).
- The measurement's ground truth is narrow (reuse and co-spending). Calibrating every weight
  against labelled data stays ADR-0035 B.6's separate decision.

## Alternatives considered
- **Read freshness only where a recording already holds a summary.** Deterministic, but the
  signal's result would depend on unrelated work (whether a busy check happened to read the
  address), which TRACING.md cannot state as a rule.
- **Embed a daily price table now for fiat-round.** Replays without new requests, but the signal
  would be close to noise at daily resolution (point 3).
