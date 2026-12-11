//! Accuracy gate (ADR-0015, ADR-0035): every fact of every trace in the short-trace set,
//! checked live against the second sources, one test per chain (the gate runs them in
//! parallel jobs). Needs the network and, for Ethereum, the keys:
//! `CT_ALCHEMY_KEY=… CT_INFURA_KEY=… cargo test -p ct-verify --test short_traces_live -- --ignored --nocapture`.
//!
//! The rule (ADR-0035 A.9): a wrong fact in any attempt fails; a trace with unverified facts
//! is checked once more at the end, after a pause, and fails if any fact is still
//! unverified, and every fact that cleared only then is printed by name; stated gaps are
//! printed but do not fail. The Ethereum test stops at the first sign that Infura's daily
//! quota is spent.
//!
//! `CT_SHORT_PART=<k>/<n>` checks only part k of n: the traces at positions k, k + n, k + 2n …
//! of the manifest (counted from 1). The gate runs the Bitcoin set in parts, one after
//! another, each within a job's time limit: blockstream.info answers GitHub's runners slowly.
//! A part's pass says nothing about the whole set; the gate's statement needs every part.

mod short;

use std::time::{Duration, Instant};

use ct_verify::account::FactSource;
use ct_verify::account::eth::EthRpc;
use ct_verify::account::tron::{TronNode, Tronscan};
use ct_verify::btc::{EsploraProofs, ProofSource};
use ct_verify::{Severity, Tally, Verification};
use short::Trace;

/// Pause before the second attempt, so a host's passing trouble can pass. 90 s was too short
/// on GitHub's runners (2026-12-11): mempool.space left the same address lookups unanswered
/// before and after it.
const PAUSE: Duration = Duration::from_secs(300);

/// The Bitcoin hosts, asked more gently and more patiently than the app asks them: on GitHub's
/// runners, under the gate's load, mempool.space left some address lookups unanswered (five
/// tries each, by the time taken each running into the 30 s timeout), while a fresh runner asking
/// slowly got every one of them in under a second (2026-12-11). Half the app's pace, longer to answer and one more try; the facts and
/// the rule that checks them are the same.
fn bitcoin_http() -> ct_providers::HttpClient {
    let mut config = ct_providers::public_http_config();
    for host in ["mempool.space", "blockstream.info"] {
        config
            .host_intervals
            .insert(host.to_string(), Duration::from_millis(500));
        config
            .host_timeouts
            .insert(host.to_string(), Duration::from_secs(45));
    }
    config.max_retries = 5;
    ct_providers::HttpClient::new(config).unwrap()
}

#[tokio::test]
#[ignore = "live: checks the Bitcoin short traces against mempool.space and blockstream.info"]
async fn bitcoin_short_traces_have_no_wrong_facts() {
    check_bitcoin("bitcoin").await;
}

#[tokio::test]
#[ignore = "live: checks the Bitcoin scenario set against mempool.space and blockstream.info"]
async fn bitcoin_scenarios_have_no_wrong_facts() {
    check_bitcoin("bitcoin-scenarios").await;
}

async fn check_bitcoin(set: &str) {
    let http = bitcoin_http();
    let a = EsploraProofs::mempool_space(http.clone());
    let b = EsploraProofs::blockstream(http);
    let sources: [&dyn ProofSource; 2] = [&a, &b];
    check_set(set, async |t: &Trace| match t {
        Trace::Bitcoin { recording, .. } => {
            ct_verify::btc::verify_recording(
                recording,
                recording.tip_height,
                &sources,
                0,
                &mut |_| {},
            )
            .await
        }
        Trace::Account { .. } => panic!("an account trace in the Bitcoin set"),
    })
    .await;
}

#[tokio::test]
#[ignore = "live: checks the Ethereum short traces against Infura, Alchemy and a public node"]
async fn ethereum_short_traces_have_no_wrong_facts() {
    let http = ct_providers::default_http_client().unwrap();
    let key = |var: &str| {
        std::env::var(var)
            .ok()
            .filter(|k| !k.trim().is_empty())
            .unwrap_or_else(|| panic!("set {var}: nothing else checks these Ethereum facts"))
    };
    let infura = EthRpc::infura(key("CT_INFURA_KEY"), http.clone())
        .with_names(std::sync::Arc::new(http.clone()));
    let alchemy = EthRpc::alchemy(key("CT_ALCHEMY_KEY"), http.clone());
    let node = EthRpc::publicnode(http);
    let sources: [&dyn FactSource; 3] = [&infura, &alchemy, &node];
    check_set("ethereum", async |t: &Trace| account(t, &sources).await).await;
}

#[tokio::test]
#[ignore = "live: checks the Ethereum scenario set (ADR-0035 A.14) against Infura, Alchemy and a public node"]
async fn ethereum_scenarios_have_no_wrong_facts() {
    let http = ct_providers::default_http_client().unwrap();
    let infura = EthRpc::infura(eth_key("CT_INFURA_KEY"), http.clone())
        .with_names(std::sync::Arc::new(http.clone()));
    let alchemy = EthRpc::alchemy(eth_key("CT_ALCHEMY_KEY"), http.clone());
    let node = EthRpc::publicnode(http);
    let sources: [&dyn FactSource; 3] = [&infura, &alchemy, &node];
    check_set("ethereum-scenarios", async |t: &Trace| {
        account(t, &sources).await
    })
    .await;
}

/// The rollups' scenario sets, each against Infura's node for its chain (the only second
/// source there, ADR-0026); in the Ethereum job, which has the keys.
#[tokio::test]
#[ignore = "live: checks the Arbitrum One, OP Mainnet and Base scenario sets (ADR-0035 A.14) against Infura's nodes"]
async fn ethereum_rollup_scenarios_have_no_wrong_facts() {
    let http = ct_providers::default_http_client().unwrap();
    for (set, chain) in ROLLUP_SCENARIO_SETS {
        if short::load_manifest(set).is_none() {
            panic!("no {set} set");
        }
        let node = EthRpc::infura_on(chain, eth_key("CT_INFURA_KEY"), http.clone())
            .expect("an Infura node for the rollup")
            .with_names(std::sync::Arc::new(http.clone()));
        let sources: [&dyn FactSource; 1] = [&node];
        check_set(set, async |t: &Trace| account(t, &sources).await).await;
    }
}

/// The rollups' scenario sets and their chains.
const ROLLUP_SCENARIO_SETS: [(&str, ct_core::Chain); 3] = [
    ("arbitrum-scenarios", ct_core::Chain::Arbitrum),
    ("optimism-scenarios", ct_core::Chain::Optimism),
    ("base-scenarios", ct_core::Chain::Base),
];

fn eth_key(var: &str) -> String {
    std::env::var(var)
        .ok()
        .filter(|k| !k.trim().is_empty())
        .unwrap_or_else(|| panic!("set {var}: nothing else checks these Ethereum facts"))
}

fn tron_sources() -> (TronNode, Tronscan) {
    let env = |name: &str| {
        std::env::var(name)
            .ok()
            .map(|k| k.trim().to_string())
            .filter(|k| !k.is_empty())
    };
    let keys = ct_providers::HostKeys::default();
    ct_providers::set_tron_keys(&keys, env("CT_TRONGRID_KEY"), env("CT_TRONSCAN_KEY"));
    let http = ct_providers::http_client_with_keys(keys).unwrap();
    (TronNode::trongrid(http.clone()), Tronscan::mainnet(http))
}

#[tokio::test]
#[ignore = "live: checks the Tron short traces against the TronGrid node API and Tronscan"]
async fn tron_short_traces_have_no_wrong_facts() {
    let (node, scan) = tron_sources();
    let sources: [&dyn FactSource; 2] = [&node, &scan];
    check_set("tron", async |t: &Trace| account(t, &sources).await).await;
}

#[tokio::test]
#[ignore = "live: checks the Tron scenario set (ADR-0035 A.14) against the TronGrid node API and Tronscan"]
async fn tron_scenarios_have_no_wrong_facts() {
    let (node, scan) = tron_sources();
    let sources: [&dyn FactSource; 2] = [&node, &scan];
    check_set("tron-scenarios", async |t: &Trace| {
        account(t, &sources).await
    })
    .await;
}

async fn account(t: &Trace, sources: &[&dyn FactSource]) -> Verification {
    match t {
        Trace::Account { recording, .. } => {
            ct_verify::account::verify_account_recording(recording, sources, 0, &mut |_| {}).await
        }
        Trace::Bitcoin { .. } => panic!("a Bitcoin trace in an account set"),
    }
}

/// Infura answers HTTP 402 once the key's daily credits are spent: everything after that
/// would only be "unverified".
fn quota_spent(v: &Verification) -> bool {
    v.findings
        .iter()
        .any(|f| f.severity == Severity::Unverified && f.detail.contains("402"))
}

/// `CT_SHORT_PART=<k>/<n>`: part k of n (1 ≤ k ≤ n), or the whole set when unset.
fn part() -> Option<(usize, usize)> {
    let v = std::env::var("CT_SHORT_PART").ok()?;
    let v = v.trim();
    if v.is_empty() {
        return None;
    }
    let parsed = v
        .split_once('/')
        .and_then(|(k, n)| Some((k.trim().parse().ok()?, n.trim().parse().ok()?)));
    match parsed {
        Some((k, n)) if k >= 1 && k <= n => Some((k, n)),
        _ => panic!("CT_SHORT_PART must be <k>/<n> with 1 <= k <= n, not {v:?}"),
    }
}

async fn check_set(chain: &str, check: impl AsyncFn(&Trace) -> Verification) {
    let m = short::load_manifest(chain).unwrap_or_else(|| panic!("no {chain} short-trace set"));
    assert!(!m.traces.is_empty(), "the {chain} set is empty");
    let part = part();
    let entries: Vec<_> = m
        .traces
        .iter()
        .enumerate()
        .filter(|(i, _)| part.is_none_or(|(k, n)| i % n == k - 1))
        .map(|(_, e)| e)
        .collect();
    let in_part = entries.len();
    if let Some((k, n)) = part {
        assert!(
            in_part > 0,
            "part {k}/{n} of the {chain} set holds no trace"
        );
        println!(
            "== {chain}: part {k}/{n}: {in_part} of the set's {} traces",
            m.traces.len()
        );
    }
    let start = Instant::now();
    let mut failures = Vec::new();
    let mut again = Vec::new();
    let mut total = Totals::default();
    for e in entries {
        let t = match short::read_trace(chain, e) {
            Ok(t) => t,
            Err(err) => {
                failures.push(err);
                continue;
            }
        };
        let v = check(&t).await;
        print_trace(&e.id, &v);
        if quota_spent(&v) {
            failures.push(format!(
                "{}: Infura's daily quota is spent (HTTP 402): run the gate again after 00:00 UTC",
                e.id
            ));
            break;
        }
        if v.count(Severity::Mismatch) > 0 {
            failures.push(format!("{}: {:#?}", e.id, wrong(&v)));
        } else if v.count(Severity::Unverified) > 0 {
            again.push((e, t, v));
            continue;
        }
        total.add(&v);
    }
    if !again.is_empty() && failures.is_empty() {
        println!(
            "== {chain}: {} trace(s) with unverified facts, checked again after {} s",
            again.len(),
            PAUSE.as_secs()
        );
        tokio::time::sleep(PAUSE).await;
        for (e, t, first) in again {
            let v = check(&t).await;
            print_trace(&format!("{} (second attempt)", e.id), &v);
            if v.count(Severity::Mismatch) > 0 {
                failures.push(format!("{} (second attempt): {:#?}", e.id, wrong(&v)));
            } else if v.count(Severity::Unverified) > 0 {
                failures.push(format!(
                    "{}: still unverified: {:#?}",
                    e.id,
                    v.findings
                        .iter()
                        .filter(|f| f.severity == Severity::Unverified)
                        .collect::<Vec<_>>()
                ));
            } else {
                for f in first
                    .findings
                    .iter()
                    .filter(|f| f.severity == Severity::Unverified)
                {
                    println!(
                        "   cleared on the second attempt: {}: {}",
                        f.subject, f.detail
                    );
                }
            }
            total.add(&v);
        }
    }
    let n = m.traces.len();
    let checked = match part {
        Some((k, parts)) => format!("part {k}/{parts}, {in_part} of {n} traces"),
        None => format!("{n} traces"),
    };
    println!(
        "== {chain}: {checked} in {:.0} min; transactions {}; histories {}; addresses {}; spends {}",
        start.elapsed().as_secs_f64() / 60.0,
        tally(&total.transactions),
        tally(&total.histories),
        tally(&total.addresses),
        tally(&total.spends),
    );
    if let (true, Some((k, parts))) = (failures.is_empty(), part) {
        // Only every part together is the sample the statement below is about.
        println!(
            "== {chain}: no wrong fact in part {k}/{parts}; the statement for all {n} traces needs every part to pass on this commit"
        );
    } else if failures.is_empty() && chain.ends_with("-scenarios") {
        // Chosen, not sampled: no share follows from them.
        println!("== {chain}: no wrong fact in {n} chosen scenarios");
    } else if failures.is_empty() {
        println!(
            "== {chain}: no wrong fact in {n} traces: at 95% confidence, fewer than {:.1}% of such traces read a wrong fact (3/n)",
            300.0 / n as f64
        );
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

fn wrong(v: &Verification) -> Vec<&ct_verify::Finding> {
    v.findings
        .iter()
        .filter(|f| f.severity == Severity::Mismatch)
        .collect()
}

#[derive(Default)]
struct Totals {
    transactions: Tally,
    histories: Tally,
    addresses: Tally,
    spends: Tally,
}

impl Totals {
    fn add(&mut self, v: &Verification) {
        for (t, x) in [
            (&mut self.transactions, &v.transactions),
            (&mut self.histories, &v.histories),
            (&mut self.addresses, &v.addresses),
            (&mut self.spends, &v.spends),
        ] {
            t.checked += x.checked;
            t.proved += x.proved;
            t.agreed += x.agreed;
            t.mismatched += x.mismatched;
            t.unverified += x.unverified;
        }
    }
}

fn tally(t: &Tally) -> String {
    format!(
        "{} checked ({} proved, {} agreed, {} wrong, {} unverified)",
        t.checked, t.proved, t.agreed, t.mismatched, t.unverified
    )
}

/// One line per trace, and its findings and gaps (the gate's summary shows these lines).
fn print_trace(id: &str, v: &Verification) {
    println!(
        "   {id}: transactions {}/{}, spends {}/{}, histories {}/{}, addresses {}/{} confirmed",
        v.transactions.proved + v.transactions.agreed,
        v.transactions.checked,
        v.spends.proved + v.spends.agreed,
        v.spends.checked,
        v.histories.proved + v.histories.agreed,
        v.histories.checked,
        v.addresses.proved + v.addresses.agreed,
        v.addresses.checked,
    );
    for f in v.findings.iter().filter(|f| f.severity != Severity::Note) {
        println!("   {id}: {:?} {}: {}", f.severity, f.subject, f.detail);
    }
    for g in &v.gaps {
        println!("   {id}: gap: {g}");
    }
}
