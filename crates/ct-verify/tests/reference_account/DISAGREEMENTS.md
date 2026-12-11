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

Round 5: address checks and swaps (TRACING.md §4.5 rules 13 to 18 with the amended Terms and rules
3, 4, 7, 9, 10 and 12, §5.1's saturating sums, §6's swap mixing). The reference now reads each
address's facts once within the check budget (rule 13), ends keys at failed reads, contracts that
are not wallets and busy addresses (rule 14), checks deposit collectors (rule 15), follows swaps
forward and backward with their notes and marker (rules 16 and 17), and keys per (address, asset).
Labels, bridges, rollup or unlisted ether, user-stopped traces and safe-proxy code hashes stay
refused. `compare.rs` now also compares swaps, addresses checked, the flows' swap marker and fixed
notes; `generator.rs` adds checked graphs (swaps, wraps, deposits with their boundaries, safes,
busy addresses, contracts, fans, dust, ping-pong, renamed assets) and 15 fixed cases; 20 mutations
were added (39 in all). Result: the 80 listed recordings agree; the default synthetic run (7,212
graphs) has 6,772 the same, 397 refused by both, 43 differ (42 D4, 1 D5), none the reference cannot
run; a run of 43,038 graphs (`CT_REF_CASES=30000`) has 40,503 the same, 2,274 refused by both, 261
differ (260 D4, 1 D5), none the reference cannot run. With D4's other reading put in the reference
for a trial only (not kept), the same large run has 40,763 the same and 1 differ (D5): D4 is the only
cause of those 260. Every rule in `RULES` is reached. Every mutation is caught except "parts not
cut after a stopped total" (§5.1), whose only case makes the engine panic (D5). Open: D4, D5.

Round 5 adjudication: D4 resolved by a TRACING.md amendment (8a8fb9a, §4.5 Terms "key": the
engine's reading, one token keeps one name along a route), which the reference now follows; D5
resolved by an engine fix (3eec2fb, saturating totals), the reference unchanged. The same commit
8a8fb9a answers round 5's gaps: rules 7 and 10 step 5 (asset of flows and small branches), rule
13 (failed reads at each moment), rule 14 step 2 (the four Safe proxy code hashes: the reference
no longer refuses code hashes, and the generated graphs now carry them), rule 15 step 5 (the gas
funding page is no history read), rule 17 (an address without facts is never a swap key) and
§5.1 (every sum saturates; the reference's few remaining unsaturated sums now saturate too). One
mutation added ("a Safe proxy's code hash ignored", 40 in all). Result: the 80 listed recordings
agree; the default run (7,212 graphs) has 6,815 the same, 397 refused by both, none differ, none
the reference cannot run; the run of 43,038 graphs (`CT_REF_CASES=30000`) has 40,764 the same,
2,274 refused by both, none differ, none the reference cannot run. Every rule in `RULES` is
reached and every mutation is caught (the stopped-total cut on D5's case). No disagreement is open.

Round 6: labels and bridges (TRACING.md e99a6bd and c560b63: §4.5 rules 19 to 25 and the
amended rules 4, 9, 10, 13 to 17, §5.1). The reference now reads the recorded label answers
(rule 19), ends keys at labels that stop, keeps the exempt seed address's start label, follows
addresses through their labels (rule 20), lets labels decide the deposit check's collector and
which payments are tested for a swap and name swaps (rule 21), lists the labels seen (rule 22),
and gives forward bridge leads their exits with rule 24's outcome, pairing by amount (24a),
Wormhole's named records (24b), ether paid for WETH records (24c), ether into Wormhole's token
bridge (24d) and the bridge's passing on (24e); rule 25 gives no arrival in the trace's report
(interpretation 41). The rollups and unlisted ether (rules 26 to 29) are not implemented and
stay refused. `compare.rs` now also compares the labels seen, attribution claims (source,
confidence, date, url) and every exit (outcome, record, wrap, arrival). Labels are on in about
half of the checked graphs (labels of every category and confidence, empty entities, sanctioned
persons' notes); bridge graphs (`generate_bridge`, one per five generated graphs) cover every
record family the rules name, with fees, identical and differing records, aliases, records
without a depositor, WETH pairing and Wormhole's split; two fixed cases were added (a labelled
deposit address below rule 15's confidence; a flow joining an exit); 18 mutations were added
(56 in all). Result: the 80 listed recordings agree; the default run (8,214 graphs) has 7,817
the same, 397 refused by both, none differ, none the reference cannot run; the run of 49,040
graphs (`CT_REF_CASES=30000`) has 46,766 the same, 2,274 refused by both, none differ, none the
reference cannot run. Every rule in `RULES` is reached and every mutation is caught. No
disagreement was found (no D6); interpretations 39 to 48 record the readings taken.

Round 7: the rollups and unlisted ether (TRACING.md c560b63: §4.5 rules 26 to 29). The reference
now traces Arbitrum One, OP Mainnet and Base as Ethereum, ends a backward native key at OP
Mainnet's or Base's zero address "Brought from Ethereum" (rule 26), reads the pieces of unlisted
ether from native history pages, finds traced inflows missing from the history, leaves a
contract's (or a failed read's) pieces unplaced and ends the key at the first piece they do not
explain (rule 27), places the rest by the recorded balances with the markers, the split at the
middle marker and the 200-read budget per address (rule 28), and uses the other pieces in both
replays: forward as other funds after their last block's movements with a missing, unmatched
inflow's rest after it; backward as sources numbered after the listed ones, leads "Not followed:
…, so who paid it is unknown" joined per title, or below-threshold (rule 29), with the
recording's source name in the texts. `generator.rs` adds rollup graphs (`generate_rollup`, one
per four generated graphs: OP Stack deposits from the zero address, ether from contracts that no
history lists, swaps paid back in ether, payments and contract ether in one block, ether leaving
without a listed transfer, a contract key, two payments in one transaction, as-of cuts, small
hop limits, forward and backward under every rule) and 11 fixed cases (the budget at exactly 200
reads and one past it, a missing swap return at the hop limit and below it, a Safe's piece
explained by a swap's return, backward sources under pro rata's remainder, FIFO and the minimum,
one piece's parts joined with the fewer hops, and rollup graphs #6367 and #7640, whose leads
join); 12 mutations were added (68 in all). One reference error was found and fixed from the
text before any comparison was kept: the runs a split makes carry the piece *p* just computed,
not the piece being placed (rule 28: "(*a*, *m* − 1, *p*) …"); the fixed case past 200 reads
showed it, and the mutation "a too-many failure names the listed piece" now pins it. Result: the
80 listed recordings agree; the default run (9,475 graphs) has 8,948 the same, 527 refused by
both, none differ, none the reference cannot run; the run of 56,551 graphs (`CT_REF_CASES=30000`)
has 53,615 the same, 2,936 refused by both, none differ, none the reference cannot run. Every
rule in `RULES` is reached and every mutation is caught. No disagreement was found (no D6);
interpretations 49 to 57 record the readings taken.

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

## D4: the asset of a key first reached from a history, once a lookup named that token otherwise (RESOLVED)

**Smallest case** (fixed case "Terms, an asset named otherwise in lookups (D4)";
`generator.rs` `renamed_swap_case`; Ethereum, forward, pro rata, address checks on, `max-hops` 4,
`max-addresses` 8, history limit 50, minimum 1): every transaction lookup names the token at
`0x…beef` "OTHER" with 6 decimals, every history names it "OTH" with 18 (the same contract:
Terms, "same asset"). F pays S 100 TOK (the seed); S pays the DEX contract (verified name "Pair")
100 TOK and the DEX pays S 1,000 of the token in the same transaction (a swap, rule 16); then S
pays B 600 of the token.

S's key in the token is reached by the swap's received transfer, numbered by the lookup: it takes
the lookup's asset, OTHER/6 (rule 16 step 7, "a key not yet reached takes *r*'s asset"; both
agree). S's replay pays B 600 from S's history, where the transfer is named OTH/18, and makes a
traced inflow of B's key (rule 7).

**TRACING.md**, §4.5 Terms:
> A key's asset (symbol and decimals as the report shows them) is that of the transfer that
> first reached it.

and rule 7: "… a traced inflow of the recipient's key with *dA*, *dE*, *dC*, that route and
mixing point, at the position this history gives the transfer …".

**Reference**: the transfer that first reached B's key is the row of S's history (rule 7 takes
its position from "this history"), so B's key, and its funds-at-rest lead, are in OTH/18.

**Engine**: B's key and lead are in OTHER/6: a key reached from a history takes the asset of the
key that paid it, not the history row's name.

The flow S→B itself agrees (both: the paying key's asset, OTHER/6; interpretation 29). In the
generated checked graphs the same reading separates leads' assets (and, for "Newly issued …"
leads, their titles), backward source flows' and small branches' assets (a key reached from a
history pays or is paid in its own asset): in the default run 41 graphs, in the run of 30,000
the 260 graphs that differ besides D5's case, all of them only in an asset's symbol and decimals
(or the title that prints the symbol). Amounts, routes, claims and every other field agree.

Either reading names one contract; only the symbol and decimals shown differ. If the engine's
reading is the intended one, Terms could say: "A key's asset is that of the transfer that first
reached it as the trace names it: the seed transfers' and a swap's transfers' from the lookup,
any other the asset of the key that paid it (forward) or was paid (backward)."

**Resolution** (adjudicated after round 5): TRACING.md was amended (8a8fb9a, §4.5 Terms "key")
to the engine's reading: a key's asset is set when it is first reached and never changes; seed
keys take the first seed transfer's asset as the lookup names it, keys reached by a payment
(rule 7) or a source (rule 10) the asset of the key that paid it or was paid by it, keys reached
through a swap the received (or given) transfer's asset as the lookup names it, so one token
keeps one name along a route. The reference now follows the new text (`forward_replay` and
`backward_replay` reach the recipient's or sender's key in the paying or paid key's asset); this
case and every generated graph D4 separated agree.

## D5: a sum past 2^128 − 1 in a forward replay (RESOLVED)

**Smallest case** (fixed case "§5.1, Split's parts cut after a stopped total";
`generator.rs` `spam_poison_case`; Tron token SPAM, 18 decimals, forward, Poison, address checks
on, `max-hops` 5, minimum 1): F pays S 20 (the seed); G1 pays X1 and G2 pays X2 2^128 − 101
each; S pays X1 10 and X2 10; X1 and X2 each pay Y 2^128 − 91; Y pays Z 1,000.

Under Poison the traced inflow of 10 at X1 (and X2) absorbs the 2^128 − 101 of other funds held
(§5.1), so each pays Y 2^128 − 91 of traced funds; Y's two traced holdings add up past
2^128 − 1.

**TRACING.md**, §5.1:
> Sums that would pass 2¹²⁸ − 1 (spam tokens) stop at 2¹²⁸ − 1: the balances, holdings,
> shortfalls and held totals of the rules below, the lower bound's *S* and *O*, the weights'
> total *W* of Split and Apportion, and a swap's sent and received sums (§4.5 rules 16 and 17).
> Where *W* stopped there, Split's and Apportion's rounded parts are cut, first to last, so that
> together they are at most *A* …

**Reference**: the held total and *W* stop at 2^128 − 1; Y's payment of 1,000 is split 999 and
999 rounded down, the second cut to 1; the trace gives a report.

**Engine**: no report: the trace panics with "attempt to add with overflow" (a debug build; an
unchecked sum in a release build would wrap instead). The comparison runs the engine in a task
of its own, so the panic is this case's difference, not a crash of the test.

The mutation "parts not cut after a stopped total" is caught only on this case (the generated
graphs never pass 2^128 − 1), so it stays uncaught until D5 is resolved. The other spam case,
"§5.1 and rule 15, sums past 2^128 − 1" (pro rata; a deposit check whose balance would pass the
limit, and a replay whose held total stops there), agrees.

**Resolution** (adjudicated after round 5): an engine bug, fixed in the engine (3eec2fb, the
trace's totals saturate past 2^128 − 1). The reference's reading stands unchanged; §5.1 now lists
every sum that stops there (8a8fb9a). The case agrees, and the mutation "parts not cut after a
stopped total" is caught on it.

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
    `lifo`, `libr`, `poison`). Since round 5 rules 9, 14 and 15 give the busy wallets', contracts'
    and deposit addresses' evidence too, and it is compared the same way (interpretation 37).
25. **`SAFE_PROXY_CODE_HASHES`** (rule 14 step 2): no longer a reading. TRACING.md lists the
    four hashes since 8a8fb9a; the reference compares the code hash in lower case with them (a
    match makes a contract wallet whatever its name's source), and refuses code hashes no more.
    The generated graphs give the Safe address one of the hashes (sometimes in upper case) and a
    DEX contract a hash that is no Safe proxy's (`contract.wallet_code_hash`,
    `contract.other_code_hash`); the mutation "a Safe proxy's code hash ignored" is caught.
26. **A failed facts read** (rules 13 and 14 step 1): now stated by rule 13's last paragraph
    (8a8fb9a), which the reading below already followed: a read like any other (it adds 1 to
    `addresses_checked` and is kept: not read again). At moment (a) the key ends "Not followed:
    data error (could not check *address*: *error*)", *error* the source's own message
    (interpretation 7); at (b) the candidate is not a service wallet; at (c) the payment is not a
    swap and reaches the recipient's key, which ends with that data error at its own first step.
    Reached by the generated graphs (`checks.failed`); the engine agrees.
27. **Gas funding's page** (rule 15 step 5): now stated by rule 15 step 5 (8a8fb9a): read only
    for a key found a deposit address, from the first page of the address's native history as
    recorded; not a history read (it does not count toward `max-addresses` or the report's
    histories). The engine agrees.
28. **Facts at moment (c)** (rule 13): read for every outgoing transfer whose *dE* is at least
    the minimum branch, before the swap test, also when the recipient is the zero address; a
    transfer whose increase is 0 (*dA* and *dE*) reads nothing. The transaction's lookup is read
    only for a recipient that is a contract and not a contract wallet.
29. **Assets of flows, small branches and leads**: now stated by rules 7 and 10 step 5
    (8a8fb9a): every flow, small branch and lead of a key is in the key's asset; a swap's flows
    of received or given transfers are in that transfer's asset (rules 16 and 17). Which asset a
    key has is the Terms' "key" (D4, resolved).
30. **Notes and swap markers compared**: a plain payment's note is none (rule 7, "no note, no
    swap"); a swap's notes are the texts of rules 16 and 17 word for word, *S*, *R* and *G* the
    symbols of the assets as the flows show them; a source flow's note (rule 10 gives none) is
    not compared, its swap marker is (none). The swap marker is the contract and its verified
    name (rule 16 step 3); backward, *g*'s recipient with the name its facts gave if they were
    read before the test (a failed read: no name).
31. **`swaps`**: one set of (transaction, address, contract): forward (transaction, *A*, *C*),
    backward (transaction, *R*, the swap key's address). A forward and a backward swap never
    meet in one trace.
32. **A swap key taken after the work-step budget** (rule 3, "without a step … keeps its lead,
    recomputed"): its lead is recomputed without the swap test of rule 10 step 0.
    *Unobservable* in the corpus: no graph takes a swap key past the budget with an untested
    increase.
33. **The deposit check's outcome at later steps** (rule 15, "at every step that reaches this
    point"): computed again at each such step from the same history and facts (the collector's
    facts read at most once); a budget that ran out between steps cannot change it, since an
    address whose facts were not read before cannot be read later either.
34. **The sweep test's 1%** (rule 15 step 3): exact products in 256 bits; a payment that leaves
    nothing is always a sweep; a leftover of exactly 1% of the payment is a sweep (fixed case
    "rule 15, a deposit address: Boundary"; one unit more is not: "… Over").
35. **Sums §5.1 lists** (since 8a8fb9a every sum of a trace): every such sum stops at
    2^128 − 1 in the reference, also a key's pending amount, fees and below-threshold, so that it
    never fails; rule 15's balance past the limit makes the key no deposit address
    (`deposit.balance_past_max`). With the conserving rules they cannot pass it; under Poison only
    D5's case comes near.
36. **A busy level below the stop confidence** (rule 14 step 3): the key goes on (its history,
    and a busy history judged as before); the seed address forward is exempt from the counts
    only (it can still end "Sent to a contract"). Backward no address is exempt: the mutation
    "the seed sender exempt from the busy test backward" differs.
37. **The busy history's evidence** (rule 9): compared now that rule 9 gives it, *symbol* the
    key's asset's symbol. Interpretation 24's last sentence no longer holds.
38. **An address without facts backward** (rule 17's first paragraph, 8a8fb9a): with checks off
    or the check budget spent before its first step, the key is followed as a plain address and
    never becomes a swap key later; a swap key's later tests use the facts read at its first
    step. The reference read it so before (the swap key is decided only at the first step).

Round 6 (labels and bridges, TRACING.md e99a6bd and c560b63):

39. **Labels off** (§4.5's first paragraph, rule 19): every lookup answers none. A recording
    without `labels` is read so, as the corpus replays it (with no label index); one with
    `labels` is read from its recorded answers, and an address looked up that it has no answer
    for is a missing read. Synthetic graphs with labels on answer every address of the graph
    (a label or none); the reference looks a label up only where rules 17, 20, 21 and 24 do.
40. **A label whose claim is not an attribution** (rule 19, "a claim, which is an attribution"):
    refused (out of scope), not guessed. *Never reached:* the packs give attributions only.
41. **Rule 25's one arrival**: "These rules give the report as the trace makes it, every exit
    without an arrival. A reference may add one case". The trace's report (what the comparison
    reads) has no arrival on any exit; the "not known" arrival for identical records is the
    reference's addition to the report after `read_arrivals`, which this corpus does not run.
    So the reference gives none, and computes the case for coverage only
    (`bridge.identical_arrival`); the mutation "identical records' arrival set by the trace"
    differs on the graphs that reach it.
42. **"A withdrawal"** (rule 24, "names *F*": the alias clause): a record with a withdrawal
    reference.
43. **"Covers"** (rule 24): either clause, as worded ("… is *a* …, or, with an unstated fee, when
    *a* is at least its amount"): a record with an unstated fee also covers its amount plus its
    stated fee exactly.
44. **Unreachable reasons**: rule 24b step 1's first reason (a record without a depositor among
    *V*) cannot be met, since such a record names every sender and so is in *M*, which step 5
    then sends to 24a; and rule 24 step 2's "*B* is not a labelled bridge" cannot be met from
    rule 23 (a lead of category bridge ended at a label that stops, which is a bridge label
    unless its entity is empty). Both are implemented as written.
45. **Rule 24e step 4, "every other contract of the bridge"**: the addresses of the bridge met in
    the moves that made no record of the asset; a move between two of them removes from the
    sender's list before it adds to the recipient's. "Text order" (steps 3 and 5, and 24c step
    6) is the order of the addresses' text (lower-case hex on Ethereum).
46. **Rule 24d step 13, *o***: *F*'s ether payments to *T* whose split wraps *w* (a payment of
    exactly the message fee is not split, step 7).
47. **What the graphs do not reach**: the `internal_unlisted` reasons (24a step 2, 24c step 2,
    24d step 3: lookups of Arbitrum One and OP Mainnet; until round 7 refused with the rollups,
    since then not met, as the rollup graphs have no bridge), 24d steps 10
    to 13's reasons (not among, the fee itself, no record, mixed, own count) and 24c step 4's
    reason more than once; they are written from the text and not decided by a comparison.
48. **The rollups and unlisted ether** (rules 26 to 29): in round 6 refused; since round 7
    implemented (interpretations 49 to 57). Only Bitcoin is still refused as a chain.

Round 7 (the rollups and unlisted ether, TRACING.md c560b63):

49. **Rule 26's zero address**: only a backward native-coin key at the zero address on OP
    Mainnet or Base ends "Brought from Ethereum: ETH credited by a deposit through the {chain}
    portal" (kind mined, a fact); Arbitrum One and tokens keep "Newly issued" (mutation "OP Stack
    deposits shown as newly issued").
50. **A missing inflow's rest** (rule 5 with rule 29): only a traced inflow below the hop limit
    that is missing from the history and that the matching passes leave unmatched adds its rest
    as an other-funds inflow right after it (mutation "a missing inflow's rest left out").
51. **Backward numbering** (rule 29): the history's incoming transfers in history order, then the
    other pieces sorted by last block (stable). In the replay a piece comes after every movement
    of blocks up to its last block; pieces between the same two movements in numbering order
    (mutation "unlisted sources numbered first", decided by pro rata's remainder between equal
    parts in a fixed case).
52. **Forward insertion** (rule 29): a slot that route order (Terms) anchors to a movement counts
    at that movement's block when the reference finds the last slot of the piece's last block.
53. **Where a forward piece sits inside its last block is not observable**: a run kept as other
    ether has no marker, so neither an outgoing transfer or fee nor a traced inflow below the hop
    limit lies in its blocks; what else is there (listed incoming transfers, inflows at the hop
    limit) is other funds as well. A mutation that put the piece before its block's movements was
    never caught and was dropped for that reason.
54. **The facts placing uses** (rule 27 step 1, rule 13 e): the facts rule 13 already read, else
    one read of the address's facts that counts in no budget and in no `addresses_checked`; the
    synthetic data record every address's facts in rollup graphs. A Safe is a contract here (its
    pieces are not placed), as rule 27 says ("a smart-contract wallet too").
55. **The pieces a reference can be given**: the testing provider lists one piece per native
    history (from block 0 to the graph's last block) on the last page, so rule 27's "less those
    whose first block is after the as-of block" (`unlisted.piece_after_as_of`) is written from
    the text and not decided by a comparison; the as-of cut of a later last block (rule 28) is.
56. **The source name** (rule 29): the recording's `tx_source`, else "replay"; synthetic graphs
    record the testing provider's name, "memory", which the engine names too.
57. **Balances the data lack** (rule 28): a balance the recording does not hold is a missing
    read (a refusal of its own), never a failed read; the synthetic data record each address's
    balance after every transaction's block, the blocks either side and the as-of block.

