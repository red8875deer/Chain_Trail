//! The measured error rates (ADR-0035 Part B), recomputed offline from the committed corpus
//! (`tests/error_rates/`, built by `examples/error_rates.rs`, sources in its `SOURCES.md`) with
//! the heuristics and the engine being shipped, labels off.
//!
//! Fails unless `docs/TRACING.md`'s `## Measured error rates` section is exactly what this
//! renders (`CT_WRITE_ERROR_RATES=1` writes it), when a row's errors are above or its decided
//! cases below `baseline.json` without an accepted ADR that allows those counts for that row
//! (B.5), when a member of a truth source's population is neither a case nor left out with a
//! reason, and when the corpus has grown past its size limit.

#[path = "error_rates/corpus.rs"]
mod corpus;

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use corpus::*;
use ct_heuristics::account::{
    ACCOUNT_SERVICE_HIGH, ACCOUNT_SERVICE_MEDIUM, contract_wallet, service_from_account,
};
use ct_heuristics::btc::service::{
    SERVICE_HIGH_SPENDS, SERVICE_HIGH_TXS, SERVICE_MEDIUM_SPENDS, SERVICE_MEDIUM_TXS,
};
use ct_heuristics::btc::shape::{
    BATCH_MIN_OUTPUTS, BATCH_SERVICE_OUTPUTS, CONSOLIDATION_MIN_INPUTS,
    CONSOLIDATION_SERVICE_INPUTS, SPEND_INPUTS_PER_RECIPIENT,
};
use ct_heuristics::btc::{TxShape, classify, service_from_summary};
use ct_trace::testing::Replay;
use ct_trace::{NoLabels, TraceConfig, trace_bitcoin};
use serde::Deserialize;

const HEADING: &str = "## Measured error rates";
const WRITE_ENV: &str = "CT_WRITE_ERROR_RATES";

/// ADR-0035 B.3: a rate is printed only with at least this many cases ...
const MIN_CASES: usize = 35;
/// ... from at least this many independent entities ...
const MIN_ENTITIES: usize = 5;
/// ... none of which supplies more than this share (numerator, denominator) of them.
const MAX_ENTITY_SHARE: (usize, usize) = (1, 4);
/// The 97.5% point of the standard normal distribution (two-sided 95% interval).
const Z95: f64 = 1.959_963_984_540_054;

/// Cases drawn from the Wasabi rounds (ADR-0035 B.2).
const WASABI_SAMPLE: usize = 400;
/// The complaints and the number of Defendant Properties their Attachment A lists.
const COURT_DOCUMENTS: [(&str, u32); 2] = [("1:20-cv-00606", 113), ("1:20-cv-02396", 280)];

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

// ---- Rows ----

struct Row {
    id: &'static str,
    title: String,
    decision: String,
    level: String,
    question: String,
    cases: String,
    truth: String,
    result: String,
    errors: usize,
    n: usize,
    /// Cases per entity, counting apart what may be one (the upper bound).
    entities: BTreeMap<String, usize>,
    /// Cases per entity, counting as one what may be one (the lower bound, which the printing
    /// rule uses).
    independent: BTreeMap<String, usize>,
    entity_note: String,
    not_covered: String,
}

impl Row {
    /// The entity count as printed: one number, or the lower and upper bounds.
    fn entity_count(&self) -> String {
        let (lo, hi) = (self.independent.len(), self.entities.len());
        if lo == hi {
            lo.to_string()
        } else {
            format!("{lo}–{hi}")
        }
    }
}

/// Wilson score interval for `k` of `n` at 95%.
fn wilson(k: usize, n: usize) -> (f64, f64) {
    let n = n as f64;
    let p = k as f64 / n;
    let z2 = Z95 * Z95;
    let denom = 1.0 + z2 / n;
    let centre = (p + z2 / (2.0 * n)) / denom;
    let half = Z95 * (p * (1.0 - p) / n + z2 / (4.0 * n * n)).sqrt() / denom;
    // At 0 and n the bound is exactly 0 or 1 (the arithmetic leaves a rounding error).
    let lo = if k == 0 { 0.0 } else { centre - half };
    let hi = if k as f64 == n { 1.0 } else { centre + half };
    (lo, hi)
}

/// The rate and its interval when the printing rule allows one; otherwise why not.
fn rate(row: &Row) -> String {
    let mut why = Vec::new();
    if row.n < MIN_CASES {
        why.push(format!("{} cases, fewer than {MIN_CASES}", row.n));
    }
    // Entities as a lower bound: what may be one entity counts as one.
    let lo = row.independent.len();
    if lo < MIN_ENTITIES {
        why.push(format!(
            "{} independent {}{}, fewer than {MIN_ENTITIES}",
            if lo == row.entities.len() {
                lo.to_string()
            } else {
                format!("at least {lo}")
            },
            if lo == 1 { "entity" } else { "entities" },
            if lo == row.entities.len() {
                ""
            } else {
                " (counting as one what may be one)"
            }
        ));
    }
    if let Some((name, &m)) = row.independent.iter().max_by_key(|(name, m)| (**m, *name))
        && m * MAX_ENTITY_SHARE.1 > row.n * MAX_ENTITY_SHARE.0
        && lo > 1
    {
        why.push(format!(
            "{name}: {m} of the {} cases, more than a quarter from one entity",
            row.n
        ));
    }
    if why.is_empty() && row.n > 0 {
        let (lo, hi) = wilson(row.errors, row.n);
        format!(
            "{:.1}% errors (95% Wilson interval {:.1}–{:.1}%).",
            100.0 * row.errors as f64 / row.n as f64,
            100.0 * lo,
            100.0 * hi
        )
    } else {
        format!("none printed: {}.", why.join("; "))
    }
}

fn thousands(v: u64) -> String {
    let s = v.to_string();
    let mut out = String::new();
    for (k, ch) in s.chars().enumerate() {
        if k > 0 && (s.len() - k).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

fn date(unix: u64) -> String {
    ct_core::time::format_utc(unix)[..10].to_string()
}

fn count_list(m: &BTreeMap<String, usize>) -> String {
    m.iter()
        .map(|(k, v)| format!("{k}: {v}"))
        .collect::<Vec<_>>()
        .join("; ")
}

fn reasons(list: &[&Exclusion]) -> String {
    let mut by: BTreeMap<&str, usize> = BTreeMap::new();
    for e in list {
        *by.entry(e.reason.as_str()).or_default() += 1;
    }
    by.iter()
        .map(|(r, n)| format!("{n}: {r}"))
        .collect::<Vec<_>>()
        .join("; ")
}

// ---- CoinJoin detection: Wasabi 1.x rounds ----

fn wasabi_row(c: &WasabiCorpus, failures: &mut Vec<String>) -> Row {
    // Completeness: the drawn transactions are exactly the first ones of the population in
    // draw order, each admitted or left out with a reason, until the sample was full.
    let ids: BTreeSet<&str> = c.sources.iter().map(|s| s.id.as_str()).collect();
    for f in &c.fee_addresses {
        if !ids.contains(f.source.as_str()) {
            failures.push(format!("wasabi: {} cites no source file", f.address));
        }
    }
    let fee: BTreeSet<&str> = c.fee_addresses.iter().map(|f| f.address.as_str()).collect();
    let mut order: Vec<&str> = c
        .population
        .iter()
        .filter(|h| h.pays)
        .map(|h| h.txid.as_str())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    order.sort_by_key(|t| draw_order("wasabi", t));
    let drawn: Vec<&str> = c.drawn.iter().map(|d| d.txid.as_str()).collect();
    if order.len() < drawn.len() || order[..drawn.len()] != drawn[..] {
        failures.push(
            "wasabi: the drawn transactions are not the population's first in draw order".into(),
        );
    }
    let admitted: Vec<&str> = c
        .drawn
        .iter()
        .filter(|d| d.excluded.is_none())
        .map(|d| d.txid.as_str())
        .collect();
    if c.sample_size != WASABI_SAMPLE {
        failures.push(format!(
            "wasabi: a sample of {}, ADR-0035 sets {WASABI_SAMPLE}",
            c.sample_size
        ));
    }
    if admitted.len() != c.sample_size.min(order.len()) {
        failures.push(format!(
            "wasabi: {} admitted, the sample is {}",
            admitted.len(),
            c.sample_size
        ));
    }
    if admitted.iter().copied().collect::<BTreeSet<_>>()
        != c.txs.keys().map(|k| k.as_str()).collect::<BTreeSet<_>>()
    {
        failures.push("wasabi: the stored transactions are not the admitted ones".into());
    }

    let mut classified: BTreeMap<String, usize> = BTreeMap::new();
    let mut missed: Vec<(String, String)> = Vec::new();
    let (mut first, mut last) = (u64::MAX, 0);
    for txid in &admitted {
        let Some(ctx) = c.txs.get(*txid) else {
            continue;
        };
        let tx = expand(ctx);
        if !tx
            .outputs
            .iter()
            .any(|o| o.address.as_ref().is_some_and(|a| fee.contains(a.as_str())))
        {
            failures.push(format!("wasabi: {txid} does not pay a fee address"));
        }
        if let Some(b) = &tx.block {
            first = first.min(b.time);
            last = last.max(b.time);
        }
        match classify(&tx) {
            TxShape::CoinJoin(info) => {
                *classified
                    .entry(format!("{}, {}", info.kind.label(), info.confidence))
                    .or_default() += 1;
            }
            other => missed.push((txid.to_string(), other.describe())),
        }
    }

    let mut per_address = Vec::new();
    for f in &c.fee_addresses {
        let paying: Vec<&HistoryTx> = c
            .population
            .iter()
            .filter(|h| h.pays && h.address == f.address)
            .collect();
        let lo = paying.iter().map(|h| h.height).min().unwrap_or(0);
        let hi = paying.iter().map(|h| h.height).max().unwrap_or(0);
        per_address.push(format!(
            "{} to `{}` (blocks {}–{}; named in releases {})",
            thousands(paying.len() as u64),
            f.address,
            thousands(lo),
            thousands(hi),
            f.releases
        ));
    }
    // Cases paying an address before the earliest release read that names it.
    let mut early = Vec::new();
    for f in &c.fee_addresses {
        let Some(named) = c.sources.iter().find(|s| s.id == f.source) else {
            continue;
        };
        let dates: Vec<String> = admitted
            .iter()
            .filter_map(|t| c.txs.get(*t))
            .map(expand)
            .filter(|tx| {
                tx.outputs
                    .iter()
                    .any(|o| o.address.as_ref().is_some_and(|a| a.as_str() == f.address))
            })
            .filter_map(|tx| tx.block.map(|b| date(b.time)))
            .filter(|d| *d < named.dated)
            .collect();
        if let Some(first) = dates.iter().min() {
            let lowest = c
                .population
                .iter()
                .filter(|h| h.pays && h.address == f.address)
                .map(|h| h.height)
                .min()
                .unwrap_or(0);
            early.push(format!(
                " The address `{}` was paid from block {} on: {} of the admitted transactions \
                 paying it (from {first}) are dated before {} ({}), the earliest release read \
                 that names it, and no file read names it for those dates.",
                f.address,
                thousands(lowest),
                dates.len(),
                f.releases.split(" (").next().unwrap_or(&f.releases),
                named.dated
            ));
        }
    }
    let population = order.len();
    let other_history = c.population.iter().filter(|h| !h.pays).count();
    let left_out: Vec<Exclusion> = c
        .drawn
        .iter()
        .filter_map(|d| {
            d.excluded.as_ref().map(|r| Exclusion {
                key: d.txid.clone(),
                reason: r.clone(),
            })
        })
        .collect();
    let left_out_text = if left_out.is_empty() {
        "none was left out".to_string()
    } else {
        format!(
            "{} drawn were left out ({})",
            left_out.len(),
            reasons(&left_out.iter().collect::<Vec<_>>())
        )
    };
    let missed_text = if missed.is_empty() {
        "none".to_string()
    } else {
        let shown: Vec<String> = missed
            .iter()
            .take(10)
            .map(|(t, why)| format!("`{t}` ({why})"))
            .collect();
        let more = missed.len().saturating_sub(10);
        if more > 0 {
            format!("{}, and {more} more (in the corpus)", shown.join(", "))
        } else {
            shown.join(", ")
        }
    };
    let n = admitted.len();
    Row {
        id: "coinjoin-wasabi-1x",
        title: "CoinJoin detection: Wasabi 1.x coordinator rounds (the family the rule was tuned \
                on)"
        .into(),
        decision: "whether a transaction is a CoinJoin (§3.3; `classify`, which the engine \
                   applies to every transaction it reaches). Forward, a CoinJoin of any level \
                   ends the branch at a mixer lead (\"Likely mixed in …\"). An error leaves a \
                   round to its other readings (§3.3a): a batch payout or a sweep becomes a \
                   \"Likely service\" lead, anything else is followed as one owner's payment, \
                   into other participants' coins."
            .into(),
        level: "any: a CoinJoin of any level ends a forward branch (§3.3 gives Generic Medium, \
                High with 5 or more equal outputs); the counts per kind and level are under \
                Result."
            .into(),
        question: "is a transaction that pays the Wasabi 1.x coordinator's fee address \
                   classified as a CoinJoin? Anything else is an error (a Whirlpool Tx0 too)."
            .into(),
        cases: format!(
            "one case is one transaction. Population: every confirmed transaction with an \
             output to one of the coordinator's two fee addresses, {} in all: {}; read {}. \
             Drawn in the order of SHA-256(\"chaintrail/error-rates/v1/wasabi/\" + txid) until \
             {} were admitted; {}. The admitted transactions were confirmed from {} to {}. The \
             population starts before the v1.0 tag (2018-10-31): the first address was paid \
             from block {} on, and release v0.7.0 (2018-07-09), the earliest read, already \
             names it.{} The addresses' histories hold {} more transactions, which spend from a \
             fee address without paying one: not rounds by this source, and not in the \
             population.",
            thousands(population as u64),
            per_address.join("; "),
            c.read,
            c.sample_size,
            left_out_text,
            date(first),
            date(last),
            thousands(
                c.population
                    .iter()
                    .filter(|h| h.pays)
                    .map(|h| h.height)
                    .min()
                    .unwrap_or(0)
            ),
            early.concat(),
            thousands(other_history as u64)
        ),
        truth: "Wasabi's own source code (zkSNACKs/WalletWasabi, MIT, pinned files in \
                `SOURCES.md`): `Constants.cs` names the coordinator's address \
                (`GetCoordinatorAddress`), and the round code (`CcjRound.cs` at v0.7.0, v1.0, \
                v1.1.6 and v1.1.9) pays the coordinator's fee to it in every round whose fee is \
                above 0.0003 BTC, together with any denomination output a participant failed to \
                claim. Limits: the source says rounds pay that address, not that only rounds do \
                (anyone can pay it; a miss below may be such a payment and is listed so it can \
                be checked); rounds with a smaller fee and nothing unclaimed pay nothing there \
                and are not in the population. Independent of the rule's inputs: the CoinJoin \
                rule reads output values and counts and input addresses, never this address, \
                and labels are off. Not held out: the generic rule's Wasabi 1.x clause (several \
                groups of equal outputs count as mixed outputs, §3.3) was added (commit \
                62e3626, 2026-11-27) after a Wasabi 1.x round paying the first address was read \
                as a batch payout, so this row checks the rule on the family it was tuned on: \
                it is a regression check, not a held-out error rate (ADR-0035 B.6). With that \
                clause reverted (`n_out <= 2 * equal_count + 1`), 187 of these 400 are missed, \
                each read as a batch payout (measured 2026-12-10)."
            .into(),
        result: format!(
            "{} of {n} not classified as a CoinJoin. Classified: {}. Missed: {}.",
            missed.len(),
            if classified.is_empty() {
                "none".to_string()
            } else {
                count_list(&classified)
            },
            missed_text
        ),
        errors: missed.len(),
        n,
        entities: BTreeMap::from([("the Wasabi 1.x coordinator".to_string(), n)]),
        independent: BTreeMap::from([("the Wasabi 1.x coordinator".to_string(), n)]),
        entity_note: "one coordinator and one implementation, so the cases are not \
                      independent of each other."
            .into(),
        not_covered: "Wasabi 2.x (WabiSabi), Whirlpool, JoinMarket and any other \
                      implementation; Wasabi 1.x rounds of release v1.1.11 (April 2020) and \
                      later, which pay a new address each round derived from an extended \
                      public key (v1.1.11's and v1.1.13.1's constants and round code pinned); \
                      rounds that paid no fee to \
                      the address; how other families fare under a rule tuned on this one; and \
                      false positives, ordinary transactions taken for CoinJoins (see Not \
                      measured)."
            .into(),
    }
}

// ---- Service stops at court-documented addresses ----

/// Addresses a complaint says one holder (or two together) maintained, at whichever
/// exchanges: not entities for the service-stop rows (the exchange spends a deposit, not its
/// holder), but the cases cluster by them too (document, first and last DP, the paragraph).
/// (document, the DP ranges, the paragraph's words)
type Holder = (&'static str, &'static [(u32, u32)], &'static str);
const HOLDERS: &[Holder] = &[
    (
        "1:20-cv-00606",
        &[(55, 62), (65, 80), (83, 84)],
        "¶98: two individuals the complaint names \"maintained\" DP55–62, 65–80 and 83–84, at \
         VCE5–8",
    ),
    (
        "1:20-cv-00606",
        &[(98, 112)],
        "¶41: the account at VCE2 (DP112) \"was linked to the account at VCE4\" (DP98–111)",
    ),
];

/// Rules added to the engine from 1:20-cv-00606 (commit e302ee1, 2026-11-28); what turning each
/// off did to the court rows is in the rows' texts (measured 2026-12-10, one at a time, the
/// corpus replayed with the rule off in a copy of the engine).
const TUNED_ON_00606: &str = "rules were added to the engine from 1:20-cv-00606 (commit \
     e302ee1, 2026-11-28): the service-spend clause (a spend of many addresses to a few \
     recipients is a sweep, §3.3a; its test transaction `dd35bce5…` is the one that spent the \
     2nd transfer ¶44 documents into DP68), the regathering rule (§3.3a, made for the \
     subjects' own 79-address transfer to Address B), the listed-holder rule (labels, off \
     here) and peel-chain steps outside the hop limit and the budget (§3.4); the golden cases \
     `lazarus-2018-peel-chain` and `lazarus-2018-regather` (§7) hold transactions paying \
     DP57–61, 68 and 69";

/// The account row's counts when the rules below were turned off one at a time (measured
/// 2026-12-10): the statement holds only for that corpus, so the test fails when the row's
/// counts change and the rules must be turned off again.
const MEASURED_WITHOUT_RULES: (usize, usize) = (27, 37);

/// What turning off each rule added from 1:20-cv-00606 did to the account row: measured (the
/// rule turned off in a copy of the engine, the corpus replayed) where the corpus can show it,
/// and counted from the corpus where it cannot (stops that rest on the service-spend clause).
fn without_rules_00606(
    decided: &[&CourtOutcome],
    errors: usize,
    transfers: &[CourtOutcome],
    failures: &mut Vec<String>,
) -> String {
    if (errors, decided.len()) != MEASURED_WITHOUT_RULES {
        failures.push(format!(
            "service-stop-court-accounts: {errors} errors of {} where the rules added from \
             1:20-cv-00606 were turned off at {} of {}: turn them off again and update the \
             statement (`without_rules_00606`)",
            decided.len(),
            MEASURED_WITHOUT_RULES.0,
            MEASURED_WITHOUT_RULES.1
        ));
    }
    let n = decided.len();
    let case_stops = decided.iter().filter(|o| stopped(o)).count();
    let case_clause = decided.iter().filter(|o| by_spend_clause(o)).count();
    let transfer_stops = transfers.iter().filter(|o| stopped(o)).count();
    let transfer_clause = transfers.iter().filter(|o| by_spend_clause(o)).count();
    let cases = match case_clause {
        0 => format!(
            "none of the row's {case_stops} stops rests on it alone, so without it the row \
             would still count {errors} errors of {n}"
        ),
        k => format!(
            "{k} of the row's {case_stops} stops {} on it alone (S is a sweep only by the \
             clause), so without it the row would count {} errors of {n}",
            if k == 1 { "rests" } else { "rest" },
            errors + k
        ),
    };
    let others = match transfer_clause {
        _ if transfer_stops == 0 => String::new(),
        0 => format!(
            " None of the {transfer_stops} stops among the other documented transfers rests on \
             it alone."
        ),
        k => format!(
            " {} among the other documented transfers {} on it alone (S is a sweep only by \
             the clause; marked below): without it, S has no service shape there, and the \
             trace would not stop at S.",
            if k == transfer_stops {
                format!("All {k} stops")
            } else {
                format!("{k} of the {transfer_stops} stops")
            },
            if k == 1 { "rests" } else { "rest" }
        ),
    };
    format!(
        "Turned off one at a time (measured 2026-12-10, the corpus replayed): the regathering \
         rule and the peel-chain exemption change no case, no documented transfer and no \
         receipt count below. Without the service-spend clause, the 33 cases that can still be \
         replayed decide as here (10 stops, 23 errors); 4 (DP57, 58, 72, 104), errors here, \
         and the 7 other documented transfers paid to DP68's address cannot be replayed (the \
         engine then reads more than the corpus holds); DP59's other transfer decides as here. \
         The clause only adds sweeps, so removing it cannot add a stop, and {cases}.{others}"
    )
}

/// The built-in packs that come from OFAC's sanctions lists.
const SANCTION_PACKS: [&str; 2] = ["ofac-sdn", "gs-lazarus-ofac"];

struct CourtOutcome<'a> {
    property: &'a Property,
    case: &'a CourtCase,
    decided: AtAddress,
    spending: Vec<String>,
    /// Followed on, and stopped at a busy wallet the next transaction paid.
    busy_next: bool,
    /// The spending transaction S also spends from the address the trace starts at, where
    /// the engine never stops by shape (§2).
    start_in_spend: bool,
    /// The largest of S's distinct input addresses, output addresses, and outputs of one
    /// value (over every S, when the address's coins were spent in several).
    spend_inputs: usize,
    spend_outputs: usize,
    spend_equal: usize,
    /// How S reads (§3.3, §3.3a), and the note on the edge out of the address.
    spend_shape: Option<TxShape>,
    note: Option<String>,
    /// The address's counts (transactions, spent outputs) as the trace read them.
    counts: Option<(u64, u64)>,
    /// The spending transactions themselves.
    spends: Vec<ct_core::UtxoTx>,
}

/// The largest number of spendable outputs that share one value.
fn equal_outputs(tx: &ct_core::UtxoTx) -> usize {
    let mut by: BTreeMap<u64, usize> = BTreeMap::new();
    for o in tx
        .outputs
        .iter()
        .filter(|o| o.script_type.is_spendable() && o.value > 0)
    {
        *by.entry(o.value).or_default() += 1;
    }
    by.values().copied().max().unwrap_or(0)
}

/// The court cases' outcomes, and those of the other documented transfers, each recomputed
/// from the corpus with the engine being shipped.
struct CourtOutcomes<'a> {
    cases: Vec<CourtOutcome<'a>>,
    transfers: Vec<CourtOutcome<'a>>,
}

async fn court_outcomes<'a>(c: &'a CourtCorpus, failures: &mut Vec<String>) -> CourtOutcomes<'a> {
    // Completeness: every Defendant Property of both documents, numbered 1 to the count
    // Attachment A lists, is a case or left out with a reason, once.
    for (doc, count) in COURT_DOCUMENTS {
        let dps: Vec<u32> = c
            .population
            .iter()
            .filter(|p| p.doc == doc)
            .map(|p| p.dp)
            .collect();
        if dps != (1..=count).collect::<Vec<_>>() {
            failures.push(format!("court: {doc}'s properties are not 1 to {count}"));
        }
        if !c.documents.iter().any(|d| d.id == doc) {
            failures.push(format!("court: {doc} is not among the documents"));
        }
    }
    let cases: BTreeMap<String, &CourtCase> = c.cases.iter().map(|k| (k.key(), k)).collect();
    let excluded: BTreeMap<&str, &Exclusion> =
        c.excluded.iter().map(|e| (e.key.as_str(), e)).collect();
    if cases.len() != c.cases.len() || excluded.len() != c.excluded.len() {
        failures.push("court: a property is listed twice".into());
    }
    for p in &c.population {
        let k = p.key();
        match (cases.get(&k), excluded.get(k.as_str())) {
            (Some(case), None) => {
                if p.address.as_deref() != Some(case.address.as_str())
                    || !matches!(p.class.as_deref(), Some("account" | "own"))
                {
                    failures.push(format!("court: {k}'s case is not its address"));
                }
            }
            (None, Some(_)) => {}
            _ => failures.push(format!("court: {k} is not exactly one of case or left out")),
        }
    }
    // Every case is traced as the app traces by default, but for the hop limit: a change to
    // the defaults means the corpus must be read again with them.
    let config = serde_json::to_value(court_config()).unwrap();
    let other: Vec<String> = c
        .cases
        .iter()
        .chain(&c.transfers)
        .filter(|k| serde_json::to_value(&k.config).unwrap() != config)
        .map(|k| k.key())
        .collect();
    if !other.is_empty() {
        failures.push(format!(
            "court: {} cases were traced with other settings than the app's defaults with at \
             most {COURT_MAX_HOPS} hops ({}): rebuild with `cargo run -p ct-verify --example \
             error_rates -- court`",
            other.len(),
            other.join(", ")
        ));
    }
    let mut used_txs = BTreeSet::new();
    let mut used_spends = BTreeSet::new();
    let mut out = CourtOutcomes {
        cases: Vec::new(),
        transfers: Vec::new(),
    };
    for (case, transfer) in c
        .cases
        .iter()
        .map(|k| (k, false))
        .chain(c.transfers.iter().map(|k| (k, true)))
    {
        let Some(p) = c.population.iter().find(|p| p.key() == case.key()) else {
            failures.push(format!("court: {} is not in the population", case.key()));
            continue;
        };
        if transfer
            && (case.documented.is_none()
                || p.class.as_deref() != Some("account")
                || p.address.as_deref() != Some(case.address.as_str()))
        {
            failures.push(format!(
                "court: the transfer {} into {} is not a documented transfer into an account \
                 address",
                case.receipt,
                case.key()
            ));
            continue;
        }
        let held = |t: &String| case.own_txs.contains_key(t) || c.pool.txs.contains_key(t);
        let spends_held =
            |t: &String| case.own_outspends.contains_key(t) || c.pool.outspends.contains_key(t);
        if !case.txs.iter().all(held)
            || !case.outspends.iter().all(spends_held)
            || !case.own_txs.keys().all(|t| case.txs.contains(t))
            || !case
                .own_outspends
                .keys()
                .all(|t| case.outspends.contains(t))
            || !case
                .survey
                .iter()
                .flat_map(|r| r.spending.iter())
                .all(|t| c.pool.txs.contains_key(t))
        {
            failures.push(format!("court: {}'s data is not in the corpus", case.key()));
            continue;
        }
        used_txs.extend(
            case.txs
                .iter()
                .filter(|t| !case.own_txs.contains_key(*t))
                .cloned(),
        );
        used_txs.extend(case.survey.iter().flat_map(|r| r.spending.iter()).cloned());
        used_spends.extend(
            case.outspends
                .iter()
                .filter(|t| !case.own_outspends.contains_key(*t))
                .cloned(),
        );
        if let Some(o) = court_outcome(c, p, case, failures).await {
            if transfer {
                out.transfers.push(o);
            } else {
                out.cases.push(o);
            }
        }
    }
    if used_txs.len() != c.pool.txs.len() || used_spends.len() != c.pool.outspends.len() {
        failures.push("court: the pool holds data no case uses".into());
    }
    out
}

/// One case (or documented transfer) traced again from its recording.
async fn court_outcome<'a>(
    c: &'a CourtCorpus,
    p: &'a Property,
    case: &'a CourtCase,
    failures: &mut Vec<String>,
) -> Option<CourtOutcome<'a>> {
    let recording = case.recording(&c.pool);
    // The trace starts at the receipt's largest input, so the receipt is its first
    // transaction and the address is reached one transaction in.
    let start = recording.txs.get(&case.receipt).and_then(seed_of);
    if start.as_ref().map(|(t, v, _)| ct_trace::Seed::Output {
        txid: t.clone(),
        vout: *v,
    }) != Some(case.seed.clone())
    {
        failures.push(format!(
            "court: {} is not traced from its receipt's largest input",
            case.key()
        ));
        return None;
    }
    let replay = Replay::new(recording.clone());
    let report = match trace_bitcoin(
        &replay,
        &NoLabels,
        case.seed.clone(),
        case.config.clone(),
        &mut |_| {},
    )
    .await
    {
        Ok(r) => r,
        Err(e) => {
            failures.push(format!("court: {}: the trace failed: {e}", case.key()));
            return None;
        }
    };
    if !replay.misses().is_empty() {
        failures.push(format!(
            "court: {} (from {}): the engine now reads what the corpus does not hold ({:?}): \
             rebuild it with `cargo run -p ct-verify --example error_rates -- court`",
            case.key(),
            case.receipt,
            replay.misses()
        ));
        return None;
    }
    let spending = spending_of(&recording, &case.receipt, &case.address);
    let decided = at_address(&report, &case.address, &case.receipt, &spending);
    let busy_next = decided == AtAddress::Followed
        && report.leads.iter().any(|l| {
            l.kind == ct_trace::LeadKind::Endpoint
                && l.txid.as_ref().is_some_and(|t| spending.contains(t))
                && matches!(&l.claim, ct_core::Claim::Inference { heuristic, .. }
                    if heuristic == "service.busy_address")
        });
    let start_address = start.and_then(|(_, _, a)| a);
    let spends: Vec<ct_core::UtxoTx> = spending
        .iter()
        .filter_map(|t| recording.txs.get(t).cloned())
        .collect();
    let here =
        |a: &Option<ct_core::Address>| a.as_ref().is_some_and(|a| a.as_str() == case.address);
    Some(CourtOutcome {
        property: p,
        case,
        decided,
        busy_next,
        start_in_spend: spends.iter().any(|s| {
            s.inputs
                .iter()
                .any(|i| i.address.is_some() && i.address == start_address)
        }),
        spend_inputs: spends
            .iter()
            .map(|s| s.input_addresses().len())
            .max()
            .unwrap_or(0),
        spend_outputs: spends
            .iter()
            .map(|s| {
                s.outputs
                    .iter()
                    .filter(|o| o.script_type.is_spendable())
                    .filter_map(|o| o.address.as_ref())
                    .collect::<BTreeSet<_>>()
                    .len()
            })
            .max()
            .unwrap_or(0),
        spend_equal: spends.iter().map(equal_outputs).max().unwrap_or(0),
        spend_shape: spends.first().map(classify),
        note: report
            .flows
            .iter()
            .find(|f| here(&f.from) && spending.contains(&f.txid))
            .and_then(|f| f.note.clone()),
        counts: recording
            .summaries
            .get(&case.address)
            .map(|s| (s.tx_count, s.spent_outputs)),
        spends,
        spending,
    })
}

/// How a followed coin's spending transaction read, for the list of errors.
fn why_followed(o: &CourtOutcome) -> String {
    let stop = TraceConfig::default().stop_confidence;
    let rule = |note: &Option<String>| {
        let n = note.as_deref().unwrap_or("");
        if n.contains("consolidating old coins") {
            "the dormancy rule"
        } else if n.contains("merging mixed coins") {
            "the post-mix rule"
        } else if n.contains("gathering coins it had spread out") {
            "the regathering rule"
        } else {
            "another rule"
        }
    };
    match &o.spend_shape {
        Some(TxShape::Consolidation { confidence, .. }) if *confidence < stop => format!(
            "a sweep of {}–{} input addresses (Low: noted, followed)",
            CONSOLIDATION_MIN_INPUTS,
            CONSOLIDATION_SERVICE_INPUTS - 1
        ),
        Some(TxShape::Consolidation { .. }) => format!(
            "a sweep of {CONSOLIDATION_SERVICE_INPUTS} or more input addresses, followed by {}",
            rule(&o.note)
        ),
        Some(TxShape::BatchPayout { confidence, .. }) if *confidence < stop => format!(
            "a batch payout to {}–{} addresses (Low: noted, followed)",
            BATCH_MIN_OUTPUTS,
            BATCH_SERVICE_OUTPUTS - 1
        ),
        Some(TxShape::BatchPayout { .. }) => {
            format!(
                "a batch payout of Medium or above, followed by {}",
                rule(&o.note)
            )
        }
        Some(TxShape::WhirlpoolTx0(_)) => "a Whirlpool Tx0".into(),
        _ => format!(
            "no service shape (not a sweep: fewer than {CONSOLIDATION_MIN_INPUTS} input \
             addresses, or more than one recipient per {SPEND_INPUTS_PER_RECIPIENT} of them; \
             not a batch payout: fewer than {BATCH_MIN_OUTPUTS} output addresses, or no fewer \
             inputs than output addresses)"
        ),
    }
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

fn dp_list(list: &[&CourtOutcome]) -> String {
    let mut by_doc: BTreeMap<&str, Vec<u32>> = BTreeMap::new();
    for o in list {
        by_doc
            .entry(&o.property.doc)
            .or_default()
            .push(o.property.dp);
    }
    by_doc
        .iter()
        .map(|(doc, dps)| {
            let dps: Vec<String> = dps.iter().map(|d| d.to_string()).collect();
            format!("{doc} DP{}", dps.join(", "))
        })
        .collect::<Vec<_>>()
        .join("; ")
}

/// A transaction id as the section shows it.
fn short(txid: &str) -> String {
    format!("`{}…`", &txid[..txid.len().min(8)])
}

fn dp(o: &CourtOutcome) -> String {
    format!("DP{}", o.property.dp)
}

/// Distinct recipients of a transaction as §3.3a counts them: output addresses, and each
/// spendable output without one.
fn recipients(tx: &ct_core::UtxoTx) -> usize {
    let outs: Vec<_> = tx
        .outputs
        .iter()
        .filter(|o| o.script_type.is_spendable() && o.value > 0)
        .collect();
    outs.iter()
        .filter_map(|o| o.address.as_ref())
        .collect::<BTreeSet<_>>()
        .len()
        + outs.iter().filter(|o| o.address.is_none()).count()
}

/// What the trace did at the address, in a few words.
fn what_happened(o: &CourtOutcome) -> String {
    match &o.decided {
        AtAddress::Service { by, confidence } => format!(
            "stopped ({}, {confidence}{})",
            match *by {
                "busy" => "busy wallet",
                "shape" => "by the shape of S",
                _ => "another rule",
            },
            match &o.spend_shape {
                Some(TxShape::Consolidation {
                    distinct_inputs,
                    recipients,
                    ..
                }) if by_spend_clause(o) => format!(
                    "; a sweep only by the service-spend clause: {distinct_inputs} input \
                     addresses to {recipients} recipients"
                ),
                _ => String::new(),
            }
        ),
        AtAddress::CoinJoin => "taken for a CoinJoin".into(),
        AtAddress::Followed if o.start_in_spend => {
            "not decided (S also spends from the address the trace starts at)".into()
        }
        AtAddress::Followed if o.busy_next => {
            "followed on, then stopped at a busy wallet S paid".into()
        }
        AtAddress::Followed => "followed on".into(),
        AtAddress::AtRest => "unspent".into(),
        AtAddress::NotDecided(why) => format!("not decided ({why})"),
    }
}

fn stopped(o: &CourtOutcome) -> bool {
    matches!(o.decided, AtAddress::Service { .. })
}

/// A stop by S's shape that rests on the service-spend clause alone (§3.3a, added from
/// 1:20-cv-00606): S is a sweep only because the clause counts a spend to more than two
/// recipients as one. Without the clause S has no service shape (it is no batch payout: it has
/// at least 5 input addresses per recipient), so the trace would not stop at S.
fn by_spend_clause(o: &CourtOutcome) -> bool {
    matches!(o.decided, AtAddress::Service { by: "shape", .. })
        && matches!(
            o.spend_shape,
            Some(TxShape::Consolidation { recipients, .. }) if recipients > 2
        )
}

/// The receipt's amount to the address and its block time, as the section shows them.
fn paid(c: &CourtCorpus, o: &CourtOutcome) -> String {
    let rec = o.case.recording(&c.pool);
    let Some(r) = rec.txs.get(&o.case.receipt) else {
        return String::new();
    };
    let sats: u64 = r
        .outputs
        .iter()
        .filter(|x| {
            x.address
                .as_ref()
                .is_some_and(|a| a.as_str() == o.case.address)
        })
        .map(|x| x.value)
        .sum();
    let when = r
        .block
        .as_ref()
        .map(|b| {
            format!(
                ", block of {} UTC",
                &ct_core::time::format_utc(b.time)[..16]
            )
        })
        .unwrap_or_default();
    format!(
        "{}, {} BTC{when}",
        short(&o.case.receipt),
        ct_core::Amount::new(sats as u128, 8)
    )
}

/// The other transfers a complaint documents into the account addresses, traced as a case is.
fn transfers_text(c: &CourtCorpus, cases: &[&CourtOutcome], transfers: &[CourtOutcome]) -> String {
    if transfers.is_empty() {
        return String::new();
    }
    let mut by: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut traced = 0;
    let mut stops = 0;
    let mut by_clause = 0;
    for key in transfers
        .iter()
        .map(|t| t.case.key())
        .collect::<BTreeSet<_>>()
    {
        let first = cases.iter().find(|o| o.case.key() == key);
        let mut list = Vec::new();
        if let Some(f) = first.filter(|f| f.case.documented.is_some()) {
            traced += 1;
            stops += usize::from(stopped(f));
            by_clause += usize::from(by_spend_clause(f));
            list.push(format!(
                "the first, the case ({}): {}",
                paid(c, f),
                what_happened(f)
            ));
        }
        for t in transfers.iter().filter(|t| t.case.key() == key) {
            traced += 1;
            stops += usize::from(stopped(t));
            by_clause += usize::from(by_spend_clause(t));
            list.push(format!(
                "{} ({}): {}",
                t.case.chosen_by,
                paid(c, t),
                what_happened(t)
            ));
        }
        let o = transfers
            .iter()
            .find(|t| t.case.key() == key)
            .expect("listed");
        by.insert(format!("{} {}", o.property.doc, dp(o)), list);
    }
    format!(
        " Other documented transfers: a case is traced from the first transfer the complaint \
         documents into its address; the others, traced the same way from each (not in n), \
         show how much the result depends on the transfer traced: {}. Of these {traced} \
         documented transfers, {stops} stop{}.",
        by.iter()
            .map(|(k, v)| format!("{k}: {}", v.join("; ")))
            .collect::<Vec<_>>()
            .join(". "),
        match by_clause {
            _ if stops == 0 => String::new(),
            0 => ", none only by the service-spend clause".into(),
            n if n == stops => ", all only by the service-spend clause".into(),
            n => format!(", {n} of them only by the service-spend clause"),
        }
    )
}

/// How the spending transactions of each account address's surveyed receipts read by shape.
fn survey_text(c: &CourtCorpus, decided: &[&CourtOutcome], stop: ct_core::Confidence) -> String {
    let mut total = 0;
    let mut left: Vec<Exclusion> = Vec::new();
    let (mut shaped, mut plain, mut joined, mut mixed) = (0, 0, 0, 0);
    let (mut both, mut majority, mut ties, mut addresses, mut busy) = (0, 0, 0, 0, 0);
    for o in decided {
        if o.case.survey.is_empty() {
            continue;
        }
        addresses += 1;
        let is_busy = o
            .case
            .summaries
            .get(&o.case.address)
            .and_then(service_from_summary)
            .is_some_and(|h| h.confidence >= stop);
        busy += usize::from(is_busy);
        let (mut s, mut f) = (0, 0);
        for r in &o.case.survey {
            total += 1;
            if let Some(why) = &r.left_out {
                left.push(Exclusion {
                    key: r.receipt.clone(),
                    reason: why.clone(),
                });
                continue;
            }
            let shapes: Vec<TxShape> = r
                .spending
                .iter()
                .filter_map(|t| c.pool.txs.get(t))
                .map(|t| classify(&expand(t)))
                .collect();
            let stops = shapes
                .iter()
                .filter(|x| x.service_confidence().is_some_and(|k| k >= stop))
                .count();
            if is_busy || (stops == shapes.len() && stops > 0) {
                shaped += 1;
                s += 1;
            } else if shapes.iter().any(|x| matches!(x, TxShape::CoinJoin(_))) {
                joined += 1;
                f += 1;
            } else if stops == 0 {
                plain += 1;
                f += 1;
            } else {
                mixed += 1;
            }
        }
        both += usize::from(s > 0 && f > 0);
        majority += usize::from(s > f);
        ties += usize::from(s == f && s > 0);
    }
    if addresses == 0 {
        return String::new();
    }
    let spent = shaped + plain + joined + mixed;
    let pct = |k: usize| {
        if spent == 0 {
            0.0
        } else {
            100.0 * k as f64 / spent as f64
        }
    };
    let traced_stops = decided.iter().filter(|o| stopped(o)).count();
    format!(
        " Receipts: every receipt among the first {RECEIPTS} of each of the {addresses} \
         addresses that pays it without spending from it (the ones the fixed rule looks at) was \
         read with what spent its coins there, {total} in all{}. Of the {spent} whose coins \
         there were all spent, by the shape of the transaction that spent them alone \
         (`classify`, §3.3a): {shaped} ({:.0}%) a sweep or batch payout of {} or above, which \
         stops{}; {plain} no stop shape{}{}. That is an upper bound on the engine's stops from \
         those receipts: the dormancy, post-mix and regathering rules, not replayed for them, \
         can only follow a sweep on. {both} of the {addresses} addresses have receipts of both \
         kinds; by the majority of its receipts at most {majority} would stop ({ties} \
         {}); the receipts traced here stop at {traced_stops} ({:.0}%). So a case's result is \
         that of the receipt traced, not of the address; the count over the row is what this \
         section measures.",
        if left.is_empty() {
            String::new()
        } else {
            format!(
                " ({} left out: {})",
                left.len(),
                reasons(&left.iter().collect::<Vec<_>>())
            )
        },
        pct(shaped),
        capitalise(&stop.to_string()),
        if busy > 0 {
            format!(
                " (counting every receipt of the {} busy enough to stop by activity)",
                plural(busy, "address", "addresses")
            )
        } else {
            String::new()
        },
        if joined > 0 {
            format!("; {joined} a CoinJoin")
        } else {
            String::new()
        },
        if mixed > 0 {
            format!("; {mixed} spent in several transactions of both kinds")
        } else {
            String::new()
        },
        if ties == 1 { "tie" } else { "ties" },
        100.0 * traced_stops as f64 / decided.len().max(1) as f64
    )
}

/// The receipts the fixed rule looks at (`RECEIPTS_LOOKED_AT` in the builder).
const RECEIPTS: usize = 40;

/// How close the account row's cases came to the thresholds that decided them (§3.3a).
fn account_closeness(decided: &[&CourtOutcome], stop: ct_core::Confidence) -> String {
    let errors: Vec<&&CourtOutcome> = decided.iter().filter(|o| !stopped(o)).collect();
    let stops: Vec<&&CourtOutcome> = decided.iter().filter(|o| stopped(o)).collect();
    let near = |v: usize, threshold: usize| 5 * v >= 4 * threshold;
    let list = |items: Vec<(usize, String)>, threshold: usize| -> Option<String> {
        let best = items.iter().map(|(v, _)| *v).max()?;
        let shown: Vec<String> = items
            .iter()
            .filter(|(v, _)| *v == best || near(*v, threshold))
            .map(|(v, d)| format!("{v} ({d})"))
            .collect();
        Some(shown.join(", "))
    };
    let mut parts = Vec::new();
    let low_sweeps: Vec<(usize, String)> = errors
        .iter()
        .filter_map(|o| match &o.spend_shape {
            Some(TxShape::Consolidation {
                distinct_inputs,
                confidence,
                ..
            }) if *confidence < stop => Some((*distinct_inputs, dp(o))),
            _ => None,
        })
        .collect();
    if let Some(t) = list(low_sweeps, CONSOLIDATION_SERVICE_INPUTS) {
        parts.push(format!(
            "the largest sweeps read as Low had {t} input addresses (a sweep stops from \
             {CONSOLIDATION_SERVICE_INPUTS})"
        ));
    }
    let low_batches: Vec<(usize, String)> = errors
        .iter()
        .filter_map(|o| match &o.spend_shape {
            Some(TxShape::BatchPayout {
                distinct_outputs,
                confidence,
            }) if *confidence < stop => Some((*distinct_outputs, dp(o))),
            _ => None,
        })
        .collect();
    if let Some(t) = list(low_batches, BATCH_SERVICE_OUTPUTS) {
        parts.push(format!(
            "the largest batch payouts read as Low paid {t} addresses (one stops from \
             {BATCH_SERVICE_OUTPUTS})"
        ));
    }
    let spread: Vec<String> = errors
        .iter()
        .filter(|o| matches!(o.spend_shape, Some(TxShape::Simple)))
        .filter_map(|o| {
            let s = o.spends.first()?;
            let i = s.input_addresses().len();
            (i >= CONSOLIDATION_MIN_INPUTS)
                .then(|| format!("{}: {i} to {} recipients", dp(o), recipients(s)))
        })
        .collect();
    if !spread.is_empty() {
        parts.push(format!(
            "S with {CONSOLIDATION_MIN_INPUTS} or more input addresses but too many recipients \
             for a sweep: {} (a spend to more than two recipients is a sweep with at most one \
             recipient per {SPEND_INPUTS_PER_RECIPIENT} input addresses)",
            spread.join(", ")
        ));
    }
    for o in &errors {
        if let (Some(TxShape::Consolidation { confidence, .. }), Some(note)) =
            (&o.spend_shape, &o.note)
            && *confidence >= stop
        {
            let why = note
                .split_once("; ")
                .map(|(_, w)| w)
                .unwrap_or(note)
                .split(": treated")
                .next()
                .unwrap_or(note);
            let rule = why_followed(o)
                .rsplit_once("followed by ")
                .map(|(_, r)| r.to_string())
                .unwrap_or_else(|| "another rule".into());
            parts.push(format!(
                "{}'s sweep was followed by {rule} (\"{why}\"{})",
                dp(o),
                if rule == "the dormancy rule" {
                    "; it holds when more than half of the sampled inputs are that old"
                } else {
                    ""
                }
            ));
        }
    }
    if let Some((o, (t, s))) = errors
        .iter()
        .filter_map(|o| o.counts.map(|c| (o, c)))
        .max_by_key(|(_, c)| *c)
    {
        parts.push(format!(
            "the busiest address had {} transactions and {} spent outputs ({}; a busy wallet \
             needs {} and {})",
            thousands(t),
            thousands(s),
            dp(o),
            thousands(SERVICE_MEDIUM_TXS),
            thousands(SERVICE_MEDIUM_SPENDS)
        ));
    }
    let mut stop_parts = Vec::new();
    if let Some((v, o)) = stops
        .iter()
        .filter_map(|o| match &o.spend_shape {
            Some(TxShape::Consolidation {
                distinct_inputs, ..
            }) => Some((*distinct_inputs, o)),
            _ => None,
        })
        .min_by_key(|(v, _)| *v)
    {
        stop_parts.push(format!(
            "the smallest sweep had {v} input addresses ({})",
            dp(o)
        ));
    }
    if let Some((v, o)) = stops
        .iter()
        .filter_map(|o| match &o.spend_shape {
            Some(TxShape::BatchPayout {
                distinct_outputs, ..
            }) => Some((*distinct_outputs, o)),
            _ => None,
        })
        .min_by_key(|(v, _)| *v)
    {
        stop_parts.push(format!(
            "the smallest batch payout paid {v} addresses ({})",
            dp(o)
        ));
    }
    format!(
        " Closest to a threshold (§3.3a): among the errors, {}.{} A change of a threshold \
         that makes the engine read more than these traces did cannot be replayed from the \
         corpus: the test then asks for a rebuild.",
        if parts.is_empty() {
            "none came near".to_string()
        } else {
            parts.join("; ")
        },
        if stop_parts.is_empty() {
            String::new()
        } else {
            format!(" Among the stops, {}.", stop_parts.join("; "))
        }
    )
}

/// What labels on (the app's default) would change, by the rules of §2 and §3.3a, for the
/// decided cases (not replayed: the corpus holds what the traces read with labels off).
fn labels_on(
    decided: &[&CourtOutcome],
    labels: &ct_labels::LabelIndex,
    stop: ct_core::Confidence,
    positive: bool,
) -> String {
    use ct_core::LabelLookup;
    let individual = |l: &ct_core::Label| {
        l.category == ct_core::EntityCategory::Sanctioned
            && l.note
                .as_deref()
                .is_some_and(|n| n.split(';').any(|p| p.trim() == "Individual"))
    };
    let mut changes = Vec::new();
    for o in decided {
        let Ok(a) = ct_core::Address::parse(ct_core::Chain::Bitcoin, &o.case.address) else {
            continue;
        };
        if let Some(l) = labels.lookup(&a)
            && l.category.is_endpoint()
            && !individual(&l)
            && l.claim.confidence() >= stop
        {
            if !stopped(o) {
                changes.push(format!(
                    "{} would stop at the address by its label ({})",
                    dp(o),
                    l.category.as_str()
                ));
            }
            continue;
        }
        let Some(s) = o.spends.first() else {
            continue;
        };
        let addrs = s.input_addresses();
        let listed: Vec<ct_core::Label> = addrs
            .iter()
            .filter_map(|a| labels.lookup(a))
            .filter(|l| {
                (!l.category.is_endpoint() || individual(l)) && l.claim.confidence() >= stop
            })
            .collect();
        let (n, d) = (listed.len(), addrs.len());
        let best = listed.iter().max_by_key(|l| l.claim.confidence());
        match (&o.spend_shape, best) {
            (
                Some(TxShape::Consolidation {
                    confidence,
                    distinct_inputs,
                    ..
                }),
                Some(l),
            ) if *confidence < stop && individual(l) && n * 2 < d && !stopped(o) => {
                changes.push(format!(
                    "S of {} (a sweep of {distinct_inputs} input addresses, {n} listed as a \
                     sanctioned person's) would be raised to Medium, so the trace would stop \
                     there as that person's deposit unless the dormancy, post-mix or \
                     regathering rule follows it",
                    dp(o)
                ));
            }
            (_, Some(_)) if stopped(o) && n * 2 >= d => {
                changes.push(format!(
                    "S of {} ({n} of its {d} input addresses listed) would be followed as that \
                     wallet's own",
                    dp(o)
                ));
            }
            _ => {}
        }
    }
    format!(
        "With labels on (the app's default), by the rules of §2 (\"Labels during a trace\") and \
         §3.3a (\"Listed holders of deposits\"), not replayed (the corpus holds what the traces \
         read with labels off): {}.",
        if changes.is_empty() {
            format!(
                "no decision here would change ({})",
                if positive {
                    "no error's address or S carries a label that stops it, and no stop's S is \
                     mostly listed addresses"
                } else {
                    "no address or S here carries a label that stops a trace or a listed address"
                }
            )
        } else {
            changes.join("; ")
        }
    )
}

fn court_row(
    c: &CourtCorpus,
    outcomes: &[CourtOutcome],
    transfers: &[CourtOutcome],
    class: &str,
    labels: &ct_labels::LabelIndex,
    failures: &mut Vec<String>,
) -> Row {
    let positive = class == "account";
    let stop = TraceConfig::default().stop_confidence;
    let members: Vec<&Property> = c
        .population
        .iter()
        .filter(|p| p.address.is_some() && p.class.as_deref() == Some(class))
        .collect();
    let left_out: Vec<&Exclusion> = c
        .excluded
        .iter()
        .filter(|e| members.iter().any(|p| p.key() == e.key))
        .collect();
    let mine: Vec<&CourtOutcome> = outcomes
        .iter()
        .filter(|o| o.property.class.as_deref() == Some(class))
        .collect();
    let mut decided: Vec<&CourtOutcome> = Vec::new();
    let mut not_decided: BTreeMap<String, Vec<&CourtOutcome>> = BTreeMap::new();
    let mut stops: BTreeMap<String, usize> = BTreeMap::new();
    let mut others: BTreeMap<String, usize> = BTreeMap::new();
    let mut errors: Vec<&CourtOutcome> = Vec::new();
    let mut error_kinds: BTreeMap<String, usize> = BTreeMap::new();
    for o in &mine {
        match &o.decided {
            AtAddress::NotDecided(why) => {
                let why = match why.as_str() {
                    "HopLimit" => "hop limit reached",
                    "Budget" => "transaction budget used up",
                    other => other,
                };
                not_decided.entry(why.to_string()).or_default().push(o);
                continue;
            }
            AtAddress::AtRest => {
                not_decided.entry("unspent".into()).or_default().push(o);
                continue;
            }
            AtAddress::Followed if o.start_in_spend => {
                not_decided
                    .entry(
                        "the spending transaction also spends from the address the trace starts \
                         at, where no shape is a service stop (§2)"
                            .into(),
                    )
                    .or_default()
                    .push(o);
                continue;
            }
            AtAddress::Service { by, confidence } => {
                let how = match *by {
                    "busy" => "by activity (busy wallet)",
                    "shape" => "by the spending transaction's shape",
                    _ => "by another rule",
                };
                *stops.entry(format!("{how}, {confidence}")).or_default() += 1;
                if !positive {
                    errors.push(o);
                    *error_kinds.entry(format!("a stop {how}")).or_default() += 1;
                }
            }
            AtAddress::CoinJoin => {
                *others.entry("taken for a CoinJoin".into()).or_default() += 1;
                errors.push(o);
                *error_kinds
                    .entry("taken for a CoinJoin".into())
                    .or_default() += 1;
            }
            AtAddress::Followed => {
                let what = if o.busy_next {
                    "followed on, then stopped at a busy wallet the next transaction paid"
                } else {
                    "followed on, no stop in the next transaction"
                };
                *others.entry(what.into()).or_default() += 1;
                if positive {
                    errors.push(o);
                    *error_kinds.entry(why_followed(o)).or_default() += 1;
                }
            }
        }
        decided.push(o);
    }
    let n = decided.len();
    let spends: BTreeSet<&String> = decided.iter().flat_map(|o| o.spending.iter()).collect();

    // Entities: whose conduct the decision is about. For an exchange account, the exchange
    // (its wallet spends the deposit; S is its transaction): the upper bound counts each
    // document's pseudonyms apart, the lower bound counts another document's pseudonyms with
    // the largest group, as they may be the same exchanges. For the defendants' own
    // addresses, the defendants of each complaint, or one actor for both.
    let mut entities: BTreeMap<String, usize> = BTreeMap::new();
    let docs: BTreeSet<&str> = decided.iter().map(|o| o.property.doc.as_str()).collect();
    for o in &decided {
        let p = o.property;
        let who = if positive {
            format!(
                "{} in {}",
                p.entity.as_deref().unwrap_or("an exchange"),
                p.doc
            )
        } else {
            format!("the defendants in {}", p.doc)
        };
        *entities.entry(who).or_default() += 1;
    }
    let mut independent = entities.clone();
    if !positive && !decided.is_empty() {
        independent = BTreeMap::from([("the defendants of the complaints".to_string(), n)]);
    }
    if positive && docs.len() > 1 {
        // A pseudonym in another document may be any exchange of the first: its cases count
        // with the largest group.
        let main = docs.iter().copied().next().unwrap_or_default().to_string();
        let mut merged: BTreeMap<String, usize> = BTreeMap::new();
        let mut rest = 0;
        for (k, v) in independent {
            if k.ends_with(&format!(" in {main}")) {
                merged.insert(k, v);
            } else {
                rest += v;
            }
        }
        if let Some((_, v)) = merged.iter_mut().max_by_key(|(k, v)| (**v, (*k).clone())) {
            *v += rest;
        }
        independent = merged;
    }
    let holders: Vec<String> = HOLDERS
        .iter()
        .map(|(doc, ranges, words)| {
            let k = decided
                .iter()
                .filter(|o| {
                    o.property.doc == *doc
                        && ranges
                            .iter()
                            .any(|(a, b)| (*a..=*b).contains(&o.property.dp))
                })
                .count();
            format!("{words}: {k} of these {n}")
        })
        .collect();

    let by_doc: BTreeMap<String, usize> = members.iter().fold(BTreeMap::new(), |mut m, p| {
        *m.entry(p.doc.clone()).or_default() += 1;
        m
    });
    let traced: Vec<&&CourtOutcome> = mine.iter().collect();
    let documented: Vec<&CourtOutcome> = traced
        .iter()
        .filter(|o| o.case.documented.is_some() && !o.case.chosen_by.starts_with("the fixed rule"))
        .map(|o| **o)
        .collect();
    let documented_unused: Vec<&CourtOutcome> = traced
        .iter()
        .filter(|o| o.case.documented.is_some() && o.case.chosen_by.starts_with("the fixed rule"))
        .map(|o| **o)
        .collect();
    let receipts = if documented.is_empty() && documented_unused.is_empty() {
        format!(
            "R is the fixed rule's for all {}{}",
            plural(traced.len(), "case", "cases"),
            if positive {
                ""
            } else {
                ": the complaints give the time of day and amount of bitcoin transfers only \
                 into exchange accounts (1:20-cv-00606 ¶44); 1:20-cv-02396 ¶42 gives the date \
                 and total of three withdrawals into cluster 1BHnp (\"On or about July 1, \
                 2019\", \"approximately 0.46306721 BTC\"), not the time or which address \
                 received each"
            }
        )
    } else {
        format!(
            "R is the first transfer the complaint documents into the address (its time and \
             amount) for {}{}, and the fixed rule's for {}{}",
            plural(documented.len(), "case", "cases"),
            if documented.is_empty() {
                String::new()
            } else {
                format!(" ({})", dp_list(&documented))
            },
            traced.len() - documented.len(),
            if documented_unused.is_empty() {
                String::new()
            } else {
                format!(
                    ", {} of them because the documented transfer is not among the address's \
                     receipts ({}; the corpus says why)",
                    documented_unused.len(),
                    dp_list(&documented_unused)
                )
            }
        )
    };
    let error_list = if errors.is_empty() {
        String::new()
    } else {
        let kinds: Vec<String> = error_kinds
            .iter()
            .map(|(k, v)| format!("{k}: {v}"))
            .collect();
        format!(
            " Errors: {}. The spending transaction of each error: {}.",
            dp_list(&errors),
            kinds.join("; ")
        )
    };
    let not_decided_text = if not_decided.is_empty() {
        "none".to_string()
    } else {
        not_decided
            .iter()
            .map(|(why, list)| format!("{why}: {} ({})", list.len(), dp_list(list)))
            .collect::<Vec<_>>()
            .join("; ")
    };
    let result = format!(
        "{} of {n}. Stopped at a service: {}. {}: {}.{error_list} Not decided, and not in n: {}. \
         The {n} decided coins were spent in {} distinct transactions (addresses of one wallet \
         are often swept together, so cases are not independent).",
        plural(errors.len(), "error", "errors"),
        if stops.is_empty() {
            "none".into()
        } else {
            count_list(&stops)
        },
        if positive {
            "Not stopped"
        } else {
            "Not stopped (correct)"
        },
        if others.is_empty() {
            "none".into()
        } else {
            count_list(&others)
        },
        not_decided_text,
        spends.len()
    );

    // How close the cases came to a stop rule (§3.3, §3.3a).
    let max_in = decided.iter().map(|o| o.spend_inputs).max().unwrap_or(0);
    let max_out = decided.iter().map(|o| o.spend_outputs).max().unwrap_or(0);
    let max_equal = decided.iter().map(|o| o.spend_equal).max().unwrap_or(0);
    let busiest = decided
        .iter()
        .filter_map(|o| o.counts)
        .max_by_key(|(t, s)| (*t, *s))
        .unwrap_or((0, 0));
    let near = 2 * max_in >= CONSOLIDATION_SERVICE_INPUTS
        || 2 * max_out >= BATCH_SERVICE_OUTPUTS
        || max_equal >= 2
        || decided
            .iter()
            .filter_map(|o| o.counts)
            .any(|(t, s)| 2 * t >= SERVICE_MEDIUM_TXS && 2 * s >= SERVICE_MEDIUM_SPENDS);
    let closeness = format!(
        "the spending transactions had at most {max_in} distinct input addresses (a sweep is \
         noted from {CONSOLIDATION_MIN_INPUTS} and stops from {CONSOLIDATION_SERVICE_INPUTS}), \
         at most {max_out} distinct output addresses (a batch payout is noted from \
         {BATCH_MIN_OUTPUTS} and stops from {BATCH_SERVICE_OUTPUTS}) and {} of one value (a \
         CoinJoin needs 3 or more); the busiest address had {} transactions and {} spent \
         outputs (a busy wallet needs {} and {})",
        if max_equal < 2 {
            "no two outputs".to_string()
        } else {
            format!("at most {max_equal} outputs")
        },
        thousands(busiest.0),
        thousands(busiest.1),
        thousands(SERVICE_MEDIUM_TXS),
        thousands(SERVICE_MEDIUM_SPENDS)
    );

    // Labels (off here): which of the addresses the built-in sanction packs list, and what
    // labels on would change.
    let mut listed: BTreeMap<&str, usize> = BTreeMap::new();
    let mut any_listed = 0;
    for o in &decided {
        let Ok(a) = ct_core::Address::parse(ct_core::Chain::Bitcoin, &o.case.address) else {
            continue;
        };
        let packs: BTreeSet<&str> = labels
            .all(&a)
            .iter()
            .map(|l| l.pack_id.as_str())
            .filter(|p| SANCTION_PACKS.contains(p))
            .collect();
        if !packs.is_empty() {
            any_listed += 1;
        }
        for p in SANCTION_PACKS {
            if packs.contains(p) {
                *listed.entry(p).or_default() += 1;
            }
        }
    }
    let labels_text = format!(
        "{} {}",
        if any_listed == 0 {
            format!(
                "none of the {n} decided addresses is in the built-in sanction packs ({}).",
                SANCTION_PACKS.map(|p| format!("`{p}`")).join(", ")
            )
        } else {
            format!(
                "{any_listed} of the {n} decided addresses are in the built-in sanction packs \
                 ({}), as a sanctioned person's or the Lazarus Group's: with labels on, such an \
                 address is followed through, not stopped by label.",
                SANCTION_PACKS
                    .iter()
                    .map(|p| format!("`{p}`: {}", listed.get(p).copied().unwrap_or(0)))
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        },
        labels_on(&decided, labels, stop, positive)
    );

    let defaults = TraceConfig::default();
    let config = court_config();
    let settings = format!(
        "the app's default settings (`TraceConfig::default()`: a budget of {} transactions, \
         branches under 0.1% of the amount not followed, stops at {} or above, address checks \
         {}, up to {} peel-chain steps outside the budget) except at most {} transactions from \
         the start instead of {}, so that the transaction S that spent the coin is decided; \
         labels off",
        config.max_txs,
        capitalise(&config.stop_confidence.to_string()),
        if config.check_addresses { "on" } else { "off" },
        config
            .max_chain_steps
            .unwrap_or(ct_trace::btc::MAX_CHAIN_TXS),
        config.max_hops,
        defaults.max_hops
    );
    let left_out_text = if left_out.is_empty() {
        "none left out".to_string()
    } else {
        format!("{} left out ({})", left_out.len(), reasons(&left_out))
    };
    let cases = format!(
        "one case is one Bitcoin address in a complaint's Attachment A that the complaint \
         describes as {}. Population: {} such addresses ({}); {}.{} Each is reached one \
         transaction in, as a trace of the funds would reach it, never as the trace's start: \
         the trace starts at the coin a receipt R of the address spends as its largest input, \
         so R is the trace's first transaction and the coin R paid to the address is followed \
         into the transaction S that spent it. {receipts}. The fixed rule takes the oldest of \
         the address's first {RECEIPTS} receipts that pays it without spending from it and \
         whose coin there was spent, preferring one where that coin is R's largest output (the \
         engine follows the largest first). Chain read {}.",
        if positive {
            "an account or deposit address at an exchange"
        } else {
            "the defendants' own, in words of ownership or control (1:20-cv-00606 ¶¶ 88–89: \
             \"illustrate the common ownership\", \"From these 18 clusters, the subjects began \
             to layer\"; 1:20-cv-02396 ¶ 44: \"further illustrating common ownership\")"
        },
        members.len(),
        count_list(&by_doc),
        left_out_text,
        if positive {
            String::new()
        } else {
            let connected = c
                .population
                .iter()
                .filter(|p| p.address.is_some() && p.class.as_deref() == Some("connected"))
                .count();
            format!(
                " Not in the population: {connected} addresses the complaints only connect to \
                 the laundering (\"withdrawn to four BTC clusters\", \"connected via cluster \
                 1LEvp\", \"has transacted with\", \"maintained a balance of BTC traceable to the \
                 theft\"), without saying whose they are: there is no truth for whether a trace \
                 should stop there, so they are left out with that reason."
            )
        },
        c.read
    );
    let question = format!(
        "traced forward with {settings}, does the trace stop at a service at the address: by \
         the address's activity, or by the shape of S? "
    );
    if positive {
        Row {
            id: "service-stop-court-accounts",
            title: "Service stop at exchange accounts named in forfeiture complaints".into(),
            decision: "whether a forward trace stops at a service where coins reach an \
                       exchange account: by the address's activity (busy wallet) or by the \
                       shape of the transaction that spent the coin (sweep, service spend, \
                       batch payout, with the dormancy, post-mix and regathering rules), §3.3a. \
                       An error means the trace follows the exchange's own sweep as if it were \
                       the depositor's next move: the lead is the exchange's next wallet, a \
                       \"Likely service\" one transaction later when that wallet is busy (counted \
                       under Result), otherwise a wallet that looks like the depositor's."
                .into(),
            level: "Medium or High (the engine's stop level; Low is noted and followed). Stops \
                    per rule and level are under Result."
                .into(),
            question: format!(
                "{question}Anything else is an error (followed on, or taken for a CoinJoin)."
            ),
            cases,
            truth: format!(
                "US v. 113 Virtual Currency Accounts (1:20-cv-00606, D.D.C., filed 2 March \
                 2020) and US v. 280 Virtual Currency Accounts (1:20-cv-02396, D.D.C., filed 27 \
                 August 2020), forfeiture complaints that say which Defendant Properties are \
                 accounts at (pseudonymous) exchanges; the corpus quotes the paragraph for each \
                 address. Limits: allegations, not findings; for the account at VCE3 (¶40), as \
                 for those at VCE1 (¶¶38–39, not Bitcoin addresses), they cite \
                 know-your-customer submissions, which only the exchanges hold; they say the \
                 address was an exchange's when the laundered funds arrived, not when a receipt \
                 chosen by the fixed rule did; the exchanges are pseudonyms per document. \
                 Independent of the rules' inputs: the complaints rest on the investigation \
                 (account information, the funds' path), the rules read only activity and \
                 transaction shape. Not held out: {TUNED_ON_00606}. So this row is not a \
                 held-out error rate for those rules (ADR-0035 B.6). {}",
                without_rules_00606(&decided, errors.len(), transfers, failures)
            ),
            result: format!(
                "{result}{}{}{} Labels: {labels_text}",
                transfers_text(c, &decided, transfers),
                survey_text(c, &decided, stop),
                account_closeness(&decided, stop)
            ),
            errors: errors.len(),
            n,
            entities,
            independent,
            entity_note: format!(
                "the exchange whose wallet spends the deposit (S is its transaction), as each \
                 complaint names it (VCE1–VCE12; Exchange 1–13): the upper bound counts each \
                 document's pseudonyms apart; the lower bound, which the printing rule uses, \
                 counts another document's pseudonyms with the largest group, as they may be \
                 the same exchanges. A holder is not an entity here (it decides which coins \
                 reach an address, not how the exchange spends them), but the cases cluster by \
                 holder too ({}), and within one exchange: VCE4's addresses are one account's \
                 (¶36), VCE8's one person's (¶71).",
                holders.join("; ")
            ),
            not_covered: "deposit addresses of other exchanges and other users (these are \
                          accounts launderers for one North Korean group used in 2018–2019); \
                          the complaints' accounts that are not Bitcoin addresses (exchange \
                          account numbers, Ethereum addresses); stops by labels (off; see \
                          Result); whether the stop names the right exchange (it names none: \
                          \"unknown service\"); traces that reach the address after more than \
                          one transaction."
                .into(),
        }
    } else {
        let reach = if near {
            format!(
                "Closest to a stop rule: {closeness}. Some cases came within half of a stop \
                 threshold, so the row can show a wrong stop of those kinds."
            )
        } else {
            format!(
                "Closest to a stop rule: {closeness}. No case came within half of a stop \
                 rule's thresholds (for a busy wallet, of both counts) or had two outputs of one \
                 value, so this row cannot show a wrong stop or a wrong CoinJoin reading: it \
                 shows only that these wallets, traced as here, did not look like services, not \
                 that the rules would not stop at a launderer's larger or busier wallet."
            )
        };
        Row {
            id: "service-stop-court-own",
            title: if near {
                "No service stop at addresses the complaints call the defendants' own".into()
            } else {
                "No service stop at addresses the complaints call the defendants' own (none \
                 came near a stop rule: the row cannot show an error)"
                    .into()
            },
            decision: "the same decision at addresses that are not a service. An error (a \
                       stop, or a CoinJoin reading, which ends the branch too) ends the forward \
                       trace early, at a \"Likely service\" or mixer lead, while the funds are \
                       still in the launderers' hands."
                .into(),
            level: "Medium or High (the engine's stop level); a CoinJoin of any level. Stops \
                    per rule and level are under Result."
                .into(),
            question: format!(
                "{question}A stop is an error, and so is a CoinJoin reading; followed on is not."
            ),
            cases,
            truth: format!(
                "the same complaints, which describe these addresses in words of ownership or \
                 control (quoted per address in the corpus). Limits: allegations, not findings; \
                 the clusters were partly found by common-input ownership (§3.1), which the \
                 service rules do not use, but a cluster can hold an address that was not the \
                 launderers' when the receipt traced here arrived. Not held out: \
                 {TUNED_ON_00606}. Turned off one at a time (measured 2026-12-10, the corpus \
                 replayed), none of the three that act with labels off changes a case here."
            ),
            result: format!("{result} {reach} Labels: {labels_text}"),
            errors: errors.len(),
            n,
            entities,
            independent,
            entity_note: "the defendants of each complaint (upper bound); both complaints \
                          describe laundering for North Korean actors and 1:20-cv-02396 ¶62 \
                          connects its clusters to addresses named in 1:20-cv-00606, so the \
                          lower bound, which the printing rule uses, counts them as one."
                .into(),
            not_covered: "ordinary users' wallets and other launderers' wallets; wallets busy \
                          or sweeping enough to come near a stop rule (see Result); addresses \
                          reached after more than one transaction; stops by labels (off)."
                .into(),
        }
    }
}

// ---- Busy-wallet detection: Bitfinex's list ----

fn bitfinex_rows(c: &BitfinexCorpus, failures: &mut Vec<String>) -> Vec<Row> {
    let mut keys: BTreeMap<String, usize> = BTreeMap::new();
    for k in c
        .cases
        .iter()
        .map(|b| format!("line {}", b.line))
        .chain(c.excluded.iter().map(|e| e.key.clone()))
    {
        *keys.entry(k).or_default() += 1;
    }
    let lines: BTreeSet<String> = c
        .population
        .iter()
        .map(|l| format!("line {}", l.line))
        .collect();
    if keys.values().any(|&v| v != 1) || keys.keys().cloned().collect::<BTreeSet<_>>() != lines {
        failures.push("bitfinex: a line is not exactly one of case or left out".into());
    }
    let stop = TraceConfig::default().stop_confidence;
    let other_chains = c
        .excluded
        .iter()
        .filter(|e| e.reason.starts_with("another chain"))
        .count();
    let rest: Vec<&Exclusion> = c
        .excluded
        .iter()
        .filter(|e| !e.reason.starts_with("another chain"))
        .collect();
    let mut rows = Vec::new();
    for role in ["hot", "cold"] {
        let mine: Vec<&BusyCase> = c.cases.iter().filter(|b| b.role == role).collect();
        let mut errors = 0;
        let mut each = Vec::new();
        for b in &mine {
            let s = &b.summary;
            let hint = service_from_summary(s).filter(|h| h.confidence >= stop);
            let verdict = match &hint {
                Some(h) => format!("busy, {}", h.confidence),
                None => {
                    errors += 1;
                    let level = if service_from_summary(s).is_some() {
                        "below the stop level"
                    } else {
                        "not busy"
                    };
                    level.to_string()
                }
            };
            each.push(format!(
                "`{}` ({}): {} transactions, {} spent outputs: {verdict}",
                b.address,
                b.holds,
                thousands(s.tx_count),
                thousands(s.spent_outputs)
            ));
        }
        let n = mine.len();
        let is_busy =
            |b: &&&BusyCase| service_from_summary(&b.summary).is_some_and(|h| h.confidence >= stop);
        let fewest = mine
            .iter()
            .filter(is_busy)
            .min_by_key(|b| (b.summary.tx_count, b.summary.spent_outputs));
        let most = mine
            .iter()
            .filter(|b| !is_busy(b))
            .max_by_key(|b| (b.summary.tx_count, b.summary.spent_outputs));
        let counts = |b: &BusyCase| {
            format!(
                "{} transactions and {} spent outputs (`{}`)",
                thousands(b.summary.tx_count),
                thousands(b.summary.spent_outputs),
                b.address
            )
        };
        let closest = format!(
            " Closest to the threshold ({} transactions and {} spent outputs for {}): {}.",
            thousands(SERVICE_MEDIUM_TXS),
            thousands(SERVICE_MEDIUM_SPENDS),
            capitalise(&stop.to_string()),
            [
                fewest.map(|b| format!("the least active busy wallet had {}", counts(b))),
                most.map(|b| format!("the most active wallet not busy had {}", counts(b))),
            ]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join("; ")
        );
        rows.push(Row {
            id: if role == "hot" {
                "busy-bitfinex-hot"
            } else {
                "busy-bitfinex-cold"
            },
            title: format!("Busy-wallet detection: Bitfinex's {role} wallets"),
            decision: format!(
                "whether an address's activity marks it as a service (§3.3a busy address: {} \
                 transactions and {} spent outputs for Medium, {} and {} for High). Forward, a \
                 busy address ends the branch at an \"unknown service\" lead; an error lets the \
                 trace go on through the exchange's wallet as if it were the sender's.",
                thousands(SERVICE_MEDIUM_TXS),
                thousands(SERVICE_MEDIUM_SPENDS),
                thousands(SERVICE_HIGH_TXS),
                thousands(SERVICE_HIGH_SPENDS)
            ),
            level: format!(
                "{} or above (the engine's stop level); each case's level is under Result.",
                capitalise(&stop.to_string())
            ),
            question: "do the address's counts over its whole history, as both hosts gave \
                       them, make it busy at the stop level (`service_from_summary`, as the \
                       engine calls it)? Not busy is an error."
                .into(),
            cases: format!(
                "one case is one address that Bitfinex's list marks as a {role} wallet on the \
                 Bitcoin chain (bitcoin or Omni Layer tokens). The list has {} lines: {} are \
                 other chains (Bitcoin Cash, Bitcoin SV, Liquid and others, some with addresses \
                 that look like Bitcoin's){}; the rest are the {} hot and {} cold cases. Counts \
                 read {}.",
                c.population.len(),
                other_chains,
                if rest.is_empty() {
                    String::new()
                } else {
                    format!("; {} left out ({})", rest.len(), reasons(&rest))
                },
                c.cases.iter().filter(|b| b.role == "hot").count(),
                c.cases.iter().filter(|b| b.role == "cold").count(),
                c.read
            ),
            truth: "Bitfinex's own list of its wallets (`wallets.txt` in its public `pub` \
                    repository, commit of 12 December 2022), each line an address and a label \
                    with \"hot\" or \"cold\". Limits: the exchange's own statement, not \
                    audited; as of its date (an address can have been retired since, and the \
                    counts run to the date read); one exchange's practice. Independent of the \
                    rule: the rule reads only the address's counts."
                .into(),
            result: format!(
                "{} of {n}. {}.{closest}",
                plural(errors, "error", "errors"),
                each.join("; ")
            ),
            errors,
            n,
            entities: BTreeMap::from([("Bitfinex".to_string(), n)]),
            independent: BTreeMap::from([("Bitfinex".to_string(), n)]),
            entity_note: "one exchange.".into(),
            not_covered: if role == "hot" {
                "other exchanges' wallets; deposit addresses (the list names none); a wallet's \
                 counts at the time of a traced transfer (the rule uses the whole history to \
                 date, §3.3a)."
                    .into()
            } else {
                "other exchanges' wallets. A cold wallet moves rarely by design, so the rule is \
                 not expected to catch a little-used one: the row shows how often it does."
                    .into()
            },
        });
    }
    rows
}

// ---- Busy-wallet detection on Ethereum and Tron: Bitfinex's list (ADR-0035 B.7) ----

fn chain_name(c: ct_core::Chain) -> &'static str {
    match c {
        ct_core::Chain::Ethereum => "Ethereum",
        ct_core::Chain::Tron => "Tron",
        _ => "another chain",
    }
}

fn account_counts(s: &ct_core::AccountSummary) -> String {
    let n = |v: u64, at_least: bool| {
        format!(
            "{}{}",
            if at_least { "at least " } else { "" },
            thousands(v)
        )
    };
    format!(
        "{} transactions, {} token transfers",
        n(s.tx_count, s.tx_count_at_least),
        n(s.token_transfer_count, s.token_transfer_count_at_least)
    )
}

fn bitfinex_account_rows(c: &AccountBusyCorpus, failures: &mut Vec<String>) -> Vec<Row> {
    let mut keys: BTreeMap<String, usize> = BTreeMap::new();
    for k in c
        .cases
        .iter()
        .map(|b| format!("line {}", b.line))
        .chain(c.excluded.iter().map(|e| e.key.clone()))
    {
        *keys.entry(k).or_default() += 1;
    }
    let lines: BTreeSet<String> = c
        .population
        .iter()
        .map(|l| format!("line {}", l.line))
        .collect();
    if keys.values().any(|&v| v != 1) || keys.keys().cloned().collect::<BTreeSet<_>>() != lines {
        failures.push("bitfinex-accounts: a line is not exactly one of case or left out".into());
    }
    let stop = TraceConfig::default().stop_confidence;
    let bitcoin = c
        .excluded
        .iter()
        .filter(|e| e.reason.starts_with("the Bitcoin chain"))
        .count();
    let other_chains = c
        .excluded
        .iter()
        .filter(|e| e.reason.starts_with("another chain"))
        .count();
    let rest: Vec<&Exclusion> = c
        .excluded
        .iter()
        .filter(|e| {
            !e.reason.starts_with("another chain") && !e.reason.starts_with("the Bitcoin chain")
        })
        .collect();
    let mut rows = Vec::new();
    for role in ["hot", "cold"] {
        let mine: Vec<&AccountBusyCase> = c.cases.iter().filter(|b| b.role == role).collect();
        let mut errors = 0;
        let mut each = Vec::new();
        let mut per_level: BTreeMap<String, usize> = BTreeMap::new();
        for b in &mine {
            let s = &b.summary;
            // As the engine decides at an address it reaches (TRACING.md §4, "Endpoints"): a
            // contract that is not a contract wallet ends the trace as a contract; otherwise
            // the busy rule at the stop level.
            let verdict = if s.is_contract && !contract_wallet(s) {
                *per_level.entry("contract".into()).or_default() += 1;
                "a contract: the trace ends there as \"sent to a contract\", not at a service"
                    .to_string()
            } else {
                match service_from_account(s).filter(|h| h.confidence >= stop) {
                    Some(h) => {
                        *per_level.entry(h.confidence.to_string()).or_default() += 1;
                        format!("busy, {}", h.confidence)
                    }
                    None => {
                        errors += 1;
                        *per_level.entry("not busy".into()).or_default() += 1;
                        if service_from_account(s).is_some() {
                            "below the stop level".to_string()
                        } else {
                            "not busy".to_string()
                        }
                    }
                }
            };
            let checked = if b.notes.is_empty() {
                format!("confirmed by {}", b.checked_by.join(" and "))
            } else {
                format!(
                    "checked against {}, which noted: {}",
                    b.checked_by.join(" and "),
                    b.notes.join("; ")
                )
            };
            // The reader's name is its first source; on Tron the counts come from Tronscan
            // first (`ct_providers::tron_provider`).
            let reader = match b.chain {
                ct_core::Chain::Tron => "Tronscan, or TronGrid where it fails",
                _ => b.read_from.as_str(),
            };
            each.push(format!(
                "`{}` ({}, \"{}\"): {} (read from {reader} at block {}; {checked}): {verdict}",
                b.address,
                chain_name(b.chain),
                b.label,
                account_counts(s),
                thousands(b.tip),
            ));
        }
        let n = mine.len();
        let levels = per_level
            .iter()
            .map(|(k, v)| format!("{k} {v}"))
            .collect::<Vec<_>>()
            .join(", ");
        rows.push(Row {
            id: if role == "hot" {
                "busy-bitfinex-accounts-hot"
            } else {
                "busy-bitfinex-accounts-cold"
            },
            title: format!("Busy-wallet detection on Ethereum and Tron: Bitfinex's {role} wallets"),
            decision: format!(
                "whether an address's activity marks it as a service (§4, busy address: {} \
                 transactions or token transfers, whichever is larger, for Medium, {} for \
                 High). A trace that reaches a busy address ends there at an \"unknown \
                 service\" lead; an error lets it go on through the exchange's wallet as if it \
                 were the sender's. The same counts decide whether a wallet that always pays one \
                 address is a deposit address (§4.1: the destination busy and not a contract), \
                 which this row does not measure.",
                thousands(ACCOUNT_SERVICE_MEDIUM),
                thousands(ACCOUNT_SERVICE_HIGH)
            ),
            level: format!(
                "{} or above (the engine's stop level); each case's level is under Result.",
                capitalise(&stop.to_string())
            ),
            question: "do the address's counts over its whole history, as the app's reader \
                       gave them, make it busy at the stop level (`service_from_account`, as \
                       the engine calls it, after its contract check)? Not busy is an error."
                .into(),
            cases: format!(
                "one case is one address that Bitfinex's list marks as a {role} wallet on \
                 Ethereum (\"ETH/ERC20\": ether and its tokens) or Tron (\"Tron \
                 TRX/TRC10/TRC20\"). The list has {} lines: {} are on the Bitcoin chain \
                 (measured in the Bitcoin rows above), {} are other chains (Ethereum Classic, \
                 Polygon and others, some with addresses that look like Ethereum's){}; the rest \
                 are the {} hot and {} cold cases. Counts read {} through the app's own reader \
                 (Alchemy on Ethereum, Tronscan and TronGrid on Tron) and checked by \"Verify \
                 facts\" against another operator (Ethereum: Infura's and publicnode's nodes, \
                 whose nonce counts only the transactions an address sent; Tron: TronGrid's \
                 lists, and Tronscan's): a case is admitted only when nothing contradicts \
                 the reader, and what could not be confirmed is listed with it.",
                c.population.len(),
                bitcoin,
                other_chains,
                if rest.is_empty() {
                    String::new()
                } else {
                    format!("; {} left out ({})", rest.len(), reasons(&rest))
                },
                c.cases.iter().filter(|b| b.role == "hot").count(),
                c.cases.iter().filter(|b| b.role == "cold").count(),
                c.read
            ),
            truth: "Bitfinex's own list of its wallets (`wallets.txt` in its public `pub` \
                    repository, commit of 12 December 2022), each line an address and a label \
                    with \"hot\" or \"cold\". Limits: the exchange's own statement, not \
                    audited; as of its date (an address can have been retired since, and the \
                    counts run to the date read); one exchange's practice. Independent of the \
                    rule: the rule reads only the address's counts."
                .into(),
            result: format!(
                "{} of {n} ({}). {}.",
                plural(errors, "error", "errors"),
                if levels.is_empty() {
                    "none".to_string()
                } else {
                    levels
                },
                each.join("; ")
            ),
            errors,
            n,
            entities: BTreeMap::from([("Bitfinex".to_string(), n)]),
            independent: BTreeMap::from([("Bitfinex".to_string(), n)]),
            entity_note: "one exchange.".into(),
            not_covered: if role == "hot" {
                "other exchanges' wallets; Arbitrum, OP Mainnet and Base (the list names none); \
                 deposit addresses (the list names none); a wallet's counts at the time of a \
                 traced transfer (the rule uses the whole history to date, §4)."
                    .into()
            } else {
                "other exchanges' wallets; Arbitrum, OP Mainnet and Base. A cold wallet moves \
                 rarely by design, so the rule is not expected to catch a little-used one: the \
                 row shows how often it does."
                    .into()
            },
        });
    }
    rows
}

// ---- Deposit-address detection on Ethereum: exchange accounts in court documents (B.7) ----

/// Every case of the account corpus replayed with the engine being shipped: what it decided
/// at the account's address.
async fn court_account_outcomes(
    c: &CourtAccountCorpus,
    failures: &mut Vec<String>,
) -> Vec<(usize, AtAccount)> {
    let mut keys: BTreeMap<String, usize> = BTreeMap::new();
    for k in c
        .cases
        .iter()
        .map(|x| x.key.clone())
        .chain(c.excluded.iter().map(|e| e.key.clone()))
    {
        *keys.entry(k).or_default() += 1;
    }
    let all: BTreeSet<String> = c.population.iter().map(|p| p.key()).collect();
    if keys.values().any(|&v| v != 1) || keys.keys().cloned().collect::<BTreeSet<_>>() != all {
        failures.push("court-accounts: an address is not exactly one of case or left out".into());
    }
    let mut out = Vec::new();
    for (i, case) in c.cases.iter().enumerate() {
        let replay = ct_trace::account::testing::AccountReplay::new(case.recording.clone());
        match ct_trace::account::trace_account(
            &replay,
            &NoLabels,
            case.seed.clone(),
            case.config.clone(),
            &mut |_| {},
        )
        .await
        {
            Ok(r) => {
                let misses = replay.misses();
                if !misses.is_empty() {
                    failures.push(format!(
                        "court-accounts {}: the engine read past the recording ({}): rebuild",
                        case.key,
                        misses.join("; ")
                    ));
                }
                out.push((i, at_account(&r, &case.address)));
            }
            Err(e) => failures.push(format!("court-accounts {}: {e}", case.key)),
        }
    }
    out
}

fn court_account_row(
    c: &CourtAccountCorpus,
    outcomes: &[(usize, AtAccount)],
    failures: &mut Vec<String>,
) -> Row {
    let _ = failures;
    let stop = TraceConfig::default().stop_confidence;
    let property = |key: &str| c.population.iter().find(|p| p.key() == key);
    let mut errors = 0;
    let mut n = 0;
    let mut per_level: BTreeMap<String, usize> = BTreeMap::new();
    let mut each = Vec::new();
    let mut undecided = Vec::new();
    let mut entities: BTreeMap<String, usize> = BTreeMap::new();
    let mut documented = 0;
    let mut documented_errors = 0;
    for (i, at) in outcomes {
        let case = &c.cases[*i];
        let p = property(&case.key);
        let name = format!(
            "{} {} (`{}`)",
            p.map(|p| p.doc.as_str()).unwrap_or("?"),
            p.map(|p| p.id.as_str()).unwrap_or("?"),
            case.address
        );
        let verdict = match at {
            AtAccount::Service { by, confidence } if *confidence >= stop => {
                *per_level.entry(format!("{by}, {confidence}")).or_default() += 1;
                format!("stopped: {by}, {confidence}")
            }
            AtAccount::Service { by, confidence } => {
                errors += 1;
                *per_level.entry("followed".into()).or_default() += 1;
                format!("{by} below the stop level ({confidence})")
            }
            AtAccount::Contract => {
                *per_level.entry("contract".into()).or_default() += 1;
                "stopped: a contract (\"sent to a contract\", not a service)".into()
            }
            AtAccount::Followed => {
                errors += 1;
                *per_level.entry("followed".into()).or_default() += 1;
                "followed on: an error".into()
            }
            AtAccount::AtRest | AtAccount::NotDecided(_) => {
                undecided.push(format!("{name}: {}", at.describe()));
                continue;
            }
        };
        n += 1;
        if case.chosen_by.starts_with("the documented transfer") {
            documented += 1;
            if matches!(at, AtAccount::Followed) {
                documented_errors += 1;
            }
        }
        let who = format!(
            "{} in {}",
            p.and_then(|p| p.entity.as_deref()).unwrap_or("an exchange"),
            p.map(|p| p.doc.as_str()).unwrap_or("?")
        );
        *entities.entry(who).or_default() += 1;
        each.push(format!(
            "{name}, from R {} ({}): {verdict}",
            short(&case.receipt),
            case.chosen_by
        ));
    }
    // A pseudonym in another document may be any exchange of the first: its cases count with
    // the largest group (the lower bound).
    let docs: BTreeSet<String> = entities
        .keys()
        .filter_map(|k| k.rsplit_once(" in ").map(|(_, d)| d.to_string()))
        .collect();
    let mut independent = entities.clone();
    if docs.len() > 1 {
        let main = docs.iter().next().cloned().unwrap_or_default();
        let mut merged: BTreeMap<String, usize> = BTreeMap::new();
        let mut rest = 0;
        for (k, v) in independent {
            if k.ends_with(&format!(" in {main}")) {
                merged.insert(k, v);
            } else {
                rest += v;
            }
        }
        if let Some((_, v)) = merged.iter_mut().max_by_key(|(k, v)| (**v, (*k).clone())) {
            *v += rest;
        }
        independent = merged;
    }
    let by_class = |class: &str| c.population.iter().filter(|p| p.class == class).count();
    let left: Vec<&Exclusion> = c
        .excluded
        .iter()
        .filter(|e| property(&e.key).is_some_and(|p| p.class == "account"))
        .collect();
    let levels = per_level
        .iter()
        .map(|(k, v)| format!("{k} {v}"))
        .collect::<Vec<_>>()
        .join(", ");
    Row {
        id: "deposit-court-accounts-eth",
        title: "Service stop at Ethereum exchange accounts named in forfeiture complaints".into(),
        decision: format!(
            "whether a trace that reaches an address stops there as a service: by the \
             deposit-address rule (§4.1: every payment of the asset to one busy or custodial \
             wallet, at most {}% left behind, received from another address; Medium, High with \
             {} sweeps from {} senders or gas funded by the collecting wallet) or by the \
             address's own activity (§4, busy). An error lets the trace go on through the \
             exchange's wallets as if the account holder still held the funds.",
            ct_heuristics::account::SWEEP_LEFTOVER_PER_MILLE as f64 / 10.0,
            ct_heuristics::account::DEPOSIT_HIGH_SWEEPS,
            ct_heuristics::account::DEPOSIT_HIGH_SENDERS,
        ),
        level: format!(
            "{} or above (the engine's stop level); each case's level is under Result.",
            capitalise(&stop.to_string())
        ),
        question: "does a forward trace with the app's defaults (hop limit 2, labels off), \
                   started at the sender of a receipt R of the address from the last transfer \
                   of the asset it received before R, stop at the address? Followed on is an \
                   error; a trace that ends before deciding there (the start not followed, the \
                   funds still held, too small) is listed and not counted."
            .into(),
        cases: format!(
            "one case is one Ethereum address a complaint describes as an account (or a deposit \
             address) at an exchange. The documents print {} Ethereum addresses in full: {} \
             accounts, {} connected only (left out: no truth either way){}. Of the accounts, {} \
             were traced; {}. R is the transfer the complaint documents where it gives the \
             amount and date and exactly one receipt matches ({documented} cases, \
             {documented_errors} of them errors), else the oldest receipt of the asset the \
             complaint names, in the period it gives. Read {} through the app's own reader \
             (Alchemy) and checked by \"Verify facts\" against Infura's and publicnode's nodes; \
             every trace replays from its recording to the same report.",
            c.population.len(),
            by_class("account"),
            by_class("connected"),
            {
                let other = c.population.len() - by_class("account") - by_class("connected");
                if other == 0 {
                    String::new()
                } else {
                    format!(", {other} not classified")
                }
            },
            c.cases.len(),
            if left.is_empty() {
                "none left out".to_string()
            } else {
                format!("{} left out ({})", left.len(), reasons(&left))
            },
            c.read
        ),
        truth: "three US forfeiture complaints: 1:20-cv-00606 and 1:20-cv-02396 (D.D.C., 2020, \
                the 2018–2019 exchange hacks) and 1:25-cv-01907 (D.D.C., 2025, confidence scams, \
                deposit addresses of OKX accounts). Limits: allegations, not findings; the \
                exchanges are pseudonyms in the 2020 complaints (VCE1–12, Exchange 1–13), so one \
                exchange can count twice; the addresses are those of laundering accounts, not \
                typical deposits. Independent of the rule: the complaints rest on the exchanges' \
                records; the rule reads only the address's payments and its destination's \
                counts."
            .into(),
        result: format!(
            "{} of {n} ({}). {}.{}",
            plural(errors, "error", "errors"),
            if levels.is_empty() {
                "none".to_string()
            } else {
                levels
            },
            each.join("; "),
            if undecided.is_empty() {
                String::new()
            } else {
                format!(
                    " Not decided, not counted ({}): {}.",
                    undecided.len(),
                    undecided.join("; ")
                )
            }
        ),
        errors,
        n,
        entities,
        independent,
        entity_note: "the exchange whose wallets collect the account's deposits; pseudonyms in \
                      the 2020 complaints (VCE in one, Exchange in the other) and OKX in the \
                      2025 one may name the same exchange, so the lower bound counts another \
                      document's with the largest group."
            .into(),
        not_covered: "Tron (no complaint read prints a Tron exchange account in full); \
                      Arbitrum, OP Mainnet and Base; exchanges that credit deposits to a shared \
                      address with a memo; whether the rule wrongly stops at a wallet that is \
                      its owner's own (no complaint read describes an Ethereum address in words \
                      of ownership)."
            .into(),
    }
}

// ---- Not measured ----

const NOT_MEASURED: &[(&str, &str)] = &[
    (
        "Change detection (§3.2)",
        "the only independent truth, change paid back to an address the sender is known to \
         control, is the address-reuse signal the rule itself uses: measuring against it would \
         be circular.",
    ),
    (
        "CoinJoin false positives (§3.3)",
        "it needs single-owner transactions that meet the rule's preconditions (3 or more equal \
         outputs to distinct addresses, inputs from 2 or more addresses) with an independent \
         statement of the owner; no allowed source found lists them in useful numbers.",
    ),
    (
        "Peel steps (§3.4)",
        "no allowed source says which transfers in a chain are one owner's, except court \
         narratives of a few chains, which the golden cases (§7) replay.",
    ),
    (
        "Whirlpool and WabiSabi rounds (§3.3)",
        "no coordinator's own list of rounds or fee addresses was found in useful numbers: \
         Samourai's coordinator was shut down in April 2024, and Wasabi's source names a fixed \
         fee address only up to release v1.1.10.3: v1.1.11 and the last 1.x release, v1.1.13.1 \
         (both pinned), name an extended public key, from which the round code derives a new \
         address each round; the source of Wasabi 2.x (WabiSabi) was not read.",
    ),
    (
        "JoinMarket rounds (§3.3)",
        "it has no coordinator and no fee address, and no allowed source found lists its \
         rounds.",
    ),
    (
        "Lightning channel closes (§3.3)",
        "not in the first set (ADR-0035 B.2). The independent truth would be the channels \
         announced in Lightning gossip, which leaves out private channels; the corpus builder \
         reads no gossip source yet.",
    ),
    (
        "Mining pool payouts (§3.3)",
        "it needs a pool's own statement of its payout transactions or addresses, and none \
         was found in an allowed source; the coinbase transactions are facts, but which batch \
         payout is a pool's is the question.",
    ),
    (
        "Deposit addresses on Tron (§4.1)",
        "no complaint read prints a Tron address in full as an account at an exchange: the \
         recent ones print Tron addresses as wallets whose USDT the issuer froze, which they do \
         not describe as anyone's account (ADR-0035 B.7).",
    ),
    (
        "Wrong service stops on Ethereum and Tron (§4, §4.1)",
        "it needs addresses a document describes in words of their owner's own control (as the \
         Bitcoin own-address row has); no complaint read describes an Ethereum or Tron address \
         so, and an issuer's freeze list says nothing of who holds a wallet.",
    ),
    (
        "Arbitrum, OP Mainnet and Base (§4)",
        "no truth source read names exchange wallets or deposit addresses on them.",
    ),
    (
        "Label accuracy (§2)",
        "whether a label names the real owner: no source independent of the label sources \
         exists. Labels are off in every row above.",
    ),
];

// ---- Rendering ----

fn render(rows: &[Row], baseline: &str) -> String {
    let mut s = String::new();
    s.push_str(HEADING);
    s.push_str("\n\n");
    s.push_str(
        "<!-- Written by `cargo test -p ct-verify --test error_rates` (CT_WRITE_ERROR_RATES=1) \
         from crates/ct-verify/tests/error_rates/; do not edit by hand. -->\n\n",
    );
    s.push_str(
        "Each row shows how one decision of the engine came out on the cases listed, judged \
         against the source named, on the date given. It is not the chance that a lead in your \
         trace is right. The cases were chosen because a source says who controls the \
         addresses, and such wallets (an exchange's own wallets, wallets that courts listed, a \
         CoinJoin coordinator's rounds) do not behave like most wallets. Confidence levels (§6) \
         are an order, not probabilities: counts are given per level, and they are not the \
         level's accuracy. A percentage and its 95% Wilson interval are given only when at \
         least 35 cases from at least 5 independent entities were measured and no entity \
         supplies more than a quarter of them, entities counted as a lower bound (what may be \
         one entity counts as one; the Entities column gives the lower and upper bounds); \
         otherwise the row gives the counts and says why there is no rate. \"Not measured\" \
         means nothing is known about that error beyond §3–4. Labels are off in every \
         measurement: the engine decides with its heuristics alone.\n\n",
    );
    s.push_str(
        "How the rows are made (ADR-0035 Part B): every chain fact a Bitcoin case uses was read \
         from mempool.space and blockstream.info, which had to agree; an Ethereum or Tron case's \
         facts were read through the app's own reader and checked by \"Verify facts\" against \
         another operator (B.7). All of it is committed in \
         `crates/ct-verify/tests/error_rates/` with each truth source's whole population, the \
         cases drawn from it and the reason for each member left out (sources in its \
         `SOURCES.md`; rebuilt with `cargo run -p ct-verify --example error_rates`). An offline \
         test recomputes every row with the heuristics and engine being shipped and fails unless \
         this section is exactly what it computes, or if a row's errors rise above, or its \
         decided cases fall below, those in `baseline.json`, beyond what an accepted ADR cited \
         for the row allows (it must state \"`<row>`: k of n\"). ",
    );
    s.push_str(baseline);
    s.push_str("\n\n");
    s.push_str("| Row | Errors | Rate | Entities |\n|---|---|---|---|\n");
    for r in rows {
        let rate = rate(r);
        let rate = if rate.starts_with("none") {
            "none (see the row)".to_string()
        } else {
            rate.trim_end_matches('.').to_string()
        };
        s.push_str(&format!(
            "| {} | {} of {} | {} | {} |\n",
            r.title,
            r.errors,
            r.n,
            rate,
            r.entity_count()
        ));
    }
    s.push('\n');
    for r in rows {
        s.push_str(&format!("### {}\n\n", r.title));
        let list = |m: &BTreeMap<String, usize>| {
            m.iter()
                .map(|(k, v)| format!("{k} ({v})"))
                .collect::<Vec<_>>()
                .join(", ")
        };
        let entities = if r.independent == r.entities {
            format!("{}: {}", r.entities.len(), list(&r.entities))
        } else {
            format!(
                "at least {}, at most {}: {} (counted as one: {})",
                r.independent.len(),
                r.entities.len(),
                list(&r.entities),
                list(&r.independent)
            )
        };
        for (label, text) in [
            ("Decision, and what an error does", r.decision.clone()),
            ("Level", r.level.clone()),
            ("Question", r.question.clone()),
            ("Cases", r.cases.clone()),
            ("Truth source and its limits", r.truth.clone()),
            ("Result", r.result.clone()),
            ("Rate", rate(r)),
            ("Entities", format!("{entities}; {}", r.entity_note)),
            ("Not covered", r.not_covered.clone()),
        ] {
            s.push_str(&format!("- **{label}:** {}\n", capitalise(&text)));
        }
        s.push('\n');
    }
    s.push_str("### Not measured\n\n| Decision | Why it is not measured |\n|---|---|\n");
    for (what, why) in NOT_MEASURED {
        s.push_str(&format!("| {what} | {} |\n", capitalise(why)));
    }
    s
}

fn capitalise(t: &str) -> String {
    let mut c = t.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}

/// The section as TRACING.md has it: from its heading to the next `## ` heading or the end.
fn section(doc: &str) -> Option<(usize, usize)> {
    let start = doc
        .match_indices(HEADING)
        .find(|(i, _)| {
            (*i == 0 || doc.as_bytes()[i - 1] == b'\n')
                && doc[i + HEADING.len()..].starts_with('\n')
        })?
        .0;
    let after = start + HEADING.len();
    let end = doc[after..]
        .match_indices("\n## ")
        .next()
        .map(|(i, _)| after + i + 1)
        .unwrap_or(doc.len());
    Some((start, end))
}

// ---- Baseline (B.5) ----

#[derive(Deserialize)]
struct Baseline {
    as_of: String,
    rows: Vec<BaselineRow>,
}

#[derive(Deserialize)]
struct BaselineRow {
    id: String,
    /// Errors, and decided cases (n), as of the last release.
    errors: usize,
    n: usize,
    /// An accepted ADR (a file under `docs/decisions/`) that allows this row other counts:
    /// its text must state "`<id>`: k of n", and the row then passes with at most k errors and
    /// at least n decided cases.
    accepted_adr: Option<String>,
}

/// The counts an accepted ADR allows a row: `Err` when the path is not an ADR, its status is
/// not Accepted, or it does not state "`<id>`: k of n" exactly once.
fn allowed_by(adr: &str, id: &str) -> Result<(usize, usize), String> {
    allowed_by_in(&repo_root(), adr, id)
}

fn allowed_by_in(root: &std::path::Path, adr: &str, id: &str) -> Result<(usize, usize), String> {
    let path = std::path::Path::new(adr);
    if !path.starts_with("docs/decisions")
        || path.components().count() != 3
        || path.extension().is_none_or(|e| e != "md")
    {
        return Err(format!("{adr} is not an ADR under docs/decisions/"));
    }
    // A Windows checkout may turn line ends into CRLF: compare text, not line ends.
    let text = std::fs::read_to_string(root.join(path))
        .map_err(|e| format!("{adr}: {e}"))?
        .replace("\r\n", "\n");
    let status = text
        .lines()
        .find(|l| l.trim_start().starts_with("**Status:**"))
        .ok_or(format!("{adr} has no status line"))?;
    if !status
        .trim_start()
        .trim_start_matches("**Status:**")
        .trim_start()
        .starts_with("Accepted")
    {
        return Err(format!("{adr} is not Accepted"));
    }
    let needle = format!("`{id}`: ");
    let found: Vec<(usize, usize)> = text
        .match_indices(&needle)
        .filter_map(|(i, _)| {
            let rest = &text[i + needle.len()..];
            let (k, rest) = rest.split_once(" of ")?;
            let k: usize = k.trim().parse().ok()?;
            let n: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
            Some((k, n.parse().ok()?))
        })
        .collect();
    match found.as_slice() {
        [one] => Ok(*one),
        [] => Err(format!("{adr} does not state \"`{id}`: k of n\"")),
        _ => Err(format!("{adr} states the counts of `{id}` more than once")),
    }
}

/// Compares every row with `baseline.json` (B.5): a row fails when its errors rise above the
/// baseline's or its decided cases fall below it, unless the row's `accepted_adr` is an
/// accepted ADR that states "`<id>`: k of n" and the row has at most k errors and at least n
/// decided cases. Returns what it compared against, which the section prints, so a raised
/// baseline shows in the diff.
fn check_baseline(rows: &[Row], failures: &mut Vec<String>) -> String {
    let path = root().join("baseline.json");
    let base: Baseline = match std::fs::read(&path)
        .map_err(|e| e.to_string())
        .and_then(|b| serde_json::from_slice(&b).map_err(|e| e.to_string()))
    {
        Ok(b) => b,
        Err(e) => {
            failures.push(format!("{}: {e}", path.display()));
            return String::new();
        }
    };
    let mut compared = Vec::new();
    for r in rows {
        let Some(b) = base.rows.iter().find(|b| b.id == r.id) else {
            failures.push(format!(
                "baseline.json has no row {} (it has {} of {})",
                r.id,
                plural(r.errors, "error", "errors"),
                r.n
            ));
            continue;
        };
        let allowed = b.accepted_adr.as_ref().map(|a| (a, allowed_by(a, &b.id)));
        compared.push(format!(
            "`{}` {} of {}{}",
            b.id,
            b.errors,
            b.n,
            match &allowed {
                Some((a, Ok((k, n)))) => format!(" ({k} of {n} allowed by {a})"),
                Some((a, Err(_))) => format!(" ({a} cited)"),
                None => String::new(),
            }
        ));
        if r.errors <= b.errors && r.n >= b.n {
            continue;
        }
        match allowed {
            Some((_, Ok((k, n)))) if r.errors <= k && r.n >= n => {}
            other => failures.push(format!(
                "{}: {} of {}, the baseline has {} of {}: errors may rise, or decided cases \
                 fall, only as far as an accepted ADR cited in its accepted_adr allows (\"`{}`: k \
                 of n\", ADR-0035 B.5){}",
                r.id,
                plural(r.errors, "error", "errors"),
                r.n,
                b.errors,
                b.n,
                r.id,
                match other {
                    Some((_, Err(e))) => format!(": {e}"),
                    Some((a, Ok((k, n)))) => format!(": {a} allows {k} of {n}"),
                    None => String::new(),
                }
            )),
        }
    }
    for b in &base.rows {
        if !rows.iter().any(|r| r.id == b.id) {
            failures.push(format!("baseline.json row {} is not computed", b.id));
        }
    }
    let line = format!(
        "Compared against `baseline.json` (as of {}): {}.",
        base.as_of,
        compared.join("; ")
    );
    eprintln!("{line}");
    line
}

#[test]
fn an_adr_allows_only_the_counts_it_states() {
    let root = std::env::temp_dir().join(format!("ct-error-rates-adr-{}", std::process::id()));
    let dir = root.join("docs/decisions");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::create_dir_all(root.join("tmpx")).unwrap();
    std::fs::write(
        root.join("tmpx/x.md"),
        "**Status:** Accepted\n`row-a`: 3 of 40\n",
    )
    .unwrap();
    let write = |name: &str, text: &str| {
        let p = dir.join(name);
        std::fs::write(&p, text).unwrap();
        format!("docs/decisions/{name}")
    };
    let accepted = write(
        "zz-error-rates-test-accepted.md",
        "# T\n\n**Status:** Accepted\n\n`row-a`: 3 of 40 after the change.\n",
    );
    let proposed = write(
        "zz-error-rates-test-proposed.md",
        "# T\n\n**Status:** Proposed\n\n`row-a`: 3 of 40\n",
    );
    let mention = write(
        "zz-error-rates-test-mention.md",
        "# T\n\n**Status:** Accepted\n\nThis does not concern row-a or `row-a`.\n",
    );
    let got = (
        allowed_by_in(&root, &accepted, "row-a"),
        allowed_by_in(&root, &accepted, "row-b"),
        allowed_by_in(&root, &proposed, "row-a"),
        allowed_by_in(&root, &mention, "row-a"),
        allowed_by_in(&root, "tmpx/x.md", "row-a"),
        allowed_by_in(&root, "docs/decisions/../../tmpx/x.md", "row-a"),
    );
    let _ = std::fs::remove_dir_all(&root);
    assert_eq!(got.0, Ok((3, 40)));
    assert!(got.1.is_err() && got.2.is_err() && got.3.is_err());
    assert!(got.4.is_err() && got.5.is_err());
}

// ---- The test ----

#[tokio::test]
async fn measured_error_rates_are_current() {
    let mut failures = Vec::new();
    let size: u64 = std::fs::read_dir(root())
        .expect("tests/error_rates")
        .filter_map(|e| e.ok()?.metadata().ok())
        .map(|m| m.len())
        .sum();
    if size > MAX_BYTES {
        failures.push(format!(
            "tests/error_rates holds {size} bytes, more than {MAX_BYTES}"
        ));
    }
    let wasabi: WasabiCorpus = read_gz(WASABI).expect("the Wasabi corpus");
    let court: CourtCorpus = read_gz(COURT).expect("the court corpus");
    let bitfinex: BitfinexCorpus = read_gz(BITFINEX).expect("the Bitfinex corpus");

    let labels = ct_labels::LabelIndex::with_builtin().expect("the built-in label packs");
    let mut rows = vec![wasabi_row(&wasabi, &mut failures)];
    let outcomes = court_outcomes(&court, &mut failures).await;
    for class in ["account", "own"] {
        rows.push(court_row(
            &court,
            &outcomes.cases,
            &outcomes.transfers,
            class,
            &labels,
            &mut failures,
        ));
    }
    rows.extend(bitfinex_rows(&bitfinex, &mut failures));
    let bitfinex_accounts: AccountBusyCorpus =
        read_gz(BITFINEX_ACCOUNTS).expect("the Bitfinex Ethereum and Tron corpus");
    rows.extend(bitfinex_account_rows(&bitfinex_accounts, &mut failures));
    let court_accounts: CourtAccountCorpus =
        read_gz(COURT_ACCOUNTS).expect("the court account corpus");
    let account_outcomes = court_account_outcomes(&court_accounts, &mut failures).await;
    rows.insert(
        3,
        court_account_row(&court_accounts, &account_outcomes, &mut failures),
    );
    let compared = check_baseline(&rows, &mut failures);

    let expected = render(&rows, &compared);
    let path = repo_root().join("docs/TRACING.md");
    // A Windows checkout may turn line ends into CRLF: compare text, not line ends.
    let doc = std::fs::read_to_string(&path)
        .expect("docs/TRACING.md")
        .replace("\r\n", "\n");
    let current = section(&doc).map(|(a, b)| &doc[a..b]);
    let current_trimmed = current.map(|t| t.trim_end_matches('\n'));
    if current_trimmed != Some(expected.trim_end_matches('\n')) {
        if std::env::var(WRITE_ENV).is_ok_and(|v| v == "1") {
            let new = match section(&doc) {
                Some((a, b)) => {
                    let tail = &doc[b..];
                    let sep = if tail.is_empty() { "" } else { "\n" };
                    format!("{}{expected}{sep}{tail}", &doc[..a])
                }
                None => format!(
                    "{}\n{expected}",
                    doc.trim_end_matches('\n').to_string() + "\n"
                ),
            };
            std::fs::write(&path, new).expect("write docs/TRACING.md");
            eprintln!("docs/TRACING.md: the section was written");
        } else {
            failures.push(format!(
                "docs/TRACING.md's \"{HEADING}\" section is not what the corpus gives \
                 (run with {WRITE_ENV}=1 to write it). Expected:\n\n{expected}"
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn wilson_matches_the_published_bounds() {
    // Zero errors in 35 cases: upper bound just under 10% (ADR-0035's minimum n).
    let (lo, hi) = wilson(0, 35);
    assert_eq!(lo, 0.0);
    assert!(hi < 0.10 && hi > 0.098, "{hi}");
    // 10 of 100: 5.5% to 17.4% (Wilson 1927; Newcombe 1998, method 3).
    let (lo, hi) = wilson(10, 100);
    assert!((lo - 0.0552).abs() < 0.0005, "{lo}");
    assert!((hi - 0.1744).abs() < 0.0005, "{hi}");
}

#[test]
fn the_printing_rule_withholds_rates() {
    let row = |n: usize, entities: &[(&str, usize)]| Row {
        id: "t",
        title: String::new(),
        decision: String::new(),
        level: String::new(),
        question: String::new(),
        cases: String::new(),
        truth: String::new(),
        result: String::new(),
        errors: 1,
        n,
        entities: entities.iter().map(|(k, v)| (k.to_string(), *v)).collect(),
        independent: entities.iter().map(|(k, v)| (k.to_string(), *v)).collect(),
        entity_note: String::new(),
        not_covered: String::new(),
    };
    let five = [("a", 8), ("b", 8), ("c", 8), ("d", 8), ("e", 8)];
    assert!(rate(&row(40, &five)).starts_with("2.5% errors"));
    assert!(rate(&row(34, &five)).contains("fewer than 35"));
    assert!(rate(&row(40, &five[..4])).contains("fewer than 5"));
    let skewed = [("a", 11), ("b", 8), ("c", 8), ("d", 7), ("e", 6)];
    assert!(rate(&row(40, &skewed)).contains("a: 11 of the 40 cases"));
    assert!(rate(&row(400, &[("one", 400)])).contains("1 independent entity"));
    // Entities as a lower bound: what may be one counts as one, and decides.
    let mut r = row(40, &five);
    r.independent = [("a+b", 16), ("c", 8), ("d", 8), ("e", 8)]
        .iter()
        .map(|(k, v)| (k.to_string(), *v))
        .collect();
    assert_eq!(r.entity_count(), "4–5");
    let why = rate(&r);
    assert!(why.contains("at least 4 independent entities"), "{why}");
    assert!(why.contains("a+b: 16 of the 40 cases"), "{why}");
}
