//! The measured error rates (ADR-0035 Part B), recomputed offline from the committed corpus
//! (`tests/error_rates/`, built by `examples/error_rates.rs`, sources in its `SOURCES.md`) with
//! the heuristics and the engine being shipped, labels off.
//!
//! Fails unless `docs/TRACING.md`'s `## Measured error rates` section is exactly what this
//! renders (`CT_WRITE_ERROR_RATES=1` writes it), when a row's error count is above
//! `baseline.json` without an accepted ADR cited for that row (B.5), when a member of a truth
//! source's population is neither a case nor left out with a reason, and when the corpus has
//! grown past its size limit.

#[path = "error_rates/corpus.rs"]
mod corpus;

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use corpus::*;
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
    /// Cases per independent entity.
    entities: BTreeMap<String, usize>,
    entity_note: String,
    not_covered: String,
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
    if row.entities.len() < MIN_ENTITIES {
        why.push(format!(
            "{} independent {}, fewer than {MIN_ENTITIES}",
            row.entities.len(),
            if row.entities.len() == 1 {
                "entity"
            } else {
                "entities"
            }
        ));
    }
    if let Some((name, &m)) = row.entities.iter().max_by_key(|(name, m)| (**m, *name))
        && m * MAX_ENTITY_SHARE.1 > row.n * MAX_ENTITY_SHARE.0
        && row.entities.len() > 1
    {
        why.push(format!(
            "{name} supplies {m} of the {} cases, more than a quarter",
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
        .map(|(r, n)| format!("{n} {r}"))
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
        title: "CoinJoin detection: Wasabi 1.x coordinator rounds".into(),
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
             addresses' histories hold {} more transactions, which spend from a fee address \
             without paying one: not rounds by this source, and not in the population.",
            thousands(population as u64),
            per_address.join("; "),
            c.read,
            c.sample_size,
            left_out_text,
            date(first),
            date(last),
            thousands(other_history as u64)
        ),
        truth: "Wasabi's own source code (zkSNACKs/WalletWasabi, MIT): `Constants.cs` names \
                the coordinator's address (`GetCoordinatorAddress`), and `CcjRound.cs` pays the \
                coordinator's fee to it in every round whose fee is above 0.0003 BTC, together \
                with any denomination output a participant failed to claim. Limits: the source \
                says rounds pay that address, not that only rounds do (anyone can pay it; a \
                miss below may be such a payment and is listed so it can be checked); rounds \
                with a smaller fee and nothing unclaimed pay nothing there and are not in the \
                population. Independent of the rule: the CoinJoin rule reads output values and \
                counts and input addresses, never this address, and labels are off."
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
        entity_note: "one coordinator and one implementation, so the cases are not \
                      independent of each other."
            .into(),
        not_covered: "Wasabi 2.x (WabiSabi), Whirlpool, JoinMarket and any other \
                      implementation; Wasabi 1.x rounds paid to the coordinator's later keys \
                      (from release v1.1.11, April 2020); rounds that paid no fee to the \
                      address; and false positives, ordinary transactions taken for CoinJoins \
                      (see Not measured)."
            .into(),
    }
}

// ---- Service stops at court-documented addresses ----

struct CourtOutcome<'a> {
    property: &'a Property,
    decided: AtAddress,
    spending: Vec<String>,
    /// Followed on, and stopped at a busy wallet the next transaction paid.
    busy_next: bool,
}

async fn court_outcomes<'a>(
    c: &'a CourtCorpus,
    failures: &mut Vec<String>,
) -> Vec<CourtOutcome<'a>> {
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
                if p.address.as_deref() != Some(case.address.as_str()) || p.class.is_none() {
                    failures.push(format!("court: {k}'s case is not its address"));
                }
            }
            (None, Some(_)) => {}
            _ => failures.push(format!("court: {k} is not exactly one of case or left out")),
        }
    }
    let config = c
        .cases
        .first()
        .map(|k| serde_json::to_value(&k.config).unwrap());
    for case in &c.cases {
        if Some(serde_json::to_value(&case.config).unwrap()) != config
            || case.seed
                != (ct_trace::Seed::Tx {
                    txid: case.deposit.clone(),
                })
        {
            failures.push(format!(
                "court: {} is not traced like the others, from its receipt",
                case.key()
            ));
        }
    }
    let mut used_txs = BTreeSet::new();
    let mut used_spends = BTreeSet::new();
    let mut out = Vec::new();
    for case in &c.cases {
        let Some(p) = c.population.iter().find(|p| p.key() == case.key()) else {
            failures.push(format!("court: {} is not in the population", case.key()));
            continue;
        };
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
        used_spends.extend(
            case.outspends
                .iter()
                .filter(|t| !case.own_outspends.contains_key(*t))
                .cloned(),
        );
        let recording = case.recording(&c.pool);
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
                continue;
            }
        };
        if !replay.misses().is_empty() {
            failures.push(format!(
                "court: {}: the engine now reads what the corpus does not hold ({:?}): rebuild \
                 it with `cargo run -p ct-verify --example error_rates -- court`",
                case.key(),
                replay.misses()
            ));
            continue;
        }
        let spending = spending_of(&recording, &case.deposit, &case.address);
        let decided = at_address(&report, &case.address, &case.deposit, &spending);
        let busy_next = decided == AtAddress::Followed
            && report.leads.iter().any(|l| {
                l.kind == ct_trace::LeadKind::Endpoint
                    && l.txid.as_ref().is_some_and(|t| spending.contains(t))
                    && matches!(&l.claim, ct_core::Claim::Inference { heuristic, .. }
                        if heuristic == "service.busy_address")
            });
        out.push(CourtOutcome {
            property: p,
            decided,
            spending,
            busy_next,
        });
    }
    if used_txs.len() != c.pool.txs.len() || used_spends.len() != c.pool.outspends.len() {
        failures.push("court: the pool holds data no case uses".into());
    }
    out
}

fn court_row(c: &CourtCorpus, outcomes: &[CourtOutcome], class: &str) -> Row {
    let positive = class == "account";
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
    let mut not_decided: BTreeMap<String, usize> = BTreeMap::new();
    let mut stops: BTreeMap<String, usize> = BTreeMap::new();
    let mut others: BTreeMap<String, usize> = BTreeMap::new();
    let mut errors = Vec::new();
    for o in &mine {
        match &o.decided {
            AtAddress::NotDecided(why) => {
                let why = match why.as_str() {
                    "HopLimit" => "hop limit reached",
                    "Budget" => "transaction budget used up",
                    other => other,
                };
                *not_decided.entry(why.to_string()).or_default() += 1;
                continue;
            }
            AtAddress::AtRest => {
                *not_decided.entry("unspent".into()).or_default() += 1;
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
                    errors.push(o.property.key());
                }
            }
            AtAddress::CoinJoin => {
                *others.entry("taken for a CoinJoin".into()).or_default() += 1;
                if positive {
                    errors.push(o.property.key());
                }
            }
            AtAddress::Followed => {
                let what = if o.busy_next {
                    "followed on, then stopped at a busy wallet the next transaction paid"
                } else {
                    "followed on, no stop in the next transaction"
                };
                *others.entry(what.into()).or_default() += 1;
                if positive {
                    errors.push(o.property.key());
                }
            }
        }
        decided.push(o);
    }
    let n = decided.len();
    let spends: BTreeSet<&String> = decided.iter().flat_map(|o| o.spending.iter()).collect();
    let mut entities: BTreeMap<String, usize> = BTreeMap::new();
    for o in &decided {
        let p = o.property;
        let name = if positive {
            format!(
                "{} in {}",
                p.entity.as_deref().unwrap_or("an exchange"),
                p.doc
            )
        } else {
            p.doc.clone()
        };
        *entities.entry(name).or_default() += 1;
    }
    let by_doc: BTreeMap<String, usize> = members.iter().fold(BTreeMap::new(), |mut m, p| {
        *m.entry(p.doc.clone()).or_default() += 1;
        m
    });
    let error_list = if errors.is_empty() {
        String::new()
    } else {
        let mut by_doc: BTreeMap<&str, Vec<u32>> = BTreeMap::new();
        for o in &decided {
            if errors.contains(&o.property.key()) {
                by_doc
                    .entry(&o.property.doc)
                    .or_default()
                    .push(o.property.dp);
            }
        }
        let list: Vec<String> = by_doc
            .iter()
            .map(|(doc, dps)| {
                let dps: Vec<String> = dps.iter().map(|d| d.to_string()).collect();
                format!("{doc} DP{}", dps.join(", "))
            })
            .collect();
        format!(" Errors: {}.", list.join("; "))
    };
    let result = format!(
        "{} errors of {n}. Stopped at a service: {}. {}: {}.{error_list} Not decided, and not \
         in n: {}. The {n} decided coins were spent in {} distinct transactions (addresses of \
         one wallet are often swept together, so cases are not independent).",
        errors.len(),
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
        if not_decided.is_empty() {
            "none".into()
        } else {
            count_list(&not_decided)
        },
        spends.len()
    );
    let cases = format!(
        "one case is one Bitcoin address in a complaint's Attachment A that the complaint \
         describes as {}. Population: {} such addresses ({}); {}. The trace starts \
         from the oldest of the address's first 40 receipts that pays it without spending from \
         it and whose coin there was spent, preferring one where that coin is the transaction's \
         largest output (the engine follows the largest first). Chain read {}.",
        if positive {
            "an account or deposit address at an exchange"
        } else {
            "the defendants' own (their clusters, addresses in their peel chains) or an \
             intermediary address"
        },
        members.len(),
        count_list(&by_doc),
        if left_out.is_empty() {
            "none left out".to_string()
        } else {
            format!("{} left out ({})", left_out.len(), reasons(&left_out))
        },
        c.read
    );
    let (hops, budget) = c
        .cases
        .first()
        .map(|k| (k.config.max_hops, k.config.max_txs))
        .unwrap_or_default();
    let question = format!(
        "traced forward from that receipt ({hops} transaction on, a budget of {budget} \
         transactions, address checks on, labels off), does the trace stop at a service at \
         the address: by the address's activity, or by the shape of the transaction that spent \
         the coin? "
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
            truth: "US v. 113 Virtual Currency Accounts (1:20-cv-00606, D.D.C., filed 2 March \
                    2020) and US v. 280 Virtual Currency Accounts (1:20-cv-02396, D.D.C., filed \
                    27 August 2020), forfeiture complaints that say which Defendant Properties \
                    are accounts at (pseudonymous) exchanges; the corpus quotes the paragraph \
                    for each address. Limits: allegations, not findings, though they cite the \
                    accounts' know-your-customer submissions, which only the exchanges hold; \
                    they say the address was an exchange's when \
                    the laundered funds arrived, not when the receipt traced here did; the \
                    exchanges are pseudonyms per document. Independent of the rules: the \
                    complaints rest on the investigation (account information, the funds' \
                    path), the rules read only activity and transaction shape."
                .into(),
            result,
            errors: errors.len(),
            n,
            entities,
            entity_note: "exchanges as each complaint names them (VCE1–VCE12, Exchange 4): the \
                          names are pseudonyms per document, so one exchange can be counted \
                          twice and the count is an upper bound."
                .into(),
            not_covered: "deposit addresses of other exchanges and other users (these are \
                          accounts launderers for one North Korean group used in 2018–2019); \
                          the complaints' accounts that are not Bitcoin addresses (exchange \
                          account numbers, Ethereum addresses); stops by labels (off); \
                          whether the stop names the right exchange (it names none: \
                          \"unknown service\"); traces that reach the address after more than \
                          one transaction."
                .into(),
        }
    } else {
        Row {
            id: "service-stop-court-own",
            title: "No service stop at the defendants' own and intermediary addresses".into(),
            decision: "the same decision at addresses that are not a service. An error (a \
                       stop) ends the forward trace early, at a \"Likely service\" lead, while \
                       the funds are still in the launderers' hands."
                .into(),
            level: "Medium or High (the engine's stop level). Stops per rule and level are \
                    under Result."
                .into(),
            question: format!(
                "{question}A stop is an error; followed on, or taken for a CoinJoin, is not."
            ),
            cases,
            truth: "the same complaints, which describe these addresses as clusters the \
                    launderers controlled and as intermediary addresses (1:20-cv-00606 ¶¶ 46, \
                    88; 1:20-cv-02396 ¶¶ 35, 43–47, 54–57, 61); the corpus quotes the \
                    paragraph for each address. Limits: allegations, not findings; the \
                    clusters were partly found by common-input ownership (§3.1), which the \
                    service rules do not use, but a cluster can hold an address that was not \
                    the launderers' when the receipt traced here arrived."
                .into(),
            result,
            errors: errors.len(),
            n,
            entities,
            entity_note: "the two complaints; both describe laundering for the same North \
                          Korean actors, so they may be one entity."
                .into(),
            not_covered: "ordinary users' wallets and other launderers' wallets; addresses \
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
        rows.push(Row {
            id: if role == "hot" {
                "busy-bitfinex-hot"
            } else {
                "busy-bitfinex-cold"
            },
            title: format!("Busy-wallet detection: Bitfinex's {role} wallets"),
            decision: "whether an address's activity marks it as a service (§3.3a busy \
                       address: 1,000 transactions and 100 spent outputs for Medium, 10,000 and \
                       1,000 for High). Forward, a busy address ends the branch at an \"unknown \
                       service\" lead; an error lets the trace go on through the exchange's \
                       wallet as if it were the sender's."
                .into(),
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
            result: format!("{errors} errors of {n}. {}.", each.join("; ")),
            errors,
            n,
            entities: BTreeMap::from([("Bitfinex".to_string(), n)]),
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
        "no coordinator's own list of rounds or fee addresses in useful numbers: Samourai's \
         coordinator was shut down in April 2024, and Wasabi's source names a fee address only up \
         to release v1.1.10.3 (later releases, up to the 2.0 preview read, name only a fallback \
         extended public key).",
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
        "Busy wallets on Ethereum and Tron (§4)",
        "the first set is Bitcoin only (ADR-0035 B.2): account counts come from keyed sources, in \
         bands, and the corpus is read without keys from two operators that must agree.",
    ),
    (
        "Deposit addresses on Ethereum and Tron (§4.1)",
        "the complaints above name Ethereum accounts at exchanges, but recording account traces \
         needs keyed sources the corpus builder does not read; a later version of the set can \
         add them.",
    ),
    (
        "Label accuracy (§2)",
        "whether a label names the real owner: no source independent of the label sources \
         exists. Labels are off in every row above.",
    ),
];

// ---- Rendering ----

fn render(rows: &[Row]) -> String {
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
         supplies more than a quarter of them; otherwise the row gives the counts and says why \
         there is no rate. \"Not measured\" means nothing is known about that error beyond §3–4. \
         Labels are off in every measurement: the engine decides with its heuristics alone.\n\n",
    );
    s.push_str(
        "How the rows are made (ADR-0035 Part B): every chain fact a case uses was read from \
         mempool.space and blockstream.info, which had to agree, and is committed in \
         `crates/ct-verify/tests/error_rates/` with each truth source's whole population, the \
         cases drawn from it and the reason for each member left out (sources in its \
         `SOURCES.md`; rebuilt with `cargo run -p ct-verify --example error_rates`). An offline \
         test recomputes every row with the heuristics and engine being shipped and fails unless \
         this section is exactly what it computes, or if an error count rises above the one in \
         `baseline.json` without an accepted ADR cited for that row.\n\n",
    );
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
            r.entities.len()
        ));
    }
    s.push('\n');
    for r in rows {
        s.push_str(&format!("### {}\n\n", r.title));
        let entities = r
            .entities
            .iter()
            .map(|(k, v)| format!("{k} ({v})"))
            .collect::<Vec<_>>()
            .join(", ");
        for (label, text) in [
            ("Decision, and what an error does", r.decision.clone()),
            ("Level", r.level.clone()),
            ("Question", r.question.clone()),
            ("Cases", r.cases.clone()),
            ("Truth source and its limits", r.truth.clone()),
            ("Result", r.result.clone()),
            ("Rate", rate(r)),
            (
                "Entities",
                format!("{}: {entities}; {}", r.entities.len(), r.entity_note),
            ),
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
    rows: Vec<BaselineRow>,
}

#[derive(Deserialize)]
struct BaselineRow {
    id: String,
    errors: usize,
    n: usize,
    /// An accepted ADR (path from the repository root) that allows this row's errors to rise.
    accepted_adr: Option<String>,
}

fn check_baseline(rows: &[Row], failures: &mut Vec<String>) {
    let path = root().join("baseline.json");
    let base: Baseline = match std::fs::read(&path)
        .map_err(|e| e.to_string())
        .and_then(|b| serde_json::from_slice(&b).map_err(|e| e.to_string()))
    {
        Ok(b) => b,
        Err(e) => {
            failures.push(format!("{}: {e}", path.display()));
            return;
        }
    };
    for r in rows {
        let Some(b) = base.rows.iter().find(|b| b.id == r.id) else {
            failures.push(format!(
                "baseline.json has no row {} (it has {} errors of {})",
                r.id, r.errors, r.n
            ));
            continue;
        };
        if r.errors <= b.errors {
            continue;
        }
        let accepted = b.accepted_adr.as_ref().is_some_and(|adr| {
            std::fs::read_to_string(repo_root().join(adr)).is_ok_and(|t| {
                t.lines()
                    .any(|l| l.trim_start().starts_with("**Status:** Accepted"))
            })
        });
        if !accepted {
            failures.push(format!(
                "{}: {} errors of {}, the baseline has {} of {}: an error count may rise only \
                 with an accepted ADR cited for the row (ADR-0035 B.5)",
                r.id, r.errors, r.n, b.errors, b.n
            ));
        }
    }
    for b in &base.rows {
        if !rows.iter().any(|r| r.id == b.id) {
            failures.push(format!("baseline.json row {} is not computed", b.id));
        }
    }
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

    let mut rows = vec![wasabi_row(&wasabi, &mut failures)];
    let outcomes = court_outcomes(&court, &mut failures).await;
    rows.push(court_row(&court, &outcomes, "account"));
    rows.push(court_row(&court, &outcomes, "own"));
    rows.extend(bitfinex_rows(&bitfinex, &mut failures));
    check_baseline(&rows, &mut failures);

    let expected = render(&rows);
    let path = repo_root().join("docs/TRACING.md");
    let doc = std::fs::read_to_string(&path).expect("docs/TRACING.md");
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
        entity_note: String::new(),
        not_covered: String::new(),
    };
    let five = [("a", 8), ("b", 8), ("c", 8), ("d", 8), ("e", 8)];
    assert!(rate(&row(40, &five)).starts_with("2.5% errors"));
    assert!(rate(&row(34, &five)).contains("fewer than 35"));
    assert!(rate(&row(40, &five[..4])).contains("fewer than 5"));
    let skewed = [("a", 11), ("b", 8), ("c", 8), ("d", 7), ("e", 6)];
    assert!(rate(&row(40, &skewed)).contains("a supplies 11 of the 40 cases"));
    assert!(rate(&row(400, &[("one", 400)])).contains("1 independent entity"));
}
