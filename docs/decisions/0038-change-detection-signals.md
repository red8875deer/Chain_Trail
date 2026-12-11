# 0038: New change-detection signals: measured first, fresh-address with a new set version

**Status:** Proposed (2026-12-11)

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
2. **Fresh address next, with a new version of the Bitcoin short-trace set, after the 0.4.0
   release.** The rule, to be written into TRACING.md §3.2 with the change:
   - For a transaction T confirmed at height h with two or three spendable outputs (a batch's
     outputs would cost a request each and rarely all be provable), an output's address is
     **fresh** when its summary shows it received exactly one output ever and T pays it once, or
     when its confirmed history, read newest first, ends with no transaction below h; it is
     **used before** when that history holds a transaction below h. At most
     `FRESH_MAX_PAGES` = 2 pages (50 transactions) are read; past them, or when its only other
     transactions are in block h (the order inside a block is not read), it is **unknown**.
   - The signal votes when exactly one output is fresh and every other is used before; an
     unknown output means no vote. The initial weight is 0.70 (as script type: alone it gives
     Medium), to be set from the measured counts before adoption.
   - Reads go through `BitcoinProvider::address_summary` and `address_txs`, cached as today; the
     recording keeps them (the `Recording` gets the history pages), the verifier checks them like
     other address facts, and the blind reference implements the rule from TRACING.md.
   - The sampler's seeds do not move (its classifier does not use `ct-heuristics`), so the new
     version keeps the same seeds; every trace is recorded again and admitted by ADR-0035 A.5.
   - Expected yield is uncertain: modern wallets give payees fresh addresses too, so both outputs
     are often fresh and the signal stays silent. That is why it is measured on the re-recorded
     set before its weight is fixed, and dropped if it adds no correct Medium guesses.
3. **Fiat-round amount is not adopted now.** With a daily price, a payment of a round dollar
   amount moves by several percent in a day, so the tolerance would have to be so wide that most
   amounts look round; wallets also convert at their own price. It is reconsidered only with
   prices at an hour or finer, read from a source whose terms allow keeping them in the app, and
   with a measured rate of round-looking amounts among known change outputs.

## Consequences
- No stored report changes with this record; the short-trace set and the references are untouched.
- Point 2 costs a full live recording of the Bitcoin set (several hours at the gate's pace on
  blockstream.info and mempool.space) plus more requests per trace in the app (up to about six per
  two-output transaction where change is decided; the summaries are the same requests the busy
  check makes, so many are cached). It runs only outside a gate run (working preferences: never two
  clients of one host at once).
- The measurement's ground truth is narrow (reuse and co-spending). Calibrating every weight
  against labelled data stays ADR-0035 B.6's separate decision.

## Alternatives considered
- **Read freshness only where a recording already holds a summary.** Deterministic, but the
  signal's result would depend on unrelated work (whether a busy check happened to read the
  address), which TRACING.md cannot state as a rule.
- **Embed a daily price table now for fiat-round.** Replays without new requests, but the signal
  would be close to noise at daily resolution (point 3).
