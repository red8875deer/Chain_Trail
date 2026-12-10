# Account reference: disagreements with the engine

The reference (`reference.rs`) was written from `docs/TRACING.md` §4.5, §5.1 and §6 without the
engine's code (ADR-0035 A.8). `cargo test -p ct-verify --test reference_account` compares it with
the engine on every Ethereum and Tron recording of the short-trace set and on deterministic
synthetic graphs (`generator.rs`). This file lists where the two differ (D1, D2, …) and, below,
the places where TRACING.md can be read more than one way and which reading the reference took.

Round 1 result: the 80 listed recordings (Ethereum and Tron) all agree; of the synthetic graphs
(default run: 2 fixed cases, graphs 0..5000 and 5 extra graphs), 28 differ, every one in
`leads[].first_time` and every one the case of D1. Raising `CT_REF_CASES` to 30,000 shows no
other kind of difference; with the reference switched to the engine's reading of D1, none differ.

Re-run after the round 1 adjudication (engine fix 0da8d55, TRACING.md §4.5 rule 9 and Terms as
they now read; the reference needed no change, it already took the reading the adjudication
upheld): the 80 listed recordings all agree; the default synthetic run (5,007 graphs: 4,651 the
same, 356 refused by both) and a run of 100,002 graphs (`CT_REF_CASES=100000`: 93,293 the same,
6,709 refused by both) show no difference, and every rule in `RULES` is reached. Every mutation
is still caught by a difference. No disagreement is open. Graph #12356 (D1's forward case) is
now one of the extra graphs of every run, so the default run has 5,008 graphs.

## D1: the time of an ended key's lead when traced funds reach it later (RESOLVED)

**Smallest case** (fixed case "fixed D1", `generator.rs` `d1_case`; Ethereum token, 6
decimals, backward, pro rata, `max-hops` 2, `max-addresses` 8, history limit 20, no minimum):
- block 100 (time 1,600,001,200): A pays C 50;
- block 101 (time 1,600,001,212), the seed transaction: A pays B 100 and C pays B 40; the seed
  address is B.
- A's history cannot be read (the provider fails for A).

Both seed transfers are traced back: a traced outflow of A (100, block 101) and one of C (40,
block 101). A is worked first (pending 100) and ends "Not followed: data error (…)" at its
first step, with the time of block 101. C is worked next: its history has A→C 50 at block 100,
the only source of C→B 40, so a traced outflow of A of 40 at block 100 is made. A is worked
again: it has ended, so its lead is recomputed (rule 9) and now holds 140.

Also seen in synthetic graphs #470, #591, #678, #734, #860 and 22 more of the default run (all
backward, all rules; in a run of 30,000 graphs one forward Poison graph too, #12356).

**TRACING.md**, §4.5 rule 9 ("Ending a key"):
> Its route is that of the one with the fewest hops (of equal ones the first in key order
> forward, in target order backward), but its time is the earliest of them all; its mixing
> point is the first one's that has one. […] Traced funds that reach it later are added on its
> next step: the lead is recomputed the same way (route unchanged; mixing point §6).

§4.5 Terms:
> Its **route** is its hop count, path, transaction, other side and time; a lead that takes
> one's route takes all five.

**Reference:** "recomputed the same way" recomputes everything rule 9 computes, including "its
time is the earliest of them all", which rule 9 sets apart from the route; "route unchanged"
keeps hop count, path, transaction and other side. Lead 0 (A's data-error lead, 140) has
`first_time` 1,600,001,200 (block 100, the time of the traced outflow that reached A later).

**Engine:** `first_time` 1,600,001,212 (block 101): the time the lead had when the key ended is
kept, as if "route unchanged" (Terms: the route includes the time) also kept the time.

**Status:** RESOLVED (engine bug, fixed in 0da8d55; see the adjudication below). Was OPEN:
TRACING.md said both things; it should say which one holds. If the engine is
right, rule 9 could read "(route and time unchanged; mixing point §6)"; if the reference is
right, "(route unchanged, time the earliest of them all; mixing point §6)".

Adjudication (round 1): ENGINE BUG. Rule 9 states the ended key's lead's time apart from its
route ("but its time is the earliest of them all"), and "recomputed the same way" recomputes
that too; keeping the time the lead had when the key ended contradicts it with no reason: the
lead then says its funds were first seen later than some of the funds it holds (A's lead shows
block 101 while 40 of its 140 left A in block 100), and which time it shows depends only on
the order of work. Bitcoin leads already keep the earliest time of merged parts (§2, *Time*).
The reference's reading is right. Fixed in commit 0da8d55: the recomputed lead's time is again
the earliest of every traced amount that reached the key; hop count, path, transaction and
other side stay. Test: `an_ended_leads_time_is_the_earliest_also_after_later_funds_reach_it`
in `crates/ct-trace/tests/reference_account_findings.rs` (fails before the fix: time of block
101 instead of block 100). TRACING.md §4.5: rule 9's last sentence now says the hop count,
path, transaction and other side stay unchanged but the time is again the earliest of all the
traced amounts that reached the key, the later ones included; Terms ("route") notes that an
ended key's lead sets its time apart. No short-trace recording's report changed; the default
synthetic run (5,007 graphs) and a run of 30,000 now show no difference.

## Interpretations

Places where the text admits more than one reading. Unless marked, the comparison shows the
engine agrees with the reading taken (no difference over the recordings and the synthetic
graphs, which reach every rule listed in `RULES` in `reference_account.rs`).

1. **A minimum above the traced amount** (§4.5 rule 1, "the one given (at most the traced
   amount, raised to 1 if 0)"): read as a condition, like the share's "more than 0 and at most
   the sum": the trace is refused rather than the minimum lowered. A minimum of 0 becomes 1.
   The engine refuses too.
2. **Which traced inflows are "held"** (rule 8 "the held traced inflow with the fewest hops",
   §6 "the first held traced inflow"): those whose end holding in the replay is above 0 (amount,
   not equivalent).
3. **Route order, forward** (Terms, "placed right after the last of the address's own
   movements (in history order) that belongs to a transaction on its path other than the one it
   arrived by"): only movements of the history are anchors (an added, unmatched traced inflow
   is not); the traced part goes right after the anchor movement, and if that movement is
   itself a transfer split into a traced part and the rest, after both; parts moved after the
   same movement keep their replay order. **Backward**: the moved incoming transfers keep their
   history order among themselves and their source numbering (sources are still numbered in
   history order, §5.1); only the event order of that outflow's own replay changes.
4. **Poison, "once either has happened"** (§5.1): an absorption happens only when funds above 0
   change hands (a traced inflow arriving while other funds held are 0 absorbs nothing).
5. **`budget_exhausted` and keys that had already ended** (rule 3, "a key taken after the last
   of them ends … without a step (one that had already ended keeps its lead, recomputed). …
   Either sets `budget_exhausted`"): a key that had already ended before the step budget ran out
   only has its lead recomputed; that alone does not set `budget_exhausted`.
6. **The forward hop-limit lead's route** (rule 6, "It is made at the first work step … its
   route is that of the one with the fewest hops among them"): fixed when the lead is made;
   later steps update only its sums and (per §6) its mixing point.
7. **Data-error text** (rule 4 step 4, "Not followed: data error (…)"): the text in the brackets
   is the provider error's own message; a busy seed address uses the documented message.
8. **Fees in a history** (rule 2, "for the native coin, every fee it paid"): a fee counts only
   when the address is the transaction's payer, and token histories have no fees.
9. **`certain` of an ending lead** (rule 9, "the sum of the `certain` parts less the same
   amounts"): "the same amounts" are the amounts (not equivalents) sent on or traced back plus
   the amount at rest, each in base units, before the cut to the lead's amount.
10. **"Paid from more than one source"** (§6, a source part's mixing point): counts sources whose
    part of the outflow under the rule is above 0; the credit part is not a source.
11. **A flow's time** (rule 7 "the transfer's transaction, time and amount"; rule 10 "the
    source's transaction and time"): the time of the block of that transfer.
12. **A backward small branch's hop**: the source part's hop (the traced outflow's hop + 1), as
    a flow made from it would have.
13. **"Credited without a transfer" leads** (rule 10): they carry the traced outflow's mixing
    point (possibly none) and are never facts, even with no mixing point (§6 "an inference …
    with `certain` 0"; rule 12 only turns funds at rest and not-followed leads into facts).
14. **Recomputing an ended key's lead**: its time is again the earliest of every traced amount
    that reached the key, the later ones included; hop count, path, transaction and other side
    stay. This was D1; TRACING.md §4.5 rule 9 and Terms now say so, and the engine agrees since
    0da8d55.
15. **The zero address on Tron** (rule 4 step 2): `T9yD14Nj9j7xAB4dbGeiX9h8unkKHxuWwb`, the Base58Check
    form of 20 zero bytes, compared as text; on Ethereum `0x000…000` compared without case.
16. **Pending when a traced inflow joins another** (rule 3, "Every time traced funds reach it …
    their seed equivalent, at least 1, is added"): also when the inflow joins one the key
    already has (Terms, "Reaching a key again").
17. **The funds-at-rest lead** (rule 8, "made at the first step that leaves something held"):
    not made at a step that leaves an amount of 0 and an equivalent of 0; once made it is
    updated (possibly to nothing) and dropped at the end only if both are 0 (rule 12).
18. **A traced outflow skipped backward** (rule 10, "Both 0: skip"): nothing is recorded as
    traced back for it and no lead or shortfall is made.
19. **A seed share without a mixing point** (rule 1, "`certain` = its share (0 when continuing
    funds already mixed, whose mixing point it then carries)"): a share of a larger seed
    (`seed_share`) without `mixed_in` keeps `certain` = its share and no mixing point.
20. **Where an unmatched traced inflow goes** (rule 5, "at its own position, sorted in as an
    incoming transfer of its own transaction after the movements that order the same"): its
    own position is the one it was first reached with (a seed transfer's from the lookup, any
    other's from the history that made it), ordered by the history order of the chain (§4.5
    rule 2).
21. **Limits of 0** (`max-hops` 0, `max-addresses` 0, history limit 0): traced by the rules as
    written, not refused: with `max-hops` 0 every seed transfer is at the hop limit; with
    `max-addresses` 0 the step budget is 0 × 8, so the first key taken (the zero address
    included) ends "budget used up" before anything else; with history limit 0 any address
    with a movement is busy.
22. **A page cursor given twice** (rule 2, "is a data error"): the error's text is not
    documented, so the reference refuses such a trace instead of guessing the lead's title. No
    recording or synthetic graph has one.
