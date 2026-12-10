//! The reference implementation of the Bitcoin trace (ADR-0035 A.8) and its comparison with
//! the engine: every recording of the short-trace set (`bitcoin`, `bitcoin-scenarios`), a
//! deterministic synthetic corpus run through both, and mutation tests showing that the
//! comparison notices a reference with one documented rule turned around.
//!
//! The reference (`reference_btc/`) is written from `docs/TRACING.md` alone; where the text left
//! something open, `reference_btc/DISAGREEMENTS.md` says which reading it took. How independent
//! it is: it shares with the engine only the data and report types and `ct-core`'s `UtxoTx`
//! helpers (`is_coinbase`, `total_in`, `total_out`), which the engine uses too; and TRACING.md's
//! exact rules were themselves written from the engine, so the reference is exactly as
//! independent of the engine as the document is. A rule the document copied wrongly from the
//! engine's code is copied into both; the comparison finds where the two read the text
//! differently, or where the text and the engine part.
//!
//! When both refuse a trace, the rule that refused is compared: TRACING.md gives no refusal
//! texts, so the engine's refusal is read by the word its message uses for the rule
//! ([`engine_refusal`]).
//!
//! `CT_REFERENCE_CASES=<n>` raises the number of synthetic cases (default below).

mod short;

#[path = "reference_btc/compare.rs"]
mod compare;
#[path = "reference_btc/generator.rs"]
mod generator;
#[path = "reference_btc/reference.rs"]
mod reference;
#[path = "reference_btc/rules.rs"]
mod rules;

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};

use ct_core::{Address, AddressSummary, OutputSpend, UtxoTx};
use ct_providers::ProviderError;
use ct_trace::testing::Recording;
use ct_trace::{Direction, LeadKind, Seed, TraceConfig, TraceReport};

use reference::{Coverage, Data, Refusal, Refused};
use rules::Muts;

/// A recording as the replay serves it: anything it lacks is "not found", and counted.
pub struct RecordingData<'a> {
    pub rec: &'a Recording,
    pub misses: RefCell<Vec<String>>,
}

impl<'a> RecordingData<'a> {
    pub fn new(rec: &'a Recording) -> Self {
        RecordingData {
            rec,
            misses: RefCell::new(Vec::new()),
        }
    }

    fn miss(&self, what: String) -> String {
        self.misses.borrow_mut().push(what.clone());
        format!("not found: {what}")
    }
}

impl Data for RecordingData<'_> {
    fn name(&self) -> String {
        "replay".into()
    }

    fn tx(&self, txid: &str) -> Result<UtxoTx, String> {
        self.rec
            .txs
            .get(txid)
            .cloned()
            .ok_or_else(|| self.miss(format!("transaction {txid}")))
    }

    fn outspends(&self, txid: &str) -> Result<Vec<OutputSpend>, String> {
        self.rec
            .outspends
            .get(txid)
            .cloned()
            .ok_or_else(|| self.miss(format!("spends of {txid}")))
    }

    fn summary(&self, a: &Address) -> Result<AddressSummary, String> {
        self.rec
            .summaries
            .get(a.as_str())
            .cloned()
            .ok_or_else(|| self.miss(format!("address {a}")))
    }
}

/// A synthetic graph as the in-memory provider serves it: spends derived from the
/// transactions, every address's activity 2 transactions and 1 spent output unless set, and
/// the addresses whose check fails.
pub struct MemoryData<'a> {
    pub txs: &'a BTreeMap<String, UtxoTx>,
    pub summaries: &'a HashMap<Address, (u64, u64)>,
    pub failing: &'a [Address],
}

impl Data for MemoryData<'_> {
    fn name(&self) -> String {
        "memory".into()
    }

    fn tx(&self, txid: &str) -> Result<UtxoTx, String> {
        self.txs
            .get(txid)
            .cloned()
            .ok_or_else(|| format!("not found: {txid}"))
    }

    fn outspends(&self, txid: &str) -> Result<Vec<OutputSpend>, String> {
        let tx = self
            .txs
            .get(txid)
            .ok_or_else(|| format!("not found: {txid}"))?;
        Ok(generator::derive_spends(self.txs, tx))
    }

    fn summary(&self, a: &Address) -> Result<AddressSummary, String> {
        if self.failing.contains(a) {
            return Err("memory unavailable: HTTP 503".into());
        }
        let (tx_count, spent) = self.summaries.get(a).copied().unwrap_or((2, 1));
        Ok(AddressSummary {
            address: a.clone(),
            tx_count,
            received_outputs: if self.summaries.contains_key(a) {
                tx_count
            } else {
                1
            },
            received: 0,
            spent_outputs: spent,
            spent: 0,
            unconfirmed_tx_count: 0,
            unconfirmed_delta: 0,
        })
    }
}

/// The reference's report from a recording; `Err` when it refused or asked for data the
/// recording lacks.
fn reference_on_recording(
    seed: &Seed,
    config: &TraceConfig,
    recording: &Recording,
    m: &Muts,
) -> (Result<TraceReport, Refused>, Coverage) {
    let data = RecordingData::new(recording);
    let (r, cov) = reference::trace(seed, config, &data, m);
    let misses = data.misses.into_inner();
    match r {
        Ok(_) if !misses.is_empty() => (
            Err(Refused {
                kinds: Vec::new(),
                text: format!("asked for what the recording lacks: {misses:?}"),
            }),
            cov,
        ),
        r => (r, cov),
    }
}

/// The rule an engine refusal names. TRACING.md gives no refusal texts; the rules are told
/// apart by the word the message uses for each (the minimum, the share, the output of the seed
/// or an address the transaction does not pay, the block of an as-of trace). Any other error is
/// the data source's, reading the seed transaction.
fn engine_refusal(e: &ProviderError) -> Option<Refusal> {
    match e {
        ProviderError::InvalidInput(m) => {
            let m = m.to_lowercase();
            if m.contains("minimum") {
                Some(Refusal::Minimum)
            } else if m.contains("share") {
                Some(Refusal::Share)
            } else if m.contains("output") || m.contains("address") || m.contains("not pay") {
                Some(Refusal::NoSeedOutput)
            } else if m.contains("block") || m.contains("confirmed") {
                Some(Refusal::AsOf)
            } else {
                None
            }
        }
        _ => Some(Refusal::SeedUnreadable),
    }
}

/// When both refuse: `None` if the engine's refusal is one of the rules that refuse the trace
/// by the reference, else what differs.
fn refusal_difference(engine: &ProviderError, ours: &Refused) -> Option<String> {
    match engine_refusal(engine) {
        Some(k) if ours.kinds.contains(&k) => None,
        k => Some(format!(
            "both refused, the engine by {k:?} ({engine}), the reference by {:?}",
            ours.kinds
        )),
    }
}

struct Recorded {
    chain: &'static str,
    id: String,
    seed: Seed,
    config: TraceConfig,
    recording: Recording,
    report: TraceReport,
}

/// The recordings of both sets, and how many each set's manifest lists.
fn recordings() -> (Vec<Recorded>, BTreeMap<&'static str, usize>) {
    let mut out = Vec::new();
    let mut listed = BTreeMap::new();
    for chain in ["bitcoin", "bitcoin-scenarios"] {
        let m = short::load_manifest(chain).expect("a manifest");
        listed.insert(chain, m.traces.len());
        for e in &m.traces {
            match short::read_trace(chain, e).expect("a readable recording") {
                short::Trace::Bitcoin {
                    seed,
                    config,
                    recording,
                    report,
                } => out.push(Recorded {
                    chain,
                    id: format!("{chain}/{}", e.id),
                    seed,
                    config,
                    recording,
                    report,
                }),
                short::Trace::Account { .. } => panic!("{chain} {}: not a Bitcoin trace", e.id),
            }
        }
    }
    (out, listed)
}

fn show(diffs: &[String], max: usize) -> String {
    let mut s: Vec<String> = diffs.iter().take(max).map(|d| format!("    {d}")).collect();
    if diffs.len() > max {
        s.push(format!("    … {} more", diffs.len() - max));
    }
    s.join("\n")
}

/// Every recording of the Bitcoin sets: the reference's report equals the engine's (the
/// stored one, which `short_traces.rs` proves the engine replays to). Each set lists at least
/// one recording, and every one listed is compared.
#[test]
fn every_bitcoin_recording_matches_the_reference() {
    let (recs, listed_per_set) = recordings();
    let listed: usize = listed_per_set.values().sum();
    let mut failures = Vec::new();
    let mut compared = 0;
    let mut compared_per_set: BTreeMap<&str, usize> = BTreeMap::new();
    for r in &recs {
        let (ours, _) = reference_on_recording(&r.seed, &r.config, &r.recording, &Muts::NONE);
        match ours {
            Err(e) => failures.push(format!("{}: refused by the reference: {e}", r.id)),
            Ok(ours) => {
                compared += 1;
                *compared_per_set.entry(r.chain).or_default() += 1;
                let d = compare::differences(&r.report, &ours);
                if !d.is_empty() {
                    failures.push(format!(
                        "{}: {} differences\n{}",
                        r.id,
                        d.len(),
                        show(&d, 12)
                    ));
                }
            }
        }
    }
    eprintln!(
        "recordings: {} listed ({listed_per_set:?}), {} read, {} compared ({compared_per_set:?}), \
         {} differ or refused",
        listed,
        recs.len(),
        compared,
        failures.len()
    );
    assert_eq!(
        recs.len(),
        listed,
        "a recording the manifests list was not read"
    );
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    for (set, n) in &listed_per_set {
        assert!(*n >= 1, "the {set} set lists no recording");
        assert_eq!(
            compared_per_set.get(set).copied().unwrap_or(0),
            *n,
            "fewer {set} recordings compared than listed"
        );
    }
    assert_eq!(compared, listed, "fewer recordings compared than listed");
}

// ---- synthetic graphs ----

/// The generator's fixed seed, and how many cases a default run makes.
const SYNTHETIC_SEED: u64 = 0x5eed_0a8e;
const SYNTHETIC_CASES: usize = 3_200;

fn synthetic_count() -> usize {
    std::env::var("CT_REFERENCE_CASES")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(SYNTHETIC_CASES)
}

async fn engine_on(case: &generator::Case) -> Result<TraceReport, ProviderError> {
    use ct_trace::testing::{MemoryBitcoin, Replay};
    use ct_trace::{NoLabels, trace_bitcoin};
    match &case.replay {
        Some(rec) => {
            let p = Replay::new(rec.clone());
            trace_bitcoin(
                &p,
                &NoLabels,
                case.seed.clone(),
                case.config.clone(),
                &mut |_| {},
            )
            .await
        }
        None => {
            let mut p = MemoryBitcoin::new(case.txs.values().cloned());
            for (a, (t, s)) in &case.summaries {
                p = p.with_summary(a, *t, *s);
            }
            for a in &case.failing {
                p = p.with_failing_summary(a);
            }
            trace_bitcoin(
                &p,
                &NoLabels,
                case.seed.clone(),
                case.config.clone(),
                &mut |_| {},
            )
            .await
        }
    }
}

/// The reference on a synthetic case. Missing data is part of a case here (it makes data
/// errors), so it is not a refusal.
fn reference_on(case: &generator::Case, m: &Muts) -> (Result<TraceReport, Refused>, Coverage) {
    match &case.replay {
        Some(rec) => reference::trace(&case.seed, &case.config, &RecordingData::new(rec), m),
        None => reference::trace(
            &case.seed,
            &case.config,
            &MemoryData {
                txs: &case.txs,
                summaries: &case.summaries,
                failing: &case.failing,
            },
            m,
        ),
    }
}

struct Synthetic {
    case: generator::Case,
    engine: Result<TraceReport, ProviderError>,
}

/// The synthetic corpus with the engine's report on each, made once per test run.
fn synthetic() -> &'static [Synthetic] {
    static CORPUS: std::sync::OnceLock<Vec<Synthetic>> = std::sync::OnceLock::new();
    CORPUS.get_or_init(|| {
        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        generator::cases(synthetic_count(), SYNTHETIC_SEED)
            .map(|case| {
                let engine = rt.block_on(engine_on(&case));
                Synthetic { case, engine }
            })
            .collect()
    })
}

/// Every rule the synthetic corpus must reach at least once (the reference counts them).
const RULES: &[&str] = &[
    "forward from an output",
    "forward from a payment",
    "forward from a whole transaction",
    "backward from an output",
    "backward from a payment",
    "backward from a whole transaction",
    "as of a block",
    "spend at the as-of block made",
    "spend after the as-of block not made",
    "refused: seed not confirmed as of the block",
    "refused: share 0",
    "refused: share over the amount",
    "refused: minimum over the amount",
    "continuation share",
    "start mixed by a share",
    "start mixed by the settings",
    "small branch (forward)",
    "small branch (backward)",
    "small part to a known endpoint",
    "small share to a known endpoint",
    "later part of a coin goes on",
    "part joins a queued coin",
    "part joins a queued branch",
    "part takes the remembered route",
    "part brings a shorter route",
    "held at the hop limit",
    "held part queued again by a shorter route",
    "lead not followed: hop limit",
    "budget used up at a coin",
    "budget used up but the coin goes on",
    "fetch without the budget",
    "lead not followed: budget",
    "exempt coin not checked",
    "start address passed back unchecked",
    "coin without an address",
    "busy address Medium",
    "busy address High",
    "busy address below the stop level",
    "lead busy wallet",
    "address check failed",
    "address check reused",
    "address check skipped (budget)",
    "spends could not be read",
    "no spend record for the output",
    "spent without the spending transaction",
    "fetch failed",
    "lead not followed: data error",
    "inconsistent transaction",
    "at rest",
    "at rest as of a block",
    "at rest unconfirmed",
    "unconfirmed spend followed",
    "lead through an unconfirmed transaction",
    "lead behind two unconfirmed transactions",
    "at rest unconfirmed: its own transaction the first unconfirmed",
    "at rest unconfirmed behind an earlier unconfirmed transaction",
    "spending transaction already fetched",
    "branch transaction already fetched",
    "sampled transaction fetched again",
    "chain step fetched",
    "peel chain past its allowance",
    "peel step (forward)",
    "peel change queued on the chain",
    "back along a peel chain",
    "change guess High",
    "change guess Medium",
    "change guess Low (unused)",
    "change signal address reuse",
    "change signal script type",
    "change signal round payment",
    "change signal optimal change",
    "CoinJoin Whirlpool",
    "CoinJoin WabiSabi",
    "CoinJoin chip split",
    "CoinJoin generic High",
    "CoinJoin generic Medium",
    "CoinJoin change matched (forward)",
    "CoinJoin change matched (backward)",
    "lead CoinJoin (forward)",
    "lead CoinJoin (backward)",
    "Tx0 High",
    "Tx0 Medium",
    "Tx0 that also meets a CoinJoin rule",
    "lead Tx0 (forward)",
    "Tx0 High (backward, ordinary)",
    "channel close (forward)",
    "channel close (backward)",
    "channel-close key item not 66 hex characters",
    "lead newly mined",
    "mining payout High",
    "mining payout Medium",
    "mining sample not newly mined",
    "mining sample unreadable",
    "lead consolidation (forward)",
    "lead service spend (forward)",
    "lead batch payout (forward)",
    "lead consolidation (backward)",
    "lead service spend (backward)",
    "lead batch payout (backward)",
    "batch payout at the start stops",
    "shape at the start followed",
    "shape below the stop level followed",
    "post-mix rule tried",
    "post-mix rule holds",
    "dormancy rule tried",
    "dormancy rule holds",
    "regathering rule tried",
    "regathering rule holds",
    "sample past the allowance",
    "sample data error",
    "sample failure stops the coin",
    "sample failure stops the branch",
    "start input check failed (forward)",
    "start input check failed (backward)",
    "verdict reused",
    "mixed in an ordinary transaction (forward)",
    "mixed in an ordinary transaction (backward)",
    "fact made an allocation by mixing",
    "lead parts merged",
    "flow parts merged",
    "fees change with the loss",
    "budget part past 200",
    "more than 200 small branches",
    "budget used up: known endpoint",
    "change signals in conflict",
    "verdict worked out again after a sample failure",
    "CoinJoin change of 0 sats queued",
    "mining samples too few",
    "held part queued again (forward)",
    "held part queued again (backward)",
    "lead takes a shorter route",
    "CoinJoin change: a later part",
    "refused: an amount of 0",
    "whole transaction without seed outputs (forward)",
    "whole transaction without seed outputs (backward)",
    "a burn traced back",
    "whole transaction: a 0-sat output left out",
    "part exactly at a default minimum of 0.1%",
    "post-mix: at least two read decided",
    "post-mix: a Tx0 sample decided",
    "post-mix: exactly 60% decided",
    "dormancy: an age of 90 days decided",
    "dormancy: an age rounded down to 90 days decided",
    "dormancy: exactly half decided",
    "regathering: the consolidation's own address decided",
    "regathering: at least 3 against 4 decided",
    "regathering: at least 3 against 2 decided",
    "WabiSabi: 25 input addresses decided",
    "WabiSabi: exactly 90% distinct decided",
    "Whirlpool: distinct outputs decided",
    "chip split: one other output decided",
    "chip split: under a tenth decided",
    "generic: 6 inputs per equal output decided",
    "batch payout: fewer inputs decided",
    "Tx0: the Samourai shutdown time decided",
    "CoinJoin change: an output another input also matches decided",
    "change guess: a Tx0 meeting a CoinJoin rule decided",
    "change guess: an input of unknown script type decided",
    "change guess: 3 trailing zeros as round decided",
    "change guess: 3 trailing zeros as not round decided",
    "change guess: an output equal to the smallest input decided",
    "peel step: exactly 5 times decided",
    "channel close: item 1 decided",
    "channel close: item 2 decided",
    "channel close: item 4 decided",
    "channel close: item 6 decided",
    "channel close: item 7 decided",
    "channel close: the locktime without the sequence decided",
    "channel close: the sequence without the locktime decided",
    "channel close: whitespace other than spaces decided",
    "mining payout: exactly 50% decided",
];

/// Rules the default run must reach at least [`OFTEN`] times: the boundaries (each counts the
/// cases where it decided) and rules a single graph used to reach.
const OFTEN_RULES: &[&str] = &[
    "lead behind two unconfirmed transactions",
    "at rest unconfirmed: its own transaction the first unconfirmed",
    "at rest unconfirmed behind an earlier unconfirmed transaction",
    "CoinJoin change of 0 sats queued",
    "CoinJoin change: a later part",
    "Tx0 premix address shared with another output",
    "budget used up: known endpoint",
    "refused: no such output",
    "refused: no output to the address",
    "refused: an amount of 0",
    "whole transaction without seed outputs (forward)",
    "whole transaction without seed outputs (backward)",
    "a burn traced back",
    "whole transaction: a 0-sat output left out",
    "part exactly at a default minimum of 0.1%",
    "post-mix: at least two read decided",
    "post-mix: a Tx0 sample decided",
    "post-mix: exactly 60% decided",
    "dormancy: an age of 90 days decided",
    "dormancy: an age rounded down to 90 days decided",
    "dormancy: exactly half decided",
    "regathering: the consolidation's own address decided",
    "regathering: at least 3 against 4 decided",
    "regathering: at least 3 against 2 decided",
    "WabiSabi: 25 input addresses decided",
    "WabiSabi: exactly 90% distinct decided",
    "Whirlpool: distinct outputs decided",
    "chip split: one other output decided",
    "chip split: under a tenth decided",
    "generic: 6 inputs per equal output decided",
    "batch payout: fewer inputs decided",
    "Tx0: the Samourai shutdown time decided",
    "CoinJoin change: an output another input also matches decided",
    "change guess: a Tx0 meeting a CoinJoin rule decided",
    "change guess: an input of unknown script type decided",
    "change guess: 3 trailing zeros as round decided",
    "change guess: 3 trailing zeros as not round decided",
    "change guess: an output equal to the smallest input decided",
    "peel step: exactly 5 times decided",
    "channel close: item 1 decided",
    "channel close: item 2 decided",
    "channel close: item 4 decided",
    "channel close: item 6 decided",
    "channel close: item 7 decided",
    "channel close: the locktime without the sequence decided",
    "channel close: the sequence without the locktime decided",
    "channel close: whitespace other than spaces decided",
    "mining payout: exactly 50% decided",
];

/// How often the default run reaches each of [`OFTEN_RULES`] at least.
const OFTEN: u32 = 5;

/// Places where the reference relies on a reading of TRACING.md (DISAGREEMENTS.md,
/// "Interpretations"): each is exercised at least once, and a differing case names those it hit.
const INTERPRETED: &[&str] = &[
    "whole transaction back with an OP_RETURN value",
    "seed output with a part of 0",
    "first seed output's part above its value",
    "unconfirmed route lowers an inference",
    "at rest unconfirmed, mixed in its own transaction",
    "spent without its transaction, after the as-of block",
    "small part to an address whose check failed",
    "backward CoinJoin at a whole-transaction seed",
    "sample failure then another rule tried",
    "Tx0 premix address shared with another output",
    "budget decided with a failed fetch not counted",
    "refused: no such output",
    "refused: no output to the address",
];

#[test]
fn synthetic_graphs_match_the_reference() {
    let corpus = synthetic();
    let mut cov = Coverage::new();
    let mut failures = Vec::new();
    let (mut compared, mut refused) = (0, 0);
    let mut refused_by: BTreeMap<String, u32> = BTreeMap::new();
    for (i, s) in corpus.iter().enumerate() {
        let (ours, c) = reference_on(&s.case, &Muts::NONE);
        let read: Vec<&str> = INTERPRETED
            .iter()
            .copied()
            .filter(|k| c.contains_key(k))
            .collect();
        for (k, v) in c {
            *cov.entry(k).or_default() += v;
        }
        match (&s.engine, &ours) {
            (Ok(e), Ok(o)) => {
                compared += 1;
                let d = compare::differences(e, o);
                if !d.is_empty() {
                    failures.push(format!(
                        "case {i} ({}): {} differences; readings used: {read:?}\n{}",
                        s.case.name,
                        d.len(),
                        show(&d, 10)
                    ));
                }
            }
            (Err(e), Err(o)) => {
                refused += 1;
                *refused_by
                    .entry(format!("{:?}", engine_refusal(e)))
                    .or_default() += 1;
                if let Some(d) = refusal_difference(e, o) {
                    failures.push(format!("case {i} ({}): {d}", s.case.name));
                }
            }
            (Ok(_), Err(e)) => failures.push(format!(
                "case {i} ({}): the reference refused ({e}), the engine traced",
                s.case.name
            )),
            (Err(e), Ok(_)) => failures.push(format!(
                "case {i} ({}): the engine refused ({e}), the reference traced",
                s.case.name
            )),
        }
    }
    let missing: Vec<&&str> = RULES
        .iter()
        .chain(INTERPRETED)
        .filter(|r| !cov.contains_key(**r))
        .collect();
    eprintln!(
        "synthetic: {} cases, {compared} compared, {refused} refused by both ({refused_by:?}), \
         {} differ",
        corpus.len(),
        failures.len()
    );
    for (k, v) in &cov {
        eprintln!("  {v:>7}  {k}");
    }
    assert!(
        !cov.contains_key("REFERENCE ACCOUNTING DOES NOT BALANCE"),
        "the reference's own accounting does not balance"
    );
    if !missing.is_empty() {
        eprintln!("rules never reached: {missing:?}");
    }
    let rare: Vec<(&str, u32)> = OFTEN_RULES
        .iter()
        .map(|r| (*r, cov.get(r).copied().unwrap_or(0)))
        .filter(|(_, n)| *n < OFTEN)
        .collect();
    let first: Vec<String> = failures.iter().take(15).cloned().collect();
    assert!(
        failures.is_empty(),
        "{} of {} cases differ:\n{}",
        failures.len(),
        corpus.len(),
        first.join("\n")
    );
    assert!(missing.is_empty(), "rules never reached: {missing:?}");
    if corpus.len() >= SYNTHETIC_CASES {
        assert!(
            rare.is_empty(),
            "rules reached fewer than {OFTEN} times: {rare:?}"
        );
    }
}

/// DISAGREEMENTS.md D1 at its smallest (RESOLVED, doc gap): §3.3 does not examine the two key
/// items, so with a second key of 66 hex characters (33 bytes) or of 64, both sides see a
/// channel close and agree.
#[test]
fn d1_smallest_case() {
    let rt = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let mut out = Vec::new();
    for key_hex in [66, 64] {
        let case = generator::d1_case(key_hex);
        let engine = rt.block_on(engine_on(&case)).expect("the engine traces it");
        let (ours, _) = reference_on(&case, &Muts::NONE);
        let ours = ours.expect("the reference traces it");
        let d = compare::differences(&engine, &ours);
        if !d.is_empty() {
            out.push(format!("{}:\n{}", case.name, show(&d, 10)));
        }
    }
    assert!(out.is_empty(), "{}", out.join("\n"));
}

/// DISAGREEMENTS.md D2 (resolved, §2 "The start"): a whole transaction that pays all its value
/// to an OP_RETURN has no seed outputs. Forward its amount is 0: refused under the default
/// minimum (a minimum above the amount), traced under a minimum of 0 with nothing queued.
/// Backward it is traced back with the sum of its outputs (990,000 sats) to the coinbase; when
/// every output holds 0 sats the amount is 0 and the default minimum refuses it too. The
/// reference must give what §2 says (checked here on its own) and the engine the same.
#[test]
fn d2_whole_transaction_burning_everything() {
    use generator::boundaries::d2_case;
    let rt = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let mut out = Vec::new();
    for direction in [Direction::Forward, Direction::Backward] {
        for min in [None, Some(0)] {
            for zero in [false, true] {
                let case = d2_case(direction, min, zero);
                let engine = rt.block_on(engine_on(&case));
                let (ours, _) = reference_on(&case, &Muts::NONE);
                let refused = min.is_none() && (direction == Direction::Forward || zero);
                match (&engine, &ours) {
                    (Err(e), Err(o)) => {
                        assert!(refused, "{}: both refused ({o}), §2 traces it", case.name);
                        assert!(
                            o.kinds.contains(&Refusal::Minimum),
                            "{}: refused, not for the minimum: {o}",
                            case.name
                        );
                        if let Some(d) = refusal_difference(e, o) {
                            out.push(format!("{}: {d}", case.name));
                        }
                    }
                    (Ok(e), Ok(o)) => {
                        assert!(!refused, "{}: traced, §2 refuses it", case.name);
                        assert!(o.seed_outputs.is_empty(), "{}", case.name);
                        if direction == Direction::Forward {
                            assert_eq!(o.seed_amount, 0, "{}", case.name);
                            assert!(
                                o.leads.is_empty()
                                    && o.flows.is_empty()
                                    && o.small_branches.is_empty(),
                                "{}: forward with nothing queued",
                                case.name
                            );
                            assert_eq!(o.stats.txs_examined, 1, "{}", case.name);
                        } else {
                            let amount = if zero { 0 } else { 990_000 };
                            assert_eq!(o.seed_amount, amount, "{}", case.name);
                            if !zero {
                                assert!(
                                    o.leads.iter().any(|l| l.kind == LeadKind::Mined
                                        && l.title == "Newly mined coins (block 98)"
                                        && l.amount == amount),
                                    "{}: no mined lead of {amount} sats",
                                    case.name
                                );
                            }
                        }
                        let d = compare::differences(e, o);
                        if !d.is_empty() {
                            out.push(format!("{}:\n{}", case.name, show(&d, 10)));
                        }
                    }
                    (Ok(_), Err(o)) => out.push(format!(
                        "{}: the reference refused ({o}), the engine traced",
                        case.name
                    )),
                    (Err(e), Ok(_)) => out.push(format!(
                        "{}: the engine refused ({e}), the reference traced",
                        case.name
                    )),
                }
            }
        }
    }
    assert!(out.is_empty(), "{}", out.join("\n"));
}

/// DISAGREEMENTS.md D3 at its smallest (RESOLVED, engine fixed): funds at rest in a
/// transaction not confirmed. §2 "Two passes at the end": reached through an earlier
/// transaction not confirmed (U1), the lead's evidence names U1 as well as the coin's own
/// transaction (U2); with U1 confirmed, U2 is the first not confirmed and is named once. The
/// reference must require that (checked here on its own) and the engine give the same.
#[test]
fn d3_smallest_case() {
    use ct_core::Claim;
    use reference::COUNTED;
    let rt = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let mut out = Vec::new();
    for u1_confirmed in [false, true] {
        let case = generator::boundaries::d3_case(u1_confirmed);
        let engine = rt.block_on(engine_on(&case)).expect("the engine traces it");
        let (ours, _) = reference_on(&case, &Muts::NONE);
        let ours = ours.expect("the reference traces it");
        let at_rest = ours
            .leads
            .iter()
            .find(|l| l.title == "Funds at rest (unconfirmed)")
            .expect("funds at rest in Z");
        let [_, u1, u2] = at_rest.path.as_slice() else {
            panic!("{}: path {:?}, not S, U1, U2", case.name, at_rest.path);
        };
        let want = if u1_confirmed {
            vec![format!("{u2}{COUNTED}")]
        } else {
            vec![u1.clone(), u2.clone()]
        };
        match &at_rest.claim {
            Claim::Inference {
                heuristic,
                confidence,
                evidence,
            } => {
                assert_eq!(heuristic, "unconfirmed", "{}", case.name);
                assert_eq!(*confidence, ct_core::Confidence::Medium, "{}", case.name);
                assert_eq!(evidence, &want, "{}: the names §2 requires", case.name);
            }
            c => panic!("{}: {c:?}, not a Medium inference", case.name),
        }
        let d = compare::differences(&engine, &ours);
        if !d.is_empty() {
            let said: Vec<String> = engine
                .leads
                .iter()
                .map(|l| match &l.claim {
                    Claim::Inference { evidence, .. } => {
                        format!("{} ({:?}): {evidence:?}", l.title, l.txid)
                    }
                    _ => format!("{} ({:?}): a fact", l.title, l.txid),
                })
                .collect();
            out.push(format!(
                "{}:\n{}\nthe engine's leads:\n{}",
                case.name,
                show(&d, 10),
                said.join("\n")
            ));
        }
    }
    assert!(out.is_empty(), "{}", out.join("\n"));
}

/// For one mutation: synthetic cases caught by a difference, synthetic cases only failing,
/// recordings caught by a difference, recordings only failing.
fn mutation_counts(m: &Muts, agreeing: &[&Synthetic], recs: &[&Recorded]) -> [u32; 4] {
    let mut n = [0u32; 4];
    for s in agreeing {
        let e = s.engine.as_ref().unwrap();
        match reference_on(&s.case, m).0 {
            Ok(o) if !compare::differences(e, &o).is_empty() => n[0] += 1,
            Ok(_) => {}
            Err(_) => n[1] += 1,
        }
    }
    for r in recs {
        match reference_on_recording(&r.seed, &r.config, &r.recording, m).0 {
            Ok(o) if !compare::differences(&r.report, &o).is_empty() => n[2] += 1,
            Ok(_) => {}
            Err(_) => n[3] += 1,
        }
    }
    n
}

/// Each mutation of the reference (one documented rule turned around) must be caught by a
/// difference from the engine on at least one case where the reference as written agrees.
/// A mutated reference that refuses a case, or asks a recording for what it lacks, is counted
/// apart: that is not a difference the comparison found.
#[test]
fn every_mutation_is_caught_by_a_difference() {
    let corpus = synthetic();
    let (recs, _) = recordings();
    let agreeing: Vec<&Synthetic> = corpus
        .iter()
        .filter(
            |s| match (&s.engine, reference_on(&s.case, &Muts::NONE).0) {
                (Ok(e), Ok(o)) => compare::differences(e, &o).is_empty(),
                _ => false,
            },
        )
        .collect();
    let recs: Vec<&Recorded> = recs
        .iter()
        .filter(
            |r| match reference_on_recording(&r.seed, &r.config, &r.recording, &Muts::NONE).0 {
                Ok(o) => compare::differences(&r.report, &o).is_empty(),
                Err(_) => false,
            },
        )
        .collect();
    // One thread per mutation: the reference is pure computation over shared data.
    let results: Vec<(&str, [u32; 4])> = std::thread::scope(|scope| {
        let handles: Vec<_> = Muts::ALL
            .iter()
            .map(|(name, m)| {
                let (agreeing, recs) = (&agreeing, &recs);
                scope.spawn(move || (*name, mutation_counts(m, agreeing, recs)))
            })
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    });
    let mut lines = Vec::new();
    let mut uncaught = Vec::new();
    for (name, [by_difference, only_by_failure, rec_difference, rec_failure]) in results {
        lines.push(format!(
            "  {name}: caught by a difference in {by_difference} synthetic cases and {rec_difference} recordings; \
             only by a failure in {only_by_failure} synthetic cases and {rec_failure} recordings"
        ));
        if by_difference + rec_difference == 0 {
            uncaught.push(name);
        }
    }
    eprintln!(
        "mutations ({} synthetic cases and {} recordings where the reference agrees):\n{}",
        agreeing.len(),
        recs.len(),
        lines.join("\n")
    );
    assert!(
        uncaught.is_empty(),
        "mutations no comparison difference caught: {uncaught:?}"
    );
}

/// `CT_REFERENCE_DUMP=<case>`: print one synthetic case (graph, seed, settings) and both
/// reports, to study a difference.
#[test]
fn dump_a_synthetic_case() {
    let Some(i) = std::env::var("CT_REFERENCE_DUMP")
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
    else {
        return;
    };
    let case = generator::case(i, SYNTHETIC_SEED);
    let rt = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let engine = rt.block_on(engine_on(&case));
    let (ours, _) = reference_on(&case, &Muts::NONE);
    eprintln!("case {i}: {}", case.name);
    eprintln!("seed {:?}", case.seed);
    eprintln!("config {}", serde_json::to_string(&case.config).unwrap());
    for t in case.txs.values() {
        eprintln!(
            "tx {} block {:?} in [{}] out [{}]{}",
            &t.txid[..8],
            t.block.as_ref().map(|b| b.height),
            t.inputs
                .iter()
                .map(|i| format!(
                    "{}:{} {} {}",
                    i.prev_txid
                        .as_deref()
                        .map(|p| &p[..8])
                        .unwrap_or("coinbase"),
                    i.prev_vout,
                    i.address
                        .as_ref()
                        .map(|a| &a.as_str()[a.as_str().len() - 5..])
                        .unwrap_or("-"),
                    i.value
                ))
                .collect::<Vec<_>>()
                .join(", "),
            t.outputs
                .iter()
                .map(|o| format!(
                    "{} {} {:?}",
                    o.address
                        .as_ref()
                        .map(|a| &a.as_str()[a.as_str().len() - 5..])
                        .unwrap_or("-"),
                    o.value,
                    o.script_type
                ))
                .collect::<Vec<_>>()
                .join(", "),
            if case
                .replay
                .as_ref()
                .is_some_and(|r| !r.txs.contains_key(&t.txid))
            {
                " (missing)"
            } else {
                ""
            }
        );
        if let Some(ws) = t.inputs.first().and_then(|i| i.witness_script.as_ref()) {
            eprintln!(
                "   witness {ws} locktime {:#x} sequence {:#x}",
                t.locktime, t.inputs[0].sequence
            );
        }
    }
    let show_one = |name: &str, r: Result<&TraceReport, String>| match r {
        Ok(r) => eprintln!(
            "{name}: {}",
            serde_json::to_string_pretty(&compare::view(r)).unwrap()
        ),
        Err(e) => eprintln!("{name}: refused: {e}"),
    };
    show_one("engine", engine.as_ref().map_err(|e| format!("{e:?}")));
    if let Ok(r) = &engine {
        for (i, l) in r.leads.iter().enumerate() {
            if let ct_core::Claim::Inference { evidence, .. } = &l.claim {
                eprintln!("engine lead {i} evidence: {evidence:?}");
            }
        }
    }
    show_one("reference", ours.as_ref().map_err(|e| e.to_string()));
}
