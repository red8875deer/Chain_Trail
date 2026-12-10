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
is still caught by a difference. No disagreement is open. (This paragraph first named graph
#12356 as D1's forward case and added it to the extra graphs; it is not one: it shows no
difference against the engine as it was before the D1 fix. See round 2.)

Round 2 (after review): the comparison now also covers
- the evidence texts TRACING.md gives exactly: §6's two allocation texts (funds at rest, every
  other lead) and rule 10's two "Credited without a transfer" texts, compared word for word;
- the statistics outside the exact rules (`swaps`, `unlisted_placed`, `addresses_checked`),
  which must be 0;
- the kind of a refusal where both refuse (interpretation 23);
- each account set (Ethereum, Tron) listing at least one recording, all of them compared;

and the corpus has fixed cases that make decisive what the generated graphs never did (each
with a mutation it catches): a payment's equal largest parts (rule 7), Poison's equal holdings
(§5.1), the second matching pass's amount (rule 5), an ending key's part of `over_allocated`
(rule 9), the funds-at-rest mixing point from the held inflow with the fewest hops (§6), a
hop-limit lead that drops to nothing and one whose first inflow leaves it (rule 6), products
past 128 bits (§5.1), and rule 1's seeds the generator never makes (a seed transaction without a
transfer of the asset to the seed address, one where the seed address also pays itself or only
pays itself, one carrying other assets too, a failed or unconfirmed seed, a share of 0 or above
the sum). Wide graphs (`generate_wide`: 18-decimal tokens with amounts past 2^64, a tenth as many
as the generated graphs) make the 256-bit products decisive in every run. The extra graphs are
now #24875 and #19362 (D1's forward cases), #41402 (an apportioning over weights that are all 0;
rule 8 with nothing held), #129685 and wide #863 (a hop-limit lead emptied into an ending lead,
from a generated graph) besides the five of round 1.

Round 2 result: the 80 listed recordings (40 Ethereum, 40 Tron) all agree; the default synthetic
run (5,529 graphs: 19 fixed cases, graphs 0..5000, wide graphs 0..500 and 10 extra graphs) has
5,134 the same, 394 refused by both (the same kind), none differ, and one the reference does not
run: the fixed case of D2 (OPEN). A run of 110,020 graphs (`CT_REF_CASES=100000`: 100,000
generated, 10,000 wide, the fixed and extra ones) has 102,644 the same, 7,375 refused by both,
none differ, and again only D2's case the reference does not run. Every rule in `RULES` is
reached, those in `GENERATED_RULES` also by a generated graph. Every mutation, the 9 new ones included, is caught by a difference.
Interpretation 6 turned out to be observable (a fixed case and a mutation now pin it; the engine
agrees with the reading taken).

Round 3 (after the D2 adjudication: engine fix 0449c9e, TRACING.md §4.5 rule 1 and §1's as-of
paragraph as they now read): the reference refuses a seed in no block as not confirmed also
without an as-of block, and checks rule 1's conditions in its new order (confirmed, then
succeeded); see D2's re-run. Two fixed cases were added (D2 as the data sources report it, and
a seed in a block after the as-of block), one rule (`seed.unconfirmed_without_as_of`) and the
refusal kinds (`refused.*`) went into `RULES`, and one mutation (D2's old reading). Result: the
80 listed recordings (40 Ethereum, 40 Tron) all agree; the default synthetic run (5,531 graphs:
21 fixed cases, graphs 0..5000, wide graphs 0..500 and 10 extra graphs) has 5,134 the same, 397
refused by both (the same kind), none differ and none the reference cannot run; a run of
110,022 graphs (`CT_REF_CASES=100000`) has 102,644 the same, 7,378 refused by both, none differ,
none the reference cannot run. Every rule in `RULES` is reached, those in `GENERATED_RULES`
also by a generated graph. Every mutation (18) is caught by a difference. No disagreement is
open.

After round 3: D3 (OPEN then; resolved in round 4) was raised from the engine side, not by a
difference: on the fixed case of interpretation 6 the reference and the engine agreed on a
reading that states something false, and TRACING.md §4.5 rule 6 now takes the other one (engine
fix 29d678f). Until the reference follows it, that fixed case differs and the mutation that took
the new reading is not caught.

Round 4 (after D3: engine fix 29d678f, TRACING.md §4.5 rules 6 and 8 as they now read): the
reference's hop-limit lead takes, when it is made and at every update, the route of the inflow
with the fewest hops among those it then holds (rule 6; see D3's re-run). The mutation that took
this reading is now the reference itself and is replaced by the old reading ("the hop-limit lead
keeps the route it was made with (D3)"); rule 8's new sentence (the funds-at-rest lead keeps its
route) states the reading the reference already took, now made decisive by a fixed case with its
rule (`rest.route_kept`) and a mutation ("the funds-at-rest lead's route recomputed at each
step"). `hop.lead_route_kept` is now `hop.lead_route_retaken`. Result: the 80 listed recordings
(40 Ethereum, 40 Tron) all agree; the default synthetic run (5,532 graphs: 22 fixed cases,
graphs 0..5000, wide graphs 0..500 and 10 extra graphs) has 5,135 the same, 397 refused by both
(the same kind), none differ and none the reference cannot run; a run of 110,023 graphs
(`CT_REF_CASES=100000`) has 102,645 the same, 7,378 refused by both, none differ, none the
reference cannot run. Every rule in `RULES` is reached, those in `GENERATED_RULES` also by a
generated graph (`hop.lead_route_retaken` only by D3's fixed case, also in the large run;
`rest.route_kept` by its fixed case and generated graphs: 4 times in the default run, 18 in the
large one). Every mutation (19) is caught by a difference: the old reading of rule 6 on D3's
fixed case, the recomputed funds-at-rest route on 3 cases of the default run (its fixed case
among them); in the large run too (the old reading of rule 6 on 1 case, the recomputed
funds-at-rest route on 11). No disagreement is open.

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
backward, all rules); in a run of 30,000 graphs two forward graphs too: #24875 (Ethereum native,
Poison) and #19362 (Tron native, FIFO). (Round 1 named #12356 here; it does not show D1.) Both
are extra graphs of every run, and the mutation "a recomputed ended lead keeps its time" (the
engine's reading before the fix) differs on them, on the fixed case and on the backward graphs.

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

## D2: an unconfirmed seed without an as-of block (RESOLVED)

**Smallest case** (fixed case "D2: an unconfirmed seed without an as-of block", `generator.rs`
`refused_case(Refused::Unconfirmed)`; Ethereum token, 6 decimals, forward, pro rata, `max-hops`
3, no as-of block): the seed transaction, F pays S 100, is in no block; S pays Z 60 in block 101.

**TRACING.md**, §4.5 rule 1:
> The seed transaction must have succeeded; as of a block, it must be confirmed at or below that
> block. […] Each other one is traced on its own: […] with the lookup's position, time = the
> seed block's time, […]

**Reference:** rule 1 asks for a confirmed seed only as of a block, but every seed transfer takes
the lookup's position and "the seed block's time", which a transaction in no block does not
have, and nothing says what replaces them: the trace is outside the rules as written, and the
reference refuses to guess (`Refusal::OutOfScope`, so the synthetic test reports the case as one
the reference does not run). With an as-of block the same seed is refused by rule 1, and both
refuse it (fixed case "rule 1 refuses: UnconfirmedAsOf").

**Engine:** traces it: S's funds at rest (40) have no time (`first_time` none), Z's (60) the
time of block 101. (The testing provider still lists the seed's transfer in S's history with the
builder's block height; a real source would not list an unconfirmed transfer in a history, so
this shows that the engine accepts the seed, not what it would report on real data.)

**Status:** RESOLVED (engine bug, fixed in 0449c9e; see the adjudication below). Was OPEN:
TRACING.md should say either that a seed must be confirmed also without an
as-of block (rule 1 refuses it), or how an unconfirmed seed's transfers are positioned and
timed and what a lead reached through them shows as its time.

Adjudication (follow-up round 1): ENGINE BUG. Rule 1 gives every seed transfer the lookup's
position and the seed block's time, so it presupposes a seed in a block, and an account trace
has no rule for funds reached through a transaction not in the chain (Bitcoin's "unconfirmed"
rules, §2 and §6, have no account counterpart). Tracing such a seed presents a guess as a fact:
on this case the engine showed Z's 60 as a fact at full confidence, although S paid Z in block
101 and the seed, in no block, had moved nothing (it can still be replaced or dropped), and
S's 40 as a fact with no time. Refusing, as the reference did, is right, and it is now the
rule: a seed transaction must be confirmed also without an as-of block. On real data
nothing changes in what is traced: the data sources report a transaction not mined yet as
not succeeded with nothing moved, so it was already refused, but as "failed"; the engine now
checks confirmation first, so such a seed is refused as not confirmed. Fixed in commit
0449c9e, with a test in `crates/ct-trace/tests/reference_account_findings.rs` (fails before
the fix: the trace runs and gives the two facts above). TRACING.md: §4.5 rule 1 now says the
seed transaction must be confirmed (in a block; as of a block, at or below it) and must have
succeeded, and that a transaction in no block is refused also without an as-of block; §1's
as-of paragraph points to it. No short-trace recording's report changed (every recording
replays to its stored report). The reference still marks this case as outside the rules, so
the synthetic comparison keeps listing it as a graph the reference could not run until the
reference follows the new rule 1 (refusing the seed as not confirmed; interpretation 23's list
of conditions then reads "not confirmed, or as of a block not confirmed at or below it");
the engine already refuses it as the caller's input.

Re-run (round 3, after the adjudication): the reference now follows rule 1 as it reads: a seed
transaction in no block is refused as not confirmed, with or without an as-of block
(`SeedRefusal::Unconfirmed`; no longer `OutOfScope`), and the conditions are checked in rule
1's new order, confirmed (in a block; as of a block, at or below it) before succeeded. D2's
fixed case is now one both refuse, the engine as the caller's input. A second fixed case gives
D2 in the form the data sources report a transaction not mined yet (in no block, not succeeded,
nothing moved; both refuse), and a third a seed in a block after the as-of block (both refuse;
generated graphs reached it before, no fixed case did). The decisive choice, an unconfirmed
seed without an as-of block, is `seed.unconfirmed_without_as_of` in `RULES`, and each refusal
kind where both refuse (`refused.*`, interpretation 23) is now in `RULES` too, so the tally
asserts them. The mutation "an unconfirmed seed traced without an as-of block (D2)" (rule 1
as it read before: confirmation asked only as of a block, the seed traced from a stand-in
block) is caught by a difference on D2's fixed case: the engine refuses, the mutated
reference traces it.

## D3: a hop-limit lead's route once the inflow that gave it leaves the hop limit (RESOLVED)

**Smallest case** (fixed case "rule 6, a hop-limit lead takes the route of an inflow it still
holds", named "… keeps its route when its first inflow leaves it" until the re-run below;
`generator.rs` `hop_lead_dropped_case(true)`; Ethereum token, 6 decimals, forward,
FIFO, `max-hops` 4, `max-addresses` 8, history limit 20, no minimum): F pays S 1,800 (the seed;
the seed address is S); then, each in a block of its own (blocks 101 to 108), S pays A 800, W
400 and K 500; A pays B 800; W pays X 400; B pays X 800; X pays K 700, then 100.

Traced first through A and B (W's payment to X not traced yet), X's two payments carry 300 and
100 to K at the hop limit (4 hops): K's hop-limit lead is made with the 700 payment's route (of
equal hops the first in key order). Once W's payment is traced (2 hops), X's 700 payment also
carries W's 400 and reaches K again by a route of 3 hops: the same transfer, so it joins the
first sighting, takes the shorter route, leaves the hop limit and is followed (K's funds at
rest). The lead then holds only the 100 payment.

**TRACING.md**, §4.5 rule 6, as it read:
> It is made at the first work step at the key that finds any (rule 4 step 3 or 5), after that
> step's funds-at-rest lead: its route is that of the one with the fewest hops among them (of
> equal ones the first in key order); its mixing point is the first one's among them that has
> one (later ones: §6).

**Reference** (interpretation 6, the route fixed when the lead is made): lead "Not followed:
hop limit reached" at K, 100, with the 700 payment's transaction, path [seed, S→A, A→B, B→X,
X→K 700] and time (block 107). The engine agreed until 29d678f.

**Engine** (since 29d678f): the same lead with the 100 payment's transaction, path [seed, S→A,
A→B, B→X, X→K 100] and time (block 108); hop count (4), other side (X), amount, seed
equivalent, `certain` and mixing point unchanged.

**Status:** RESOLVED (engine changed first, in 29d678f; the reference follows rule 6 as it now
reads, see the re-run below). Was OPEN: the old reading had the report say that funds stopped
at the hop limit via a transfer whose funds were in fact followed; a lead must not name a route
none of its funds took. TRACING.md §4.5 rule 6 now says:
> When it is made and at every update, its route (hop count, path, transaction, other side and
> time) is that of the one with the fewest hops among the inflows it holds then (of equal ones
> the first in key order), so that it never names a transfer whose funds were followed: when
> that inflow leaves the hop limit, the lead takes the route of one it still holds, and a lead
> that holds none keeps the route it had. Its mixing point is the first one's among them that
> has one; it keeps the first mixing point it gets, also when the inflow that gave it leaves the
> lead (the amount stays an allocation; later ones: §6).

The time is the route's (Terms: a lead that takes a route takes all five); rule 9's earliest
time is only for an ended key's lead, into which the hop-limit lead is emptied when the key
ends. Rule 8 (funds at rest) is unchanged: its route is still the one it was made with, and it
now says why:
> Its route is kept even when a later step leaves nothing held of the inflow it came from,
> because that inflow's traced funds did reach the address and stay in what every replay there
> pools (an inflow below the hop limit never leaves it), and which inflow's funds are the ones
> still held is only the rule's choice, never a fact (the lower bound, §5.1, pools them too),
> whereas a hop-limit lead holds exactly the transfers that were not followed (rule 6).

Seen with the engine changed: the default synthetic run (5,531 graphs) and a run of 110,022
(`CT_REF_CASES=100000`) differ only on this fixed case, in `leads[].tx_hash`, `leads[].path`
and `leads[].first_time`; the 80 listed recordings all agree (no short-trace report changed).
The mutation "the hop-limit lead's route recomputed at each update" took rule 6's new reading:
it shows no difference on that case (and is caught on none). Test:
`a_hop_limit_lead_takes_the_route_of_an_inflow_it_still_holds` in
`crates/ct-trace/tests/reference_account_findings.rs` (fails before the change: the lead names
the 700 payment's transaction).

Re-run (round 4, after D3): the reference follows rule 6 as it now reads. When the hop-limit
lead is made and at every update, its route (hop count, path, transaction, other side and time)
is that of the inflow with the fewest hops among those it holds then (of equal ones the first in
key order); holding none, it keeps the route it had; its mixing point is the first it gets, kept
(unchanged). On D3's case the reference now gives the engine's lead: K, 100, the 100 payment's
transaction, path [seed, S→A, A→B, B→X, X→K 100] and time (block 108). The mutation that took
this reading before is now the reference itself; its place is taken by the old reading, "the
hop-limit lead keeps the route it was made with (D3)", caught by a difference on D3's fixed case
(`leads[].tx_hash`, `leads[].path`, `leads[].first_time`). The coverage rule
`hop.lead_route_kept` is now `hop.lead_route_retaken` (an update at which the lead's route is no
longer that of its fewest-hops inflow, all five compared). Rule 8's new sentence states the
reading the reference already took (the funds-at-rest lead keeps its route); no fixed case or
mutation pinned it, so a fixed case now makes it decisive: "rule 8, funds at rest keep their
route when the inflow it came from is spent" (`rest_route_case`; Ethereum token, 6 decimals,
forward, pro rata, `max-hops` 5): F pays S 3 (the seed); then, each in a block of its own, S
pays K 2 and A 1, A pays K 1, D (not traced) pays K 1, and K pays Z 2. K's first step (A's
payment not traced yet) splits the 2 over S's 2 and other funds 2 (1 each): S's inflow holds 1
and the funds-at-rest lead takes its route (1 hop, via S). K's second step splits the 2 over S's
2, A's 1 and D's 1: the parts rounded down are 1, 0 and 0 and the remainder goes to the largest
weight, S's, which is then all spent; only A's inflow is held. The reference and the engine both
keep S's route; the mutation "the funds-at-rest lead's route recomputed at each step" (the route
rule 8 gives a new lead, taken again at every step) gives A's (2 hops, via A, its transaction,
path and time) and is caught by a difference on that case. Its rule is `rest.route_kept` in
`RULES` (an update that leaves something held at which the route a new lead would take differs
from the lead's, all five compared). Results: see round 4 at the top.

## Interpretations

Places where the text admits more than one reading. Unless marked, the comparison shows the
engine agrees with the reading taken (no difference over the recordings and the synthetic
graphs, which reach every rule listed in `RULES` in `reference_account.rs`). Marked
*unobservable*: no output can differ between the readings, so the comparison cannot tell which
one the engine took. Marked *never reached*: no recording or synthetic graph has the case.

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
6. **The forward hop-limit lead's route** (rule 6): no longer a reading; rule 6 now states it
   (D3): when the lead is made and at every update, its route (hop count, path, transaction,
   other side and time) is that of the inflow with the fewest hops among those it holds then
   (of equal ones the first in key order), so that it never names a transfer whose funds were
   followed; a lead that holds none keeps the route it had (*unobservable*: it holds nothing,
   so it is dropped at the end unless a later inflow at the limit gives it a route again); its
   mixing point is the first it gets, kept also when the inflow that gave it leaves the lead.
   Until D3 the reference read rule 6's old text ("It is made at the first work step … its
   route is that of the one with the fewest hops among them") as fixing the route when the lead
   is made, and the engine agreed; the fixed case "rule 6, a hop-limit lead takes the route of
   an inflow it still holds" (`hop_lead_dropped_case(true)`) showed that this names the
   transaction, path and time of a payment whose funds were followed. The mutation "the
   hop-limit lead keeps the route it was made with (D3)" (the old reading) differs on that case
   (transaction, path and time).
7. **Data-error text** (rule 4 step 4, "Not followed: data error (…)"): the text in the brackets
   is the provider error's own message; a busy seed address uses the documented message.
8. **Fees in a history** (rule 2, "for the native coin, every fee it paid"): a fee counts only
   when the address is the transaction's payer, and token histories have no fees.
9. **`certain` of an ending lead** (rule 9, "the sum of the `certain` parts less the same
   amounts"): "the same amounts" are the amounts (not equivalents) sent on or traced back plus
   the amount at rest, each in base units, before the cut to the lead's amount.
10. **"Paid from more than one source"** (§6, a source part's mixing point): counts sources whose
    part of the outflow under the rule is above 0; the credit part is not a source.
    *Unobservable:* backward, every incoming transfer is a source, so the credit part is above 0
    exactly when the outflow needed a credit, and then, if any source paid it, the outflow is
    mixed under every rule (§5.1: traced funds and a credit both held; LIBR: the balance raised
    above what is traced): its transaction is the mixing point whichever way the credit is
    counted.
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
    updated (possibly to nothing) and dropped at the end only if both are 0 (rule 12). Its
    route is the one it was made with, also when a later step leaves nothing held of the inflow
    it came from: rule 8 now says so (D3). Fixed case "rule 8, funds at rest keep their route
    when the inflow it came from is spent"; the mutation "the funds-at-rest lead's route
    recomputed at each step" differs on it.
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
    documented, so the reference refuses such a trace instead of guessing the lead's title.
    *Never reached:* no recording or synthetic graph has one (the testing provider never repeats
    a cursor), so the comparison says nothing about it.
23. **The kind of a refusal** (rule 1): TRACING.md gives the conditions under which a seed is
    refused (not confirmed: in no block, with or without an as-of block (D2), or as of a block
    in a later one; a failed transaction; no seed transfer; a share of 0 or above the sum; and,
    interpretation 1, a minimum above the traced amount), not the refusals' texts. Where both
    refuse, the comparison requires the engine to refuse the caller's input
    (`ProviderError::InvalidInput`, the error `ct-providers` documents for "the caller passed
    something malformed"), not to fail for another reason (a source's error, a lookup that
    found nothing); which condition its text names is not compared. The reference checks the
    conditions in rule 1's order (confirmed, then succeeded, then the rest). *Unobservable:*
    that order (a seed both unconfirmed and failed is refused as the caller's input either
    way). Each condition is reached, by the fixed cases or generated graphs (`refused.*` in
    `RULES`).
24. **Evidence compared exactly**: where §6 or rule 10 gives an inference's evidence, the
    evidence is that one text and nothing else, *m* the mixing point's transaction hash as the
    report writes it and *rule* the rule's name as in `allocation.<rule>` (`pro-rata`, `fifo`,
    `lifo`, `libr`, `poison`). A busy wallet's evidence is not given, so it is not compared.
