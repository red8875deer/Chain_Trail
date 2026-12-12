# 0035: The short-trace set and the measured error rates (the rest of the ADR-0015 gate)

**Status:** Accepted (2026-12-12). Proposed 2026-12-10, to be accepted once the accuracy gate had passed
with both on a release commit: it passed on 0.4.0's commit 3fd0170 (Actions run 48903156429, the fourth
gate run below). Point A.10 (what the "scenario set" is) is the owner's decision (2026-12-10: real
transactions per engine path).

## Context
ADR-0015 point 4 makes a release depend on two checks that did not exist: the verifier finds zero
wrong facts over "the large set of short traces", and "the error rates in TRACING.md are current for
the heuristics and label data shipped". ADR-0034 point 3 (the owner's decision, 2026-12-10) refuses
any release until both exist; `release.yml` looks for `crates/ct-verify/tests/short_traces_live.rs`
and a `## Measured error rates` section in TRACING.md.

What the gate checked before this record: nine golden cases (five Bitcoin, two Ethereum, two Tron),
each a documented flow. They prove that the engine reproduces those flows and that the facts they
read are right. They are few, hand-chosen and long, so they say little about how often an ordinary
trace reads a wrong fact, and nothing checked the trace's own arithmetic (allocation, accounting,
hops, where funds rest) except the engine's own invariants. No heuristic had a measured error rate.

An independent review of the first draft of this record (three reviewers: accuracy, feasibility,
measurement) found, among other things, that the Bitcoin engine could credit a coin with a few
satoshis more than it holds while calling the amount a fact (several traced coins meeting in one
transaction, each rounding its remainder onto the largest output). That is fixed (TRACING.md §5:
cumulative pro-rata shares, rounded down, rounding counted with fees), with tests. The decisions
below take the review's other findings into account; where a finding is not acted on, it is listed
under Consequences.

## Decision

### Part A: the short-trace set
1. **Everything that decides which traces are in the set is fixed here, before any recording.**
   Sampler, settings, budgets and exclusion reasons below; changing them means a new version of the
   set, recorded afresh, never swapping out a trace that verified badly.
2. **Seeds are sampled from the chain, never chosen.** A committed sampler walks blocks in an order
   fixed by a hash of the chain name and height, over a fixed height range per chain, and in each
   block considers transactions in an order fixed by a hash of their id. A frozen classifier in the
   sampler (transaction structure only, not `ct-heuristics`, so a heuristic change does not move the
   seeds) puts each candidate in a stratum, and a stratum takes candidates until it is full:
   - Bitcoin (heights 300,000 to tip − 4,400): plain payments (1–2 inputs, 1–2 outputs), peel-like
     steps (1–2 inputs, 2 outputs, one at least 5 times the other), consolidations (at least 20
     inputs, at most 2 outputs), batch payouts (at least 20 outputs), equal-output transactions (at
     least 5 outputs of one value and 5 inputs, 2015–2024 only); each forward from one output, and
     backward from the whole transaction.
   - Ethereum (blocks 4,370,000, Byzantium, to the finalized block − 216,000): ether transfers and
     token transfers (`Transfer` of a token with a recorded name); forward and backward.
   - Tron (from 2019, block 7,000,000, to the solidified block − 864,000): TRX and USDT transfers;
     forward and backward.
   The allocation rule rotates over the account traces, so all five rules are used.
3. **Short settings.** Bitcoin: at most 2 hops, 12 transactions and 12 peel-chain steps (a new
   `TraceConfig::max_chain_steps`; before, peel chains could run to 250 steps outside the budget),
   address checks on. Ethereum and Tron: at most 2 hops, 8 addresses, 20 movements per history,
   history pages of 21 rows (so a busy address records one page, not a thousand rows), address
   checks off: an Ethereum activity band can be confirmed only by Infura's nonce, a lower bound, and
   a Tron band check reads up to about 100 pages per busy address; the account goldens keep those
   checks live, and the release notes say the account short traces ran without them. Labels off
   everywhere, so the set checks the engine and the chain data, not the label packs (which decide
   where a trace stops, so the set does not cover the label rules; nor do the goldens, which also
   run without labels).
4. **Frozen as of a block, a fixed time after the seed.** Each trace runs as the chain stood a fixed
   window after its seed (Bitcoin 4,320 blocks, Ethereum 216,000 blocks, Tron 864,000 blocks: about
   30 days each), well below the tip (Ethereum's `finalized` block, Tron's solidified block):
   histories stay short, nothing later can change the trace, and nothing it reads can be reorganised
   away. For Ethereum and Tron the recorded history pages stop at that block, and the recording's tip
   is that block, so the verifier checks each history complete up to it and no further.
5. **Admission.** A candidate is recorded live, replayed offline, then checked live by the verifier
   once. It is admitted only if: replaying it needs nothing the recording lacks; its trace has no
   lead stopped by a data error; checking it live found no wrong fact, no unverified fact and fits
   the per-trace budget (Bitcoin 240 s: its check reads every input's previous transaction, about
   four a second, so this admits transactions of up to about 900 inputs; Ethereum and Tron 180 s,
   which bounds Infura's credits at about 30,000 a trace). A candidate whose recording needs more
   requests than its budget allows at the verifier's pace (counted from the recording) is not
   checked at all, so it spends no quota. Every candidate considered, admitted or not, is listed in the
   manifest with its stratum and the reason, so the selection can be audited and its bias seen
   (quiet addresses, data the verifier can check today; Ethereum transactions before Byzantium, whose
   receipts have no status, cannot be checked). A **wrong fact found during admission stops
   the sampler**: it is investigated and fixed (engine, reader or verifier) or written up, never
   skipped. A candidate left out because of a fault in the verifier (not in the trace) is decided
   again, in its place in the order, once the fault is fixed with a test; in the first set, three
   Tron candidates (fees Tronscan's older rows do not total), four Ethereum ones (a history cut
   at a page summed past its end) and one Bitcoin one (a taproot script-path witness) were
   decided again this way.
6. **Size:** as many as fit each chain's gate job (point 9): the sampler stops when the admitted
   traces' checks add up to 150 minutes, or at 150 Bitcoin, 40 Ethereum and 40 Tron traces in the
   first set, whichever comes first; the manifest says which. Zero wrong facts in *n* traces bounds the share of traces
   with a wrong fact below about 3/*n* at 95% (2% for 150, 7.5% for 40); the gate's summary says so.
7. **Offline on every push (CI)**, `crates/ct-verify/tests/short_traces.rs`: each recording is
   replayed through the engine; replay must serve every request from the recording (counted, so a
   silent fallback cannot hide a miss), the accounting must balance, and the result must equal the
   report stored when it was recorded. Beside it, also in CI, `tests/reference_btc.rs` and
   `tests/reference_account.rs` require every stored report to equal the reference
   implementation's (point 8) exactly.
8. **The reference implementation** is separate code in `ct-verify`'s tests, written from TRACING.md,
   importing nothing from the engine but the recording and report types. From the recording alone it
   recomputes what the trace must find: which coins or transfers the traced funds reach, at which hop;
   which are at rest as of the block; which stop at a CoinJoin, a service, the hop or step limit,
   below the minimum, or as fees; every amount, by the documented integer rule (TRACING.md §5), so
   equality is exact; whether each amount is a fact or an allocation; the accounting. It implements
   the pure decisions too (transaction shape, CoinJoin, change, peel step, channel close, busy
   address, and the engine's own dormancy, post-mix, regathering and mining-payout rules), from
   TRACING.md's tables, on the recording's data. Where the engine's order of work matters (which
   branches the budget reaches), the documented order is the rule: on Bitcoin largest first, ties
   by coin; on Ethereum and Tron, which have no coins, the account order of work (TRACING.md §4.5
   rule 3: the address with the most traced value pending first, of equal ones the address first
   reached latest; amended 2026-12-10).
   Every disagreement is either an engine bug (fixed) or a gap in TRACING.md (written down, and noted
   in the reference's log of resolved disagreements); none is waved through. **Mutation tests** show
   the comparison catches what it should: the CI test fails on a reference with the remainder on the
   largest part (on Ethereum and Tron, whose documented remainder goes to the largest part, the
   mutation gives it to the smallest), an uncapped share, a hop off by one, `<` for `<=` at the
   minimum, or a spend at the as-of block treated as later.
9. **Live in the accuracy gate** (`crates/ct-verify/tests/short_traces_live.rs`): Ethereum and Tron
   in parallel jobs; Bitcoin in parts that run one after another (`CT_SHORT_PART=<k>/<n>`: every
   n-th trace of the manifest), so that the gate is never more than one client of
   blockstream.info at once; each job at most 200 minutes, with a `concurrency` group so two
   runs never share the keys' rate limits. Every fact of every recording is checked against the
   second sources, as the golden cases are:
   - a wrong fact in **any** attempt fails the gate;
   - a recording with unverified facts is checked once more at the end of its job, after a pause,
     and fails if any fact is still unverified; every fact that cleared only on the second attempt
     is printed by name on the summary page;
   - stated gaps do not fail it but are listed per trace;
   - the summary gives per chain: traces, transactions, histories and addresses checked, proved,
     agreed, wrong, unverified, and the 3/*n* bound;
   - the Ethereum job stops at the first sign of a spent daily quota (Infura's HTTP 402) and says so.
   The live tests now send the Tron keys (before, the gate set them but no test read them).
   Bitcoin's golden recordings (`tests/golden_live.rs`) are checked the same way since the fourth
   gate run (below): the same client (`tests/gate/mod.rs`), and one more attempt after the same
   pause for a recording with unverified facts; a stated gap still fails a golden recording.
   Since that run too, a Bitcoin host that gives no answer to a request on any of its tries rests
   ten minutes: it is not asked while it rests, so the facts it would have checked stay
   unverified, and the second attempt waits until no host rests. The rule is unchanged (a fact
   still unverified after the second attempt fails the gate); what changes is that a host that
   has stopped answering is not sent every remaining lookup's tries, and that a part fails in
   its time limit, saying which facts went unchecked, instead of running into it. A part that
   failed with no wrong fact may be re-run alone on the same commit; a part that printed a wrong
   fact in any attempt never is (`accuracy-gate.yml` says so: release.yml cannot tell a re-run
   from a first attempt).
10. **The scenario set** (ADR-0015 point 4; the owner's decision, 2026-12-10): real transactions
    chosen to reach named engine paths the sampled set rarely does, in
    `tests/short_traces/bitcoin-scenarios/`, listed in the sampler (`SCENARIOS`, mostly the
    committed real-transaction fixtures of `ct-heuristics`): a Lightning close (forward from its
    funding output, and back), funds entering a Whirlpool Tx0, a JoinMarket round, a Wasabi 1.x
    round, a chip split, a post-mix merge, a regathering, a service's large spend and a
    consolidation to equal outputs, and a coinbase traced back. Each runs with the sampled set's
    settings, as the chain stood 4,320 blocks after the scenario's transaction, and is admitted by
    the same rules (a scenario over the budget is listed with its reason, not dropped); the gate's
    Bitcoin job checks them live, CI replays them and compares them with the reference. They are
    chosen, so no rate follows from them. Ethereum and Tron scenarios (a bridge deposit, a swap,
    poison dust) are not in the first set. A spend at the as-of block is covered only by the
    reference's mutation tests and the engine's own tests.
11. **Retirement.** A recording whose facts no allowed second source can serve any more (a host
    stops serving old blocks, or needs a key) is retired with its reason in the manifest and replaced
    from the same stratum by rerunning the sampler; the count of retired recordings is published.
    Never deleted silently.
12. **Storage.** Recordings are stored gzip-compressed (`flate2`, already a dependency), with a
    manifest giving each trace's seed, settings, as-of block, stratum, the recording's SHA-256 and the
    admission result. CI fails if the set grows past 40 MB.
13. **Reports refreshed, recordings kept.** A recording is what the chain said and never changes;
    the report stored with it is what the engine made of it. When an engine fix changes a report,
    `examples/short_traces.rs refresh <set> "<why>"` replays every trace offline and, where the
    result differs, requires the accounting to balance and no data error, stores the new report
    and its SHA-256, and lists the trace in the manifest's `refreshed` (commit, date, why); CI
    checks each entry names a trace of the set. The trace stays in the set: a refresh is not a
    swap.

14. **The account scenario sets** (second version of the set, 2026-12-11; the owner's decision of
    A.10 applied to Ethereum, the rollups and Tron): real transactions reaching the account paths
    TRACING.md §4.5 rules 13 to 29 now cover, in `tests/short_traces/<ethereum|arbitrum|optimism|base|tron>-scenarios/`,
    listed in the sampler (`examples/short_traces/scenarios.rs`, `SCENARIOS`), made by
    `examples/short_traces.rs <set> 0`. Fixed before any was run:
    - **Settings:** the app's defaults for what the sampled set turns off: **labels on** (the built-in
      packs; every lookup and its answer kept in the recording's `labels`, so the replay and the
      reference never read the packs) and **address checks on**; otherwise the short settings of A.3
      (2 hops, 8 addresses, 20 movements a history, pages of 21 rows), allocation pro rata (the
      app's default). Each runs as the chain stood a fixed window after the scenario's transaction:
      Ethereum 216,000 blocks, Arbitrum One 10,368,000, OP Mainnet and Base 1,296,000, Tron 864,000
      (about 30 days each; one set per chain, since a manifest has one window).
    - **Candidates by a stated query, never by hand:** each scenario names an address and an asset
      and takes the transfers into it (or out of it) from a fixed block (Ethereum 20,000,000,
      Arbitrum One 220,000,000, OP Mainnet 121,000,000, Base 15,500,000; Tron from 2024-06-01 00:00
      UTC), oldest first, as `alchemy_getAssetTransfers` (ether: the transactions' own value) or
      TronGrid's TRC-20 list gives them, at most 40 candidates. Two queries have two steps: OP
      Stack deposits traced back take the ether paid into the chain's portal on Ethereum and then
      the payer's first ether transfer on the rollup from the rollup block of the payment's time;
      the Safe scenario takes the proxies Safe's v1.3.0 factory made in 2,000 blocks from block
      20,000,000 (its `ProxyCreation` logs) and the first transfer into each.
    - **Seed rule per scenario:** the transfer found itself (backward scenarios, the trace started
      at a labelled bridge, the Safe, deposits traced back); or one transfer earlier (the latest
      transfer of the asset into the found transfer's sender before its block, so the path is
      reached one hop in, as a trace would reach it); or two transfers earlier for deposit
      addresses (rule 15 never checks the seed address's keys); for the unwrap, the latest WETH
      received by the recipient of WETH's ether.
    - **Admission:** the first candidate in the query's order whose trace reaches the scenario's
      path (a check on the report written per scenario: a swap, a swap through WETH, an exchange
      label, a deposit address, with gas funding for the token one, a busy wallet, a contract
      endpoint, the Safe followed as a wallet, a bridge record of the family, a withdrawal record,
      unlisted ether placed, "Brought from Ethereum") and passes A.5 (replay, balance, no data
      error, the live check finds nothing wrong or unverified within 180 s). A forward start
      address with more than 20 movements up to the as-of block, counted from the transfer lists
      before tracing (a lower bound of its history), is left out with that reason without
      tracing it, as the trace itself would leave it out. Every candidate is listed with its
      outcome; a wrong fact stops the sampler. One trace per scenario; chosen, so no rate
      follows from them.
    - **Live and offline** as the other sets: CI replays them (`tests/short_traces.rs`) and compares
      them with the blind reference (`tests/reference_account.rs`, `ACCOUNT_SETS`); the gate checks
      them live in `ethereum_scenarios_have_no_wrong_facts`, `ethereum_rollup_scenarios_have_no_wrong_facts`
      (Infura's node for each rollup, in the Ethereum job, which has the keys) and
      `tron_scenarios_have_no_wrong_facts`.
    - **Out of scope:** arrivals (rule 25, read after the trace and checked on the other chain), as
      §4.5 says.

**Implementation** (2026-12-10). The first set, in `crates/ct-verify/tests/short_traces/` (3.75 MB):
- **Bitcoin:** 150 admitted of 159 considered: 8 over the per-trace budget (3 took more than
  240 s, 5 needed more requests than it allows), 1 left unverified by a blockstream.info rate
  limit. **Ethereum:** 40 of 79: 28 start addresses with more than 20 movements, 9 over the budget,
  1 whose route reached transactions from before Byzantium that no source can check, 1 left
  unverified by an Infura rate limit. **Tron:** 40 of 87: 47 start addresses with more than 20
  movements. A candidate left unverified only by a rate limit stays out (point 5 admits only
  candidates checked in full, and deciding it again would be choosing); the two are listed with
  that reason, and nothing about either is known to set it apart. **Scenarios:** 11 of 12: the
  first Lightning close followed forward was over the budget, so a second, smaller close was
  added; the backward one, first left unverified by a rate limit, was decided again (the
  scenarios are chosen, so no sampling rule applies).
- **Live check** (the gate's tests, run 2026-12-10): Tron 40 traces in 18 minutes (1,135
  transactions and 53 histories), Ethereum 40 in 45 minutes (1,081 transactions and 60
  histories), the scenarios 11 in 9 minutes, Bitcoin 148 of 150 in one run, the other 2 left
  unverified by blockstream.info rate limits (another job was reading the same host) and clean
  when checked again by the same verifier: no wrong fact and nothing unverified in any set.
- **First gate run on GitHub's runners** (2026-12-10, on the merge of this work): Tron passed in 45
  minutes and Ethereum in 53, with no wrong fact; Bitcoin's golden recordings (8 minutes) and
  scenarios (9) passed, but its short traces reached only the 81st of 150 when the job hit its
  200-minute limit: blockstream.info answered the runner about three times slower than it had
  answered here (2.2 minutes a trace), and left nine traces' facts unverified on the first
  attempt. No wrong fact was seen in the 81. Bitcoin now runs in six parts, one after another
  (golden recordings and scenarios; the short traces in five parts of 30), each well inside the
  limit; parts in parallel would have been faster, but several clients at once would only get
  around the host's limit for one.
- **Second gate run** (2026-12-11, in parts): Tron, Ethereum, Bitcoin's golden recordings and
  scenarios passed; the first part of the short traces (30 traces, 53 minutes) failed with no
  wrong fact, because mempool.space left six address lookups in two traces unanswered (five tries
  each, which by the time they took ran into the 30-second timeout), on the first attempt and
  again after the 90-second pause. One of them had
  failed the same way the day before, from another runner. A fresh runner asking slowly got every
  one in under a second. The Bitcoin checks now ask both hosts at half the app's pace, wait 45
  seconds for an answer, try once more, and pause five minutes before the second attempt; a
  failed request now says why (a timeout, a refused connection). The rule is unchanged: a fact
  still unverified after the second attempt fails the gate.
- **Third gate run** (2026-12-11, on main 3e3697d, Actions run 48691765215): passed in 3 h 23
  min. No fact wrong or left unverified in any set: Bitcoin 150 (five parts of 30 to 40 minutes;
  in parts 2 and 3 one trace each had an unverified fact on the first attempt, verified on the
  second), Ethereum 40 (job 51 minutes, of which the short traces 45), Tron 40 (job 47 minutes,
  of which the short traces 17), Bitcoin's golden recordings and the 11 scenarios (job 27
  minutes, the scenarios 17), and every golden recording.
- **Fourth gate run** (2026-12-12, on main 3fd0170, the 0.4.0 commit, Actions run 48903156429):
  Tron (job 47 minutes) and Ethereum (51) passed with no fact wrong or left unverified. Bitcoin's
  golden recordings failed with no wrong fact: blockstream.info rate-limited the runner and left
  19 facts unverified (14 in `bitfinex-2016-hack`, 5 in `colonial-pipeline-2021`). That check still
  asked the hosts at the app's pace and had no second attempt; the scenarios did not run, because
  `cargo test` stops at the first failed test binary. The first short-trace part reached its
  200-minute limit after six traces: five confirmed, the sixth with three address lookups that
  mempool.space did not answer in time, and then nothing more was printed for almost three hours.
  The second part passed in 26 minutes. The third reached the limit too: 16 traces confirmed in
  13 minutes, then mempool.space left 24 of the next trace's 50 address lookups unanswered. Each
  was sent six times, about five minutes a lookup, so that trace took almost two hours, and the
  one after it printed nothing before the limit. No wrong fact was seen in any part. Since then
  the golden recordings ask the hosts as the short traces do and get their second attempt; a
  stated gap still fails them. A host that stops answering rests (point 9), and mempool.space is
  asked once a second, half as often as before. The failed parts of the run were re-run on the
  same commit, so that 0.4.0 is checked by the code it ships, and all passed with no fact wrong
  or left unverified: the golden recordings and the scenarios in 26 minutes, the first part in
  52 and the third in 45. In each of those two parts mempool.space did not answer one address
  lookup in time, and that trace's facts cleared when it was checked again five minutes later.
- **Refreshed:** Bitcoin 3 (the backward split keyed per transaction, below), Ethereum 8 and
  Tron 5 (one amount allocated under FIFO was shown as a fact, found while TRACING.md was made
  exact; the others changed only the evidence wording of a mixing point).
- **Refreshed for ADR-0036 stage 4a** (2026-12-10): Bitcoin 40 and the scenarios 4, every
  forward trace with a change edge. The edge now records what picked the output (the signals
  that voted, or the CoinJoin amount match), which TRACING.md §2 "Flows" calls an explanation,
  not a rule. Each new report was compared with the one it replaced: the same recording, seed
  and settings, and the same report but for that text on 153 edges (and the 0 now written for
  `start_input_checks_failed`, which the earlier files left out and the reader takes as 0).
- **Reference implementations.** A first pair was rejected as the reference because its authors
  had read the engine and its code followed the engine's; it still found six engine bugs, fixed
  first (Bitcoin: a backward split made per output instead of per transaction, a CoinJoin's
  mixing leaking onto another lead, a failed sample that stopped the start's own sweep, CoinJoin
  change matched by more than one input; accounts: payments keyed by position alone, which Tron
  gives a whole block, and capped inflows counted as over-allocated). TRACING.md was then made exact
  (§2's exact rules for a Bitcoin trace, §4.5, §5.1 and §6 for account chains, every order and
  tie-break), and both references were rebuilt by authors who could read TRACING.md, `ct-core`
  and the recordings but not the engine, the heuristics or their tests; their transcripts were
  audited for any read of those files and for engine-only text in anything a tool returned, and
  none was found. They share with the engine only `ct-core`'s types and helpers and the testing
  providers. Each disagreement went to a reviewer who could read both, decided it as an engine
  bug (fixed with a test written to fail first) or a gap in TRACING.md (closed), and logged it in
  the reference's `DISAGREEMENTS.md`; a second reviewer looked for what the comparison could not
  see, and each gap became a decisive case and a mutation.
  - `tests/reference_btc.rs` (+ `reference_btc/`): the 161 Bitcoin recordings and 3,200 generated
    graphs in CI (10,000 checked once) equal the engine's reports; 47 mutations, each caught by a
    difference, include every threshold of the one-owner rules, the CoinJoin kinds, peel steps,
    change and channel closes at, just under and just over it.
  - `tests/reference_account.rs` (+ `reference_account/`): the 80 Ethereum and Tron recordings
    and 5,532 graphs in CI (110,022 checked once), 18-decimal amounts past 2^64 included, equal
    the engine's; 19 mutations, each caught by a difference.
  - Engine bugs the blind references found, each fixed with a test: an ended account key's lead
    kept a later time when funds reached it after it ended; an unconfirmed account seed was traced
    without an as-of block and its leads reported as facts; an account hop-limit lead named the
    route of a transfer that was in fact followed; funds at rest that became an allocation later
    carried the other leads' evidence text; a Bitcoin lead in an unconfirmed coin did not name an
    earlier unconfirmed transaction on its route. Gaps closed in TRACING.md: which items of a
    channel close's witness script are compared, and what a whole-transaction start does when
    every output it could follow holds nothing (a burn). None changed a stored report.

**Implementation of A.14** (2026-12-11), 32 traces, 412 candidates, no wrong fact (the last one recorded 2026-12-12):
- **Ethereum** (23 of 156): a swap of ether through Uniswap's V2 router, of USDC into its USDC/WETH pair,
  and one traced back; a WETH wrap; Binance's labelled wallet traced back; deposit addresses of it in
  ether and in USDT (with its gas funding); a busy unlabelled wallet (Coinbase's, 0x7166…75d3)
  traced back; ENS's controller as a contract endpoint; a Safe followed as a wallet; a deposit
  record of every family the app decodes (OP Stack, Arbitrum, Polygon PoS, Scroll, Linea,
  StarkGate, Ronin, ZKsync, Hop, Synapse, Wormhole in ether and in USDC); a trace started at
  Arbitrum's delayed inbox. **Arbitrum One** (1 of 41): a withdrawal through ArbSys. **OP
  Mainnet** (4 of 45): unlisted ether placed by the balance, traced forward and (recorded
  2026-12-12) backward, ether brought from Ethereum traced back, a withdrawal. **Base** (2 of 8): brought from Ethereum, a withdrawal. **Tron** (2 of 122,
  without keys): Binance's labelled wallet and a busy unlabelled wallet (TDqSqu…hSCf), each traced
  back. The blind reference agrees on all 32.
- **Not covered**, each after its 40 candidates: a WETH unwrap (39 recipients of WETH's ether had
  more than 20 movements, mostly routers; one had no earlier WETH); Arbitrum One's unlisted ether
  forward (36 payers with more than 20 movements, 2 whose ether was all unlisted, 2 that did not
  place any); a SunSwap swap on Tron, through the labelled smart router or SunSwap V1's USDT pool
  (77 payers with more than 20 movements, 3 over the 180 s check budget without keys); a deposit
  address on Tron (30 payers with more than 20 movements; the other 10 paid Binance's wallet from
  busy wallets, not deposit addresses). Arbitrum One's unlisted ether traced backward (the second query, below; recorded
  2026-12-12): all 40 candidates stopped at a busy wallet before any ether was placed.
- **Changed before any trace of it was admitted, each stated in the sampler:** the first run
  counted ether contracts paid into the queried address (a router was then paid by WETH); the
  queries now take the payer's own transaction. The first deposit-address scenarios started at
  the deposit address, which rule 15 never checks; they start one transfer earlier and their
  first 80 candidates were dropped. Busy start addresses are counted before tracing and the
  candidates raised from 8 to 40 after the first swap scenario's 8 were all busy. The first
  busy wallet named (0xa9d1…3e43) paid nothing from the fixed block. Added after a query's 40
  found nothing, as A.10 added a second Lightning close: Scroll's L1 ETH gateway (the router's ether
  was the fee of token deposits) and the backward unlisted-ether queries.
- **Verifier gap found:** a contract's nonce starts at 1 (EIP-161), so the native-history check
  of a Safe that sent nothing reads "the nonce rose by 1 in 0 sent transactions" and leaves the
  history unverified (a stated gap, never "wrong"); 8 Safe candidates were left out by it (A.5:
  decided again once the verifier accounts for it).

### Part B: measured error rates
1. **Only independent ground truth, named per row.** A rate is measured only against data the
   heuristic does not use: documents that say who controls an address (court filings, which name
   addresses as accounts at an exchange or as the defendants' own), an entity's own published list
   (Bitfinex's `wallets.txt` with its hot and cold marks), and a coordinator's own fee addresses (the
   Wasabi 1.x coordinator). Not used as ground truth: lists expanded by co-spending (the ransomware
   packs, mostly one family), crowdsourced lists, OFAC entries for individuals (they include deposit
   addresses at exchanges) and anything taken from explorer label pages. Labels are off during the
   measurement. Where no independent truth exists, TRACING.md says "not measured" and why.
2. **What is measured** (first set), each question asked exactly as the engine decides it, labels off:
   - **CoinJoin detection**, recall: Wasabi 1.x coordinator rounds (transactions paying the
     coordinator's fee address, July 2018 to January 2020), a hash-ordered sample of 400. One
     implementation in one period, so the row says it covers nothing else; false positives are "not
     measured" (no single-owner population meets the rule's preconditions in useful numbers). The
     rule's Wasabi 1.x clause was tuned on this family (a round read as a batch payout), so the
     row says it is a regression check on that family, not a held-out rate.
   - **Service stop and deposit-address detection** at addresses court documents describe as
     accounts at an exchange (should stop) and at addresses they describe in words of ownership
     or control as the defendants' own (should not; a CoinJoin reading is an error there too).
     Addresses a document only connects to the laundering ("withdrawn to", "connected via",
     "transacted with") are left out with that reason: there is no truth for them either way.
     Each address is reached one transaction in, as a trace of the funds would reach it, never
     as the trace's start: the trace starts at the largest input coin of a receipt R of the
     address, so R is its first transaction and the coin R paid to the address is followed into
     the transaction S that spent it. R is the first transfer the document gives the time and
     amount of where it gives one (in a block from the stated minute to 30 minutes later: the
     documents' times are not always the blocks'), else one chosen by a fixed rule; each case
     records which. The other documented transfers into the address are traced the same way
     and reported beside the row, not counted (a case is an address), and the receipts the
     fixed rule looks at are surveyed by the shape of the transaction that spent them, so the
     row says how much a case's result depends on the receipt traced. Settings are the app's
     defaults except the hop limit, just large enough to decide at S; traces that stop without
     deciding (budget, minimum amount) are listed and left out of n. Each court row says how
     close its cases came to the thresholds that decided them; the own-address row, where none
     came near, says in its title that it cannot show an error. Each says which engine rules
     were made from the same complaint (not held out, B.6) and what turning each off changes,
     and what labels on would change, by the rules, where the corpus cannot replay it.
   - **Busy-wallet detection** (Bitcoin): Bitfinex's own hot and cold wallets, counted per role.
   Not measured, with the reason in TRACING.md: change detection (the only independent truth,
   change back to a listed address, is the address-reuse signal itself), peel steps, Whirlpool and
   WabiSabi, Lightning closes, mining payouts, Ethereum and Tron busy wallets, and label accuracy
   (whether a label names the real owner: no source independent of the label sources exists).
3. **How a row is printed.** Each row says what one case is, how the cases were chosen, the truth
   source and its limits, k of n, and the number of independent entities as a lower and an
   upper bound. The entity is the one whose conduct the decision is about: the exchange whose
   wallet spends a deposit (not the deposit's holder, who decides only which coins reach the
   address), the defendants, the coordinator, the exchange that lists its wallets. The lower
   bound counts as one what may be one (pseudonyms in different documents, documents that may
   describe one actor); a row says how its cases cluster further (by holder, by account). A
   percentage and its 95% Wilson interval are printed only when n is at least 35, the cases
   come from at least 5 independent entities by the lower bound and none of those supplies more
   than a quarter of them; otherwise the counts and the reason there is no rate. Counts are
   given per confidence level; the levels are an order, not probabilities, and the section
   says so.
4. **Current by construction.** The cases (each transaction or address count used, as recordings)
   are committed. An offline test recomputes every row with the heuristics being shipped and fails
   unless TRACING.md's `## Measured error rates` section is exactly what it computes, so a heuristic
   cannot change without its rates. The facts the rows use were read from two independent operators
   that had to agree when the corpus was built; the gate does not re-read them (it would take tens of
   thousands of requests).
5. **No silent regressions.** The errors and decided cases of every row as of the last release
   are committed beside them; the offline test fails if any row's errors rise or its decided
   cases fall, unless the row cites an ADR under `docs/decisions/` that is Accepted and states
   "`<row id>`: k of n", and then only as far as those counts. The section prints the baseline
   it was compared against, and what a cited ADR allows, so a raised baseline shows in the same
   diff. No threshold on the values: a threshold would be a new accuracy promise for the owner
   to set.
6. **No weights change in this step.** The rates show where calibration would help; changing a
   weight is a separate decision with its own measurement on cases held out from the ones it is
   judged on.

7. **Ethereum and Tron (second version of the set, 2026-12-11).** Rows added, each asked as the
   engine decides it, labels off:
   - **Busy-wallet detection on Ethereum and Tron**, per role: the lines of Bitfinex's pinned
     `wallets.txt` labelled "ETH/ERC20" or "Tron TRX/TRC10/TRC20" with hot or cold (3 hot and 2
     cold on Ethereum, one of each on Tron; Ethereum Classic, Polygon and the rest left out with
     their label). A case is decided as at an address a trace reaches: a contract that is not a
     contract wallet ends the trace as a contract; otherwise `service_from_account` at the stop
     level, not busy being the error.
   - **Service stop at Ethereum exchange accounts named in complaints**: every Ethereum address
     the two 2020 complaints and *United States v. Approximately 225,364,961 USDT*
     (1:25-cv-01907, D.D.C., 2025) print in full, classed as in point 2 (accounts; connected
     only, left out; no Ethereum address in them is described in words of ownership). Each
     account address D is reached one transfer in, never as the trace's start (which is
     followed whatever it is, and is exempt from the deposit-address check): a receipt R of D
     is chosen (the transfer the complaint gives the amount and date of, where exactly one
     receipt of that amount falls on that date or the next; else the oldest receipt of the
     asset the complaint names in the period it gives; else the oldest), and the trace starts at
     R's sender X from the last transfer of that asset into X in a block before R's. Settings:
     `AccountTraceConfig::default()` except at most 2 hops, as of the tip read when built less
     64 blocks. A stop is the deposit-address rule (§4.1), a busy wallet, or a contract (an
     exchange's forwarding contract; listed apart); followed on through D is the error; a trace
     that ends before deciding at D is listed, not counted.
   **Sources and checks.** The Bitcoin rows' rule, two keyless operators that must agree, cannot
   be met on Ethereum: no keyless source serves Ethereum histories reliably (Blockscout's were
   found wrong and its counts unreliable, `docs/DATA_SOURCES.md`), and no second source counts
   what an address received. So an account case is read through the app's own reader, as a trace
   reads it (Alchemy with the user's free key; on Tron Tronscan and TronGrid, no key), and checked
   by "Verify facts" against another operator (Infura with the user's free key, and publicnode;
   on Tron TronGrid's own lists and Tronscan); a case with a fact found wrong is left out with
   the finding, and what could not be confirmed (an Ethereum band above what the nonce, the
   transactions sent, can confirm) is printed with the case. A court case's check covers every
   fact the decision at D rests on (the seed and R, D's histories, every address's facts, D's
   destination's counts among them); the rest of what its trace read (the start's history, which
   decides only how much reaches D) is checked too when the whole recording holds at most 400
   transactions, else the case says it was not (the check costs Infura credits the accuracy gate
   shares). Keys are read from the environment only and are in no file.
   **Not measured, with the reason in TRACING.md:** Tron deposit addresses (the complaints read
   print Tron addresses only as wallets whose USDT the issuer froze: 1:25-cv-02967 and
   1:26-cv-08010, read and not used), wrong stops at an Ethereum or Tron owner's own wallet (no
   complaint read describes one in words of ownership), Arbitrum, OP Mainnet and Base. The new
   rows enter `baseline.json` at their first counts (no release yet).
   **First counts (2026-12-11):** Ethereum exchange accounts 3 errors of 16 decided (20 traced, 4
   not reached by the trace), Bitfinex Ethereum/Tron hot 0 of 3, cold 0 of 3. The 3 errors are OKX
   deposit addresses in 1:25-cv-01907 (¶178, ¶180, ¶184): each paid its USDT to several collecting
   wallets (the same few across all three), which §4.1's rule (every payment to one wallet) does
   not recognise. That is a known miss of the rule, not a fault of the data; a rule for deposit
   addresses that sweep to a set of collecting wallets is a ROADMAP item, and changing it is a new
   version of the rows.

**Implementation** (2026-12-10, after an independent audit of the first measurement). The set is
in `crates/ct-verify/tests/error_rates/` (format `corpus.rs`, sources `SOURCES.md`), built by
`examples/error_rates.rs` and recomputed by `tests/error_rates.rs`, which checks TRACING.md's
section (and writes it with `CT_WRITE_ERROR_RATES=1`). The audit found that three of the first
five rows did not support what they said: the Wasabi row reused the family the rule was tuned on
(now stated in the row); the own-address row counted addresses the complaints only connect to
the laundering, and could not have shown an error (now only addresses described in words of
ownership or control, with how close they came to each rule); and the account row traced each
address from a receipt it started at, by a rule that decided the result (now reached one
transaction in, from the documented transfer where the complaint gives one, with the app's
default settings). 1:20-cv-02396 DP4 is left out: its deposits were Tether. The court rows were
read again from the chain; the Wasabi and Bitfinex data were kept. Result: Wasabi 1.x rounds 0
of 400 missed (187 with the tuned clause reverted); exchange accounts 27 of 37 not stopped (19
of the 27 spent in a transaction with no service shape, 5 in a sweep of 20–49 addresses, 2 in a
batch payout to 20–49, 1 in a sweep the dormancy rule followed; 4 of the 37 from the documented
transfer, all 4 errors); the defendants' own 0 of 44 stopped, with no case within half of any
stop rule, so the row says it cannot show a wrong stop (7 more not decided and listed); Bitfinex
hot 0 of 3 and cold 2 of 3 not busy. `baseline.json` was set to these counts: the court rows'
definitions changed, and there has been no release.

A second independent audit (2026-12-10) found the account row not held out either: commit
e302ee1 added the service-spend clause, the regathering rule, the listed-holder rule and the
peel-chain exemption from 1:20-cv-00606, and its golden cases hold transactions paying the
complaint's addresses. Both court rows now say so, with what turning each rule off did (the
regathering rule and the peel-chain exemption change nothing; without the clause the account
row still counts 27 of 37, but every stop among the other documented transfers rests on it).
The other transfers ¶44 documents into DP59 and DP68 (7, with the 25 BTC it assigns to DP65
that the chain shows paid to DP68's address) are traced and reported, not counted in n: 4
stop. A documented time matches a block from that minute to 30 minutes later (two ¶44 times
are not the blocks'). The first 40 receipts of each account address are surveyed by the shape
of what spent them (661: 126 in a stop shape; 22 of the 37 addresses have both kinds), so the
row says a case's result is that of the receipt traced. The rows give how close their cases
came to each threshold and what labels on would change (the listed-holder rule would raise
DP72's sweep to Medium); the own row's title says it cannot show an error; the entities are
the exchanges (7, VCE4 supplying 14, so no rate), with the complaints' holders reported as a
clustering, not merged; a baseline exception needs an accepted ADR under `docs/decisions/`
that states "`<row id>`: k of n". Wasabi: v1.1.11's round code is pinned, and 4 admitted
cases pay the second fee address before the first release read that names it. The counts did
not change. Still open: a threshold change that makes the engine read past what a court case
recorded fails the test with "rebuild", and the court part takes an hour or more to read
again, on a new date.

## Consequences
- Found while sampling the first set (each fixed with a test before sampling went on): an engine
  bug (account traces: a backward lead's route depended on a hash map's order, so a replay could
  differ from the live trace), a reader bug that read wrong facts (Tron transactions from before
  the virtual machine, which carry no contract result, read as failed, so a 2018 address's
  history held its fees but not its TRX transfers; caught by the verifier against Tronscan), and
  four verifier gaps that only left traces unverified (above, and reading the set's own files).
- A release needs a larger gate: about six hours (3 h 23 min on 2026-12-11, when mempool.space
  was asked twice as often as since the fourth gate run, point 9; Bitcoin's parts, one after
  another; Ethereum and Tron in about an hour each, alongside), and
  per run about 40% of Infura's free daily credits (3M; an estimate from the per-trace budget,
  A.5, the golden recordings not counted). The Ethereum job passed twice in the UTC day of
  2026-12-11, so about two runs a day fit when the key is used for nothing else; a
  documentation commit after a passed gate means running it again (ADR-0034 unchanged).
- A change to the engine that alters any short trace must be explained against the reference: the
  offline test fails until the reference or TRACING.md says why.
- A change to a heuristic updates the published rates in the same commit, and cannot raise an
  error count without an ADR.
- Not covered by the sampled sets, stated in TRACING.md and the release notes: label rules (labels
  off), the account address checks (off), bridge deposits and arrivals, swaps, the rollups (the
  account scenario sets, A.14, reach these by chosen transactions, arrivals excepted), Ethereum transactions
  before Byzantium, Tron transfers recorded without a result as seeds (the sampler takes only
  `SUCCESS`; they are still read and checked inside traces), and Bitcoin address counts
  below what the verifier can bound (the verifier checks only that a recorded count is not above
  both hosts'). The goldens cover some of these.
- Rates measured on court-documented and exchange wallets are not rates for every transaction;
  TRACING.md says so next to each.
- Recordings grow the repository by up to 40 MB, compressed.
- If the repository is private, the gate's runner minutes count against GitHub's free monthly
  allowance.
