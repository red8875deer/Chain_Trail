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
//! `cargo run -p ct-verify --example change_eval` prints Markdown tables.

#[path = "../tests/short/mod.rs"]
mod short;

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use ct_core::{Confidence, OutputSpend, UtxoTx};
use ct_heuristics::btc::{ChangeSignal, ChangeVote, change_votes, combine_votes};
use ct_trace::testing::Recording;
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
