//! How Bitcoin change detection (TRACING.md §3.2) does on the transactions already stored in
//! the repository, with no request to any host (ADR-0038).
//!
//! The transactions are every one held by the short-trace sets (`tests/short_traces/bitcoin*`)
//! and the golden recordings (`ct-trace/tests/golden/*.json`). Two kinds of transaction have a
//! known change output, each found without the signals being measured:
//! - **reuse**: exactly one output pays an address that is also an input's address. Every
//!   signal but address reuse is measured on these, with address reuse left out.
//! - **co-spend**: no output pays an input's address, and exactly one output is spent, in a
//!   stored transaction, together with a coin from one of the first transaction's input
//!   addresses (and with no other output of it): the same owner spent it (§3.1). Every
//!   signal is measured on these.
//!
//! Both kinds lean towards old wallets that reuse addresses, so the counts describe the
//! stored data, not Bitcoin as a whole, and no rate is printed from them (ADR-0035 B).
//!
//! `cargo run -p ct-verify --example change_eval` prints Markdown tables, offline.
//!
//! **Fresh address (ADR-0038 point 2).** `change_eval read` reads, live from mempool.space
//! alone and slowly (one request a second), what the planned fresh-address signal would need
//! for the transactions with two or three spendable outputs: each output address's confirmed
//! history (`/txs/summary`, newest 5,000), and for co-spending, the spends of their outputs and
//! the spending transactions the repository lacks. It keeps them in
//! `tests/change_signals/fresh.json.gz` (resumes after a stop); the offline run then measures
//! the signal from that file. The file decides whether the signal is built, so it is read
//! from one host and not published as a rate.

#[path = "../tests/short/mod.rs"]
mod short;

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use std::io::{Read, Write};
use std::time::Duration;

use ct_core::{Confidence, OutputSpend, UtxoTx};
use ct_heuristics::btc::{ChangeSignal, ChangeVote, change_votes, combine_votes};
use ct_trace::testing::Recording;
use serde::{Deserialize, Serialize};
use short::Trace;

#[derive(Default)]
struct Tally {
    right: usize,
    wrong: usize,
}

#[derive(Default)]
struct Outcome {
    /// (confidence of the combined guess, whether it names the known change)
    guesses: BTreeMap<(String, bool), usize>,
    none: usize,
    per_signal: BTreeMap<&'static str, Tally>,
    cases: usize,
}

fn signal_name(s: ChangeSignal) -> &'static str {
    match s {
        ChangeSignal::AddressReuse => "address reuse",
        ChangeSignal::ScriptType => "script type",
        ChangeSignal::RoundPayment => "round payment",
        ChangeSignal::OptimalChange => "optimal change",
    }
}

fn level(c: Confidence) -> String {
    format!("{c:?}")
}

fn main() {
    if std::env::args().nth(1).as_deref() == Some("read") {
        tokio::runtime::Runtime::new()
            .expect("a runtime")
            .block_on(read_fresh());
        return;
    }
    let (txs, outspends) = load();
    let mut population = 0usize;
    let mut levels: BTreeMap<String, usize> = BTreeMap::new();
    let mut reuse = Outcome::default();
    let mut cospend = Outcome::default();

    for tx in txs.values() {
        let Some(votes) = change_votes(tx) else {
            continue;
        };
        population += 1;
        *levels
            .entry(combine_votes(&votes).map_or("no guess".into(), |g| level(g.confidence)))
            .or_default() += 1;

        if let Some(change) = reused_output(tx) {
            let held_out: Vec<ChangeVote> = votes
                .iter()
                .filter(|v| v.signal != ChangeSignal::AddressReuse)
                .cloned()
                .collect();
            score(&mut reuse, &held_out, change);
        } else if let Some(change) = cospent_output(tx, &txs, &outspends) {
            score(&mut cospend, &votes, change);
        }
    }

    println!("Transactions that can get a change guess (§3.2): {population}");
    println!();
    println!("| Combined guess | Transactions |");
    println!("|---|---|");
    for (l, n) in &levels {
        println!("| {l} | {n} |");
    }
    print_outcome(
        "Known change by address reuse (address reuse left out)",
        &reuse,
    );
    print_outcome("Known change by co-spending", &cospend);
    if let Some(corpus) = load_corpus() {
        fresh_report(&txs, &outspends, &corpus);
    }
}

// ---- Fresh address (ADR-0038 point 2) ----

const CORPUS: &str = "tests/change_signals/fresh.json.gz";
/// mempool.space's `/txs/summary` lists at most this many of an address's transactions.
const SUMMARY_CAP: usize = 5000;
const PACE: Duration = Duration::from_millis(1000);

#[derive(Debug, Default, Serialize, Deserialize)]
struct Corpus {
    read: String,
    host: String,
    /// Per address: whether its whole confirmed history was listed, and the (txid, height)
    /// of each confirmed transaction at or below the highest height it is asked about.
    addresses: BTreeMap<String, History>,
    /// Spends of the population's outputs the repository lacks.
    outspends: BTreeMap<String, Vec<OutputSpend>>,
    /// Spending transactions the repository lacks.
    txs: BTreeMap<String, UtxoTx>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct History {
    complete: bool,
    txs: Vec<(String, u64)>,
}

#[derive(Debug, Deserialize)]
struct SummaryEntry {
    txid: String,
    #[serde(default)]
    height: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Use {
    Fresh,
    UsedBefore,
    Unknown,
}

fn corpus_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(CORPUS)
}

fn load_corpus() -> Option<Corpus> {
    let bytes = std::fs::read(corpus_path()).ok()?;
    let mut json = Vec::new();
    flate2::read::GzDecoder::new(&bytes[..])
        .read_to_end(&mut json)
        .expect("gzip");
    Some(serde_json::from_slice(&json).expect("corpus"))
}

fn save_corpus(c: &Corpus) {
    let path = corpus_path();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let tmp = path.with_extension("tmp");
    let mut gz = flate2::write::GzEncoder::new(
        std::fs::File::create(&tmp).unwrap(),
        flate2::Compression::best(),
    );
    gz.write_all(serde_json::to_string(c).unwrap().as_bytes())
        .unwrap();
    gz.finish().unwrap();
    std::fs::rename(tmp, path).unwrap();
}

/// The transactions the fresh-address rule looks at: a change guess possible, two or three
/// spendable outputs.
fn fresh_population(txs: &BTreeMap<String, UtxoTx>) -> Vec<&UtxoTx> {
    txs.values()
        .filter(|t| t.block.is_some() && change_votes(t).is_some())
        .filter(|t| {
            (2..=3).contains(
                &t.outputs
                    .iter()
                    .filter(|o| o.script_type.is_spendable())
                    .count(),
            )
        })
        .collect()
}

fn classify(tx: &UtxoTx, address: &str, corpus: &Corpus) -> Use {
    let Some(h) = corpus.addresses.get(address) else {
        return Use::Unknown;
    };
    let height = tx.block.as_ref().map(|b| b.height).unwrap_or(u64::MAX);
    if h.txs.iter().any(|(_, ht)| *ht < height) {
        return Use::UsedBefore;
    }
    let same_block = h.txs.iter().any(|(id, ht)| *ht == height && *id != tx.txid);
    if h.complete && !same_block {
        Use::Fresh
    } else {
        Use::Unknown
    }
}

/// The fresh-address vote: exactly one spendable output fresh, every other used before.
fn fresh_vote(tx: &UtxoTx, corpus: &Corpus) -> (Option<u32>, Vec<Use>) {
    let outs: Vec<_> = tx
        .outputs
        .iter()
        .filter(|o| o.script_type.is_spendable())
        .collect();
    let kinds: Vec<Use> = outs
        .iter()
        .map(|o| {
            o.address
                .as_ref()
                .map_or(Use::Unknown, |a| classify(tx, a.as_str(), corpus))
        })
        .collect();
    let fresh: Vec<_> = (0..outs.len())
        .filter(|&i| kinds[i] == Use::Fresh)
        .collect();
    let used = kinds.iter().filter(|k| **k == Use::UsedBefore).count();
    let vote = (fresh.len() == 1 && used == outs.len() - 1).then(|| outs[fresh[0]].index);
    (vote, kinds)
}

fn fresh_report(
    stored_txs: &BTreeMap<String, UtxoTx>,
    stored_spends: &BTreeMap<String, Vec<OutputSpend>>,
    corpus: &Corpus,
) {
    let mut txs = stored_txs.clone();
    for (k, v) in &corpus.txs {
        txs.entry(k.clone()).or_insert_with(|| v.clone());
    }
    let mut spends = stored_spends.clone();
    for (k, v) in &corpus.outspends {
        spends.entry(k.clone()).or_insert_with(|| v.clone());
    }
    let population = fresh_population(stored_txs);
    let mut kinds_seen: BTreeMap<String, usize> = BTreeMap::new();
    let mut fires = 0;
    // (what the other signals give, whether fresh agrees) -> count
    let mut versus: BTreeMap<(String, String), usize> = BTreeMap::new();
    let mut reuse = Tally::default();
    let mut cospend = Tally::default();
    let mut cospend_cases = 0;
    let mut cospend_by: BTreeMap<&str, Tally> = BTreeMap::new();
    let mut cospend_others = Outcome::default();
    for tx in &population {
        let (vote, kinds) = fresh_vote(tx, corpus);
        let mut sorted = kinds.clone();
        sorted.sort();
        *kinds_seen.entry(format!("{sorted:?}")).or_default() += 1;
        let others = change_votes(tx).unwrap_or_default();
        let guess = combine_votes(&others);
        // ADR-0038: no vote where an output pays an input's address (that wallet reuses
        // addresses, so its change is not fresh and the payee's freshness says nothing).
        if let (Some(v), Some(change)) = (vote, reused_output(tx)) {
            // Without that exclusion: how it would vote on the known change.
            if v == change {
                reuse.right += 1
            } else {
                reuse.wrong += 1
            }
        }
        let vote = vote.filter(|_| !pays_input(tx));
        if let Some(v) = vote {
            fires += 1;
            let (lvl, agree) = match &guess {
                Some(g) => (
                    level(g.confidence),
                    if g.output == v { "agrees" } else { "differs" },
                ),
                None => ("no guess".to_string(), "alone"),
            };
            *versus.entry((lvl, agree.to_string())).or_default() += 1;
        }
        if reused_output(tx).is_none()
            && let Some(change) = cospent_output(tx, &txs, &spends)
        {
            cospend_cases += 1;
            score(&mut cospend_others, &others, change);
            if let Some(v) = vote {
                let alone = if guess.is_none() {
                    "alone"
                } else {
                    "with others"
                };
                let t = cospend_by.entry(alone).or_default();
                if v == change {
                    cospend.right += 1;
                    t.right += 1;
                } else {
                    cospend.wrong += 1;
                    t.wrong += 1;
                }
            }
        }
    }
    println!();
    println!(
        "## Fresh address (read {} from {}; ADR-0038 point 2)",
        corpus.read, corpus.host
    );
    println!();
    println!(
        "Transactions with two or three spendable outputs: {}; the signal votes in {fires}.",
        population.len()
    );
    println!();
    println!("| Outputs (fresh / used before / unknown) | Transactions |");
    println!("|---|---|");
    for (k, n) in &kinds_seen {
        println!("| {k} | {n} |");
    }
    println!();
    println!(
        "| Where it votes: the other signals' guess | Fresh agrees / differs / votes alone | Transactions |"
    );
    println!("|---|---|---|");
    for ((l, a), n) in &versus {
        println!("| {l} | {a} | {n} |");
    }
    println!();
    println!(
        "Known change by address reuse (before the exclusion above): fresh names it {} times, another output {} times.",
        reuse.right, reuse.wrong
    );
    println!(
        "Known change by co-spending (with the spends read): {cospend_cases} transactions; fresh names it {} times, another output {} times.",
        cospend.right, cospend.wrong
    );
    for (k, t) in &cospend_by {
        println!("  of which {k}: right {}, wrong {}", t.right, t.wrong);
    }
    print_outcome(
        "Co-spending with the spends read: the other signals",
        &cospend_others,
    );
}

async fn read_fresh() {
    let (txs, outspends) = load();
    let mut corpus = load_corpus().unwrap_or_else(|| Corpus {
        read: today(),
        host: "mempool.space".into(),
        ..Default::default()
    });
    let web = reqwest::Client::builder()
        .timeout(Duration::from_secs(60))
        .user_agent("chaintrail-change-eval")
        .build()
        .unwrap();
    let population = fresh_population(&txs);
    // The highest height each address is asked about.
    let mut wanted: BTreeMap<String, u64> = BTreeMap::new();
    for tx in &population {
        let h = tx.block.as_ref().unwrap().height;
        for o in tx.outputs.iter().filter(|o| o.script_type.is_spendable()) {
            if let Some(a) = &o.address {
                let e = wanted.entry(a.as_str().to_string()).or_insert(h);
                *e = (*e).max(h);
            }
        }
    }
    eprintln!(
        "{} transactions, {} addresses ({} already read)",
        population.len(),
        wanted.len(),
        wanted
            .keys()
            .filter(|a| corpus.addresses.contains_key(*a))
            .count()
    );
    let mut n = 0;
    for (a, max_h) in &wanted {
        if corpus.addresses.contains_key(a) {
            continue;
        }
        let url = format!("https://mempool.space/api/address/{a}/txs/summary");
        let list: Vec<SummaryEntry> =
            serde_json::from_slice(&get(&web, &url).await).unwrap_or_else(|e| panic!("{url}: {e}"));
        let complete = list.len() < SUMMARY_CAP;
        let txs: Vec<(String, u64)> = list
            .into_iter()
            .filter_map(|e| e.height.filter(|h| *h > 0).map(|h| (e.txid, h)))
            .filter(|(_, h)| h <= max_h)
            .collect();
        corpus
            .addresses
            .insert(a.clone(), History { complete, txs });
        n += 1;
        if n % 50 == 0 {
            save_corpus(&corpus);
            eprintln!("  {} of {} addresses", corpus.addresses.len(), wanted.len());
        }
    }
    save_corpus(&corpus);
    // Spends and spending transactions for co-spending.
    for tx in &population {
        if !outspends.contains_key(&tx.txid) && !corpus.outspends.contains_key(&tx.txid) {
            let url = format!("https://mempool.space/api/tx/{}/outspends", tx.txid);
            let body = String::from_utf8(get(&web, &url).await).unwrap();
            let s = ct_providers::esplora::parse_outspends_json(&body)
                .unwrap_or_else(|e| panic!("{url}: {e}"));
            corpus.outspends.insert(tx.txid.clone(), s);
        }
        let spends = outspends
            .get(&tx.txid)
            .or_else(|| corpus.outspends.get(&tx.txid))
            .cloned()
            .unwrap_or_default();
        for s in spends.iter().filter_map(|s| s.spending_txid.clone()) {
            if txs.contains_key(&s) || corpus.txs.contains_key(&s) {
                continue;
            }
            let url = format!("https://mempool.space/api/tx/{s}");
            let body = String::from_utf8(get(&web, &url).await).unwrap();
            let t = ct_providers::esplora::parse_tx_json(&body)
                .unwrap_or_else(|e| panic!("{url}: {e}"));
            corpus.txs.insert(s, t);
        }
        n += 1;
        if n % 50 == 0 {
            save_corpus(&corpus);
            eprintln!("  spends: {} transactions read", corpus.txs.len());
        }
    }
    slim(&mut corpus, &population, &outspends);
    save_corpus(&corpus);
    eprintln!("done");
}

/// Keep only what the measurement uses: of each address's history its oldest transaction and
/// those in the blocks it is asked about; of each spending transaction the inputs that spend
/// a population transaction's output or come from one of its input addresses (no outputs).
fn slim(corpus: &mut Corpus, population: &[&UtxoTx], stored: &BTreeMap<String, Vec<OutputSpend>>) {
    let mut heights: BTreeMap<String, BTreeSet<u64>> = BTreeMap::new();
    // spending txid -> (population txid, its input addresses)
    let mut keep: BTreeMap<String, Vec<(String, BTreeSet<String>)>> = BTreeMap::new();
    for tx in population {
        let h = tx.block.as_ref().unwrap().height;
        for o in tx.outputs.iter().filter(|o| o.script_type.is_spendable()) {
            if let Some(a) = &o.address {
                heights.entry(a.as_str().to_string()).or_default().insert(h);
            }
        }
        let ins: BTreeSet<String> = tx
            .inputs
            .iter()
            .filter_map(|i| i.address.as_ref().map(|a| a.as_str().to_string()))
            .collect();
        let spends = stored
            .get(&tx.txid)
            .or_else(|| corpus.outspends.get(&tx.txid));
        for s in spends
            .into_iter()
            .flatten()
            .filter_map(|s| s.spending_txid.clone())
        {
            keep.entry(s)
                .or_default()
                .push((tx.txid.clone(), ins.clone()));
        }
    }
    for (a, h) in corpus.addresses.iter_mut() {
        let asked = heights.get(a).cloned().unwrap_or_default();
        let oldest = h.txs.iter().map(|(_, ht)| *ht).min();
        let mut first = true;
        h.txs.sort_by_key(|(id, ht)| (*ht, id.clone()));
        h.txs.retain(|(_, ht)| {
            let k = asked.contains(ht) || (first && Some(*ht) == oldest);
            if Some(*ht) == oldest {
                first = false;
            }
            k
        });
    }
    for (id, t) in corpus.txs.iter_mut() {
        let why = keep.get(id).cloned().unwrap_or_default();
        t.outputs.clear();
        t.inputs.retain(|i| {
            why.iter().any(|(p, ins)| {
                i.prev_txid.as_deref() == Some(p.as_str())
                    || i.address.as_ref().is_some_and(|a| ins.contains(a.as_str()))
            })
        });
        for i in &mut t.inputs {
            i.witness_script = None;
        }
    }
}

/// One paced GET; on a rate limit or a server error waits a minute, then longer, six tries.
async fn get(web: &reqwest::Client, url: &str) -> Vec<u8> {
    let mut wait = Duration::from_secs(60);
    for attempt in 1..=6 {
        tokio::time::sleep(PACE).await;
        match web.get(url).send().await {
            Ok(r) if r.status().is_success() => match r.bytes().await {
                Ok(b) => return b.to_vec(),
                Err(e) => eprintln!("  {url}: {e} (try {attempt})"),
            },
            Ok(r) => eprintln!("  {url}: HTTP {} (try {attempt})", r.status()),
            Err(e) => eprintln!("  {url}: {e} (try {attempt})"),
        }
        tokio::time::sleep(wait).await;
        wait *= 2;
    }
    panic!("{url}: no answer after six tries; run again later to resume");
}

fn today() -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    ct_core::time::format_utc(now)[..10].to_string()
}

fn score(out: &mut Outcome, votes: &[ChangeVote], change: u32) {
    out.cases += 1;
    for v in votes {
        let t = out.per_signal.entry(signal_name(v.signal)).or_default();
        if v.output == change {
            t.right += 1;
        } else {
            t.wrong += 1;
        }
    }
    match combine_votes(votes) {
        Some(g) => {
            *out.guesses
                .entry((level(g.confidence), g.output == change))
                .or_default() += 1
        }
        None => out.none += 1,
    }
}

fn print_outcome(title: &str, o: &Outcome) {
    println!();
    println!("### {title}: {} transactions", o.cases);
    println!();
    println!("| Signal | Names the change | Names another output |");
    println!("|---|---|---|");
    for s in ChangeSignal::ALL {
        if let Some(t) = o.per_signal.get(signal_name(s)) {
            println!("| {} | {} | {} |", signal_name(s), t.right, t.wrong);
        }
    }
    println!();
    println!("| Combined guess | Right | Wrong |");
    println!("|---|---|---|");
    for l in ["High", "Medium", "Low"] {
        let r = o.guesses.get(&(l.to_string(), true)).copied().unwrap_or(0);
        let w = o.guesses.get(&(l.to_string(), false)).copied().unwrap_or(0);
        println!("| {l} | {r} | {w} |");
    }
    println!("| no guess | {} | |", o.none);
}

/// Whether any output pays an input's address.
fn pays_input(tx: &UtxoTx) -> bool {
    let inputs: BTreeSet<_> = tx
        .inputs
        .iter()
        .filter_map(|i| i.address.as_ref())
        .collect();
    tx.outputs
        .iter()
        .any(|o| o.address.as_ref().is_some_and(|a| inputs.contains(a)))
}

/// The one spendable output paying an input's address, if exactly one does.
fn reused_output(tx: &UtxoTx) -> Option<u32> {
    let inputs: BTreeSet<_> = tx
        .inputs
        .iter()
        .filter_map(|i| i.address.as_ref())
        .collect();
    let reused: Vec<_> = tx
        .outputs
        .iter()
        .filter(|o| o.script_type.is_spendable())
        .filter(|o| o.address.as_ref().is_some_and(|a| inputs.contains(a)))
        .collect();
    (reused.len() == 1).then(|| reused[0].index)
}

/// The one output spent together with a coin of one of `tx`'s input addresses (and with no
/// other output of `tx`), if exactly one is, with no output paying an input's address.
fn cospent_output(
    tx: &UtxoTx,
    txs: &BTreeMap<String, UtxoTx>,
    outspends: &BTreeMap<String, Vec<OutputSpend>>,
) -> Option<u32> {
    let inputs: BTreeSet<_> = tx
        .inputs
        .iter()
        .filter_map(|i| i.address.as_ref())
        .collect();
    if tx
        .outputs
        .iter()
        .any(|o| o.address.as_ref().is_some_and(|a| inputs.contains(a)))
    {
        return None;
    }
    let spends = outspends.get(&tx.txid)?;
    let mut hits = Vec::new();
    for o in tx.outputs.iter().filter(|o| o.script_type.is_spendable()) {
        let Some(spender) = spends
            .get(o.index as usize)
            .and_then(|s| s.spending_txid.as_ref())
            .and_then(|t| txs.get(t))
        else {
            continue;
        };
        let ours = |i: &ct_core::TxInput| i.prev_txid.as_deref() == Some(tx.txid.as_str());
        let other_output = spender
            .inputs
            .iter()
            .any(|i| ours(i) && i.prev_vout != o.index);
        let same_owner = spender
            .inputs
            .iter()
            .filter(|i| !ours(i))
            .any(|i| i.address.as_ref().is_some_and(|a| inputs.contains(a)));
        if same_owner && !other_output {
            hits.push(o.index);
        }
    }
    (hits.len() == 1).then(|| hits[0])
}

fn load() -> (BTreeMap<String, UtxoTx>, BTreeMap<String, Vec<OutputSpend>>) {
    let mut txs = BTreeMap::new();
    let mut outspends = BTreeMap::new();
    let mut add = |r: Recording| {
        for (k, v) in r.txs {
            txs.entry(k).or_insert(v);
        }
        for (k, v) in r.outspends {
            outspends.entry(k).or_insert(v);
        }
    };
    for set in ["bitcoin", "bitcoin-scenarios"] {
        let m = short::load_manifest(set).unwrap_or_else(|| panic!("no manifest for {set}"));
        for e in &m.traces {
            match short::read_trace(set, e).unwrap_or_else(|err| panic!("{err}")) {
                Trace::Bitcoin { recording, .. } => add(recording),
                Trace::Account { .. } => panic!("{set}/{}: not a Bitcoin trace", e.id),
            }
        }
    }
    let golden = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../ct-trace/tests/golden");
    let mut files: Vec<_> = std::fs::read_dir(&golden)
        .expect("golden recordings")
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .collect();
    files.sort();
    for p in files {
        let text = std::fs::read_to_string(&p).expect("read golden recording");
        add(serde_json::from_str(&text).unwrap_or_else(|e| panic!("{}: {e}", p.display())));
    }
    (txs, outspends)
}
