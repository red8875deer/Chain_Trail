//! The account reference implementation against the engine (ADR-0035 A.8).
//!
//! The reference (`reference_account/reference.rs`) recomputes an account trace's report from
//! its seed, settings and the data it read, by TRACING.md's rules alone; the engine's report
//! must equal it exactly in every field TRACING.md makes a rule. Two corpora:
//! - every recording of the Ethereum and Tron short-trace sets (the engine's report is today's
//!   replay of the recording, which the offline short-trace test proves equal to the stored
//!   one);
//! - deterministic synthetic graphs (`reference_account/generator.rs`), run through the engine
//!   by the testing provider and through the reference as plain data, with a tally of the
//!   documented rules they reach.
//!
//! Mutation tests: each deliberate error in the reference must make it differ from the engine
//! on at least one case where the unmutated reference agrees. Disagreements found are written
//! up in `reference_account/DISAGREEMENTS.md`, never waved through.
//!
//! `CT_REF_CASES=<n>` sets the number of synthetic graphs (default [`DEFAULT_CASES`]);
//! `CT_REF_SHOW=<n>` with `--ignored show_synthetic_case` prints one case in full.

mod short;

#[path = "reference_account/compare.rs"]
mod compare;
#[path = "reference_account/generator.rs"]
mod generator;
#[path = "reference_account/reference.rs"]
mod reference;

use ct_trace::NoLabels;
use ct_trace::account::{AccountSeed, AccountTraceConfig, trace_account};

use reference::{Coverage, Data, Mutations, RReport, Refusal};

/// The account sets of the short-trace set.
const ACCOUNT_SETS: [&str; 2] = ["ethereum", "tron"];

/// Synthetic graphs in a default run (keeps a debug run well under a minute).
const DEFAULT_CASES: u64 = 5_000;

/// Every documented rule the synthetic graphs must reach at least once.
const RULES: &[&str] = &[
    "direction.forward",
    "direction.backward",
    "rule.pro_rata",
    "rule.fifo",
    "rule.lifo",
    "rule.libr",
    "rule.poison",
    "ethereum.native_positions",
    "ethereum.token_log_index",
    "tron.block_order",
    "tron.shared_index",
    "seed.renumbered",
    "seed.several_transfers",
    "seed.zero_share",
    "seed.share",
    "seed.mixed_in",
    "key.reached_twice",
    "transfer.joined",
    "work.tie",
    "min.small_forward",
    "min.small_backward",
    "min.equal",
    "hop.forward_lead",
    "hop.only_step",
    "hop.backward_ended",
    "hop.backward_end_lead",
    "budget.histories",
    "budget.steps",
    "busy.address",
    "busy.seed_forward",
    "busy.seed_backward",
    "zero.destroyed",
    "zero.issued",
    "credit.forward",
    "credit.backward_part",
    "credit.backward_no_outflow",
    "asof.after",
    "asof.at",
    "bound.uncovered",
    "route.order_forward",
    "route.order_backward",
    "cap.transfer",
    "fees.traced",
    "dust.fact_lead",
    "data_error",
    "match.second_pass",
    "match.unmatched_added",
    "ended.recomputed",
    "increase.later_step",
    "over_allocated",
    "hop.lead_emptied",
    "budget.steps_ended_key",
];

struct Item {
    name: String,
    seed: AccountSeed,
    config: AccountTraceConfig,
    data: Data,
    /// The engine's report, reduced; or why it gave none.
    engine: Result<RReport, String>,
}

fn synthetic_count() -> u64 {
    std::env::var("CT_REF_CASES")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(DEFAULT_CASES)
}

/// Every recording of the account sets, with today's engine's report of it.
async fn recorded() -> (Vec<Item>, usize, Vec<String>) {
    let mut items = Vec::new();
    let mut listed = 0;
    let mut problems = Vec::new();
    for chain in ACCOUNT_SETS {
        let Some(m) = short::load_manifest(chain) else {
            problems.push(format!("{chain}: no manifest"));
            continue;
        };
        for e in &m.traces {
            listed += 1;
            let t = match short::read_trace(chain, e) {
                Ok(t) => t,
                Err(err) => {
                    problems.push(err);
                    continue;
                }
            };
            let engine = match short::replayed(&t).await {
                Ok(short::Trace::Account { report, .. }) => Ok(compare::normalize(&report)),
                Ok(_) => Err("not an account trace".into()),
                Err(err) => Err(err),
            };
            let short::Trace::Account {
                seed,
                config,
                recording,
                ..
            } = t
            else {
                problems.push(format!("{chain} {}: not an account trace", e.id));
                continue;
            };
            items.push(Item {
                name: format!("{chain} {}", e.id),
                seed,
                config,
                data: Data::from_recording(&recording),
                engine,
            });
        }
    }
    (items, listed, problems)
}

/// The fixed cases, then synthetic graphs 0..n, through the engine (testing provider) and as
/// data.
async fn synthetic(n: u64) -> Vec<Item> {
    let mut items = Vec::new();
    let extra = generator::EXTRA_CASES.iter().copied().filter(|&i| i >= n);
    let cases = generator::fixed_cases()
        .into_iter()
        .chain((0..n).chain(extra).map(generator::generate));
    for c in cases {
        let p = c.provider();
        let engine = trace_account(&p, &NoLabels, c.seed.clone(), c.config.clone(), &mut |_| {})
            .await
            .map(|r| compare::normalize(&r))
            .map_err(|e| e.to_string());
        items.push(Item {
            name: c.name.clone(),
            seed: c.seed.clone(),
            config: c.config.clone(),
            data: c.data().await,
            engine,
        });
    }
    items
}

enum Verdict {
    Same,
    BothRefused,
    Differ(Vec<String>),
    /// The reference gave no report where the engine did (or refused for another reason).
    Failed(String),
}

fn judge(item: &Item, m: Mutations, cov: &mut Coverage) -> Verdict {
    let r = reference::run(&item.seed, &item.config, &item.data, m, cov);
    match (r, &item.engine) {
        (Ok(a), Ok(b)) => {
            let d = compare::diff(&a, b);
            if d.is_empty() {
                Verdict::Same
            } else {
                Verdict::Differ(d)
            }
        }
        (Err(Refusal::Seed(_)), Err(_)) => Verdict::BothRefused,
        (Err(Refusal::Seed(why)), Ok(_)) => Verdict::Differ(vec![format!(
            "the reference refuses the seed ({why}); the engine traces it"
        )]),
        (Ok(_), Err(e)) => Verdict::Differ(vec![format!(
            "the engine refuses ({e}); the reference traces it"
        )]),
        (Err(other), _) => Verdict::Failed(format!("{other:?}")),
    }
}

/// The kinds of difference (the field, without list positions), each with its count and the
/// first case that shows it.
fn kinds(failures: &[(String, Vec<String>)]) -> String {
    let mut k: std::collections::BTreeMap<String, (usize, String)> = Default::default();
    for (name, d) in failures {
        for line in d {
            let field: String = line
                .split(':')
                .next()
                .unwrap_or("")
                .chars()
                .filter(|c| !c.is_ascii_digit())
                .collect();
            let e = k.entry(field).or_insert((0, name.clone()));
            e.0 += 1;
        }
    }
    k.iter()
        .map(|(f, (n, first))| format!("  {f}: {n} (first: {first})"))
        .collect::<Vec<_>>()
        .join("\n")
}

fn show(failures: &[(String, Vec<String>)], limit: usize) -> String {
    failures
        .iter()
        .take(limit)
        .map(|(name, d)| {
            format!(
                "{name}:\n    {}",
                d.iter()
                    .take(12)
                    .cloned()
                    .collect::<Vec<_>>()
                    .join("\n    ")
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[tokio::test]
async fn every_account_recording_matches_the_reference() {
    let (items, listed, mut problems) = recorded().await;
    let mut cov = Coverage::new();
    let mut compared = 0;
    let mut differ = Vec::new();
    for it in &items {
        match judge(it, Mutations::default(), &mut cov) {
            Verdict::Same => compared += 1,
            Verdict::BothRefused => problems.push(format!("{}: both refuse it", it.name)),
            Verdict::Differ(d) => {
                compared += 1;
                differ.push((it.name.clone(), d));
            }
            Verdict::Failed(why) => {
                problems.push(format!("{}: the reference refuses: {why}", it.name))
            }
        }
    }
    println!(
        "recordings: {compared} compared of {listed} listed, {} differ, {} problems",
        differ.len(),
        problems.len()
    );
    assert!(problems.is_empty(), "{}", problems.join("\n"));
    assert_eq!(compared, listed, "fewer recordings compared than listed");
    assert!(
        differ.is_empty(),
        "{} of {compared} recordings differ from the reference:\n{}",
        differ.len(),
        show(&differ, 10)
    );
}

#[tokio::test]
async fn synthetic_graphs_match_the_reference() {
    let n = synthetic_count();
    let items = synthetic(n).await;
    let mut cov = Coverage::new();
    let (mut same, mut both_refused) = (0, 0);
    let mut differ = Vec::new();
    let mut failed = Vec::new();
    for it in &items {
        match judge(it, Mutations::default(), &mut cov) {
            Verdict::Same => same += 1,
            Verdict::BothRefused => both_refused += 1,
            Verdict::Differ(d) => differ.push((it.name.clone(), d)),
            Verdict::Failed(why) => failed.push(format!("{}: {why}", it.name)),
        }
    }
    let missing: Vec<&str> = RULES
        .iter()
        .copied()
        .filter(|r| cov.get(r).copied().unwrap_or(0) == 0)
        .collect();
    println!(
        "synthetic: {} graphs ({n} generated, the rest fixed or extra), {same} the same, {both_refused} refused by both, {} differ, {} the reference could not run",
        items.len(),
        differ.len(),
        failed.len()
    );
    println!("coverage: {cov:?}");
    if !differ.is_empty() {
        println!("kinds of difference:\n{}", kinds(&differ));
        println!("differences:\n{}", show(&differ, 40));
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
    assert!(
        missing.is_empty(),
        "rules no synthetic graph reached: {missing:?}"
    );
    assert!(
        differ.is_empty(),
        "{} of {} synthetic graphs differ from the reference:\n{}",
        differ.len(),
        items.len(),
        show(&differ, 8)
    );
}

#[tokio::test]
async fn every_mutation_is_caught_by_a_difference() {
    let (mut items, _, _) = recorded().await;
    items.extend(synthetic(synthetic_count()).await);
    // Only cases where the unmutated reference agrees with the engine can show a mutation.
    let mut scratch = Coverage::new();
    let agreeing: Vec<&Item> = items
        .iter()
        .filter(|it| {
            matches!(
                judge(it, Mutations::default(), &mut scratch),
                Verdict::Same | Verdict::BothRefused
            )
        })
        .collect();
    let mut uncaught = Vec::new();
    for (name, m) in Mutations::all() {
        let (mut by_difference, mut only_by_failure) = (0, 0);
        for it in &agreeing {
            match judge(it, m, &mut scratch) {
                Verdict::Differ(_) => by_difference += 1,
                Verdict::Failed(_) => only_by_failure += 1,
                _ => {}
            }
        }
        println!(
            "mutation {name:?}: caught by a difference on {by_difference} cases, only by a failure on {only_by_failure}"
        );
        if by_difference == 0 {
            uncaught.push(name);
        }
    }
    assert!(
        uncaught.is_empty(),
        "mutations no comparison catches: {uncaught:?}"
    );
}

/// Prints one synthetic case in full (graph, settings, both reports).
#[tokio::test]
#[ignore]
async fn show_synthetic_case() {
    let Some(n) = std::env::var("CT_REF_SHOW")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
    else {
        return;
    };
    let c = generator::generate(n);
    println!("{}", c.name);
    println!("seed {:?}", c.seed);
    println!("config {:?}", c.config);
    println!("failing {:?} page {}", c.failing, c.page);
    for t in &c.txs {
        println!(
            "tx {} block {} pos {} from {} fee {} ok {}",
            t.hash,
            t.block.as_ref().unwrap().height,
            t.tx_index,
            t.from,
            t.fee,
            t.success
        );
        for x in &t.transfers {
            println!("    [{}] {} -> {} {}", x.index, x.from, x.to, x.amount.raw);
        }
    }
    let it = &synthetic_one(n).await;
    let mut cov = Coverage::new();
    let r = reference::run(
        &it.seed,
        &it.config,
        &it.data,
        Mutations::default(),
        &mut cov,
    );
    println!("reference: {r:#?}");
    println!("engine: {:#?}", it.engine);
    if let (Ok(a), Ok(b)) = (&r, &it.engine) {
        println!("diff: {:#?}", compare::diff(a, b));
    }
}

async fn synthetic_one(n: u64) -> Item {
    let c = generator::generate(n);
    let p = c.provider();
    let engine = trace_account(&p, &NoLabels, c.seed.clone(), c.config.clone(), &mut |_| {})
        .await
        .map(|r| compare::normalize(&r))
        .map_err(|e| e.to_string());
    Item {
        name: c.name.clone(),
        seed: c.seed.clone(),
        config: c.config.clone(),
        data: c.data().await,
        engine,
    }
}

/// Lists, for each rarely reached rule, the first synthetic graphs that reach it (by the
/// reference alone): `CT_REF_SEARCH=<n> … --ignored search_rare_rules`.
#[tokio::test]
#[ignore]
async fn search_rare_rules() {
    let n: u64 = std::env::var("CT_REF_SEARCH")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(2_000);
    let rare = [
        "over_allocated",
        "hop.lead_dropped",
        "hop.lead_emptied",
        "budget.steps_ended_key",
        "work.tie",
        "budget.steps",
        "route.order_forward",
        "route.order_backward",
    ];
    let mut found: std::collections::BTreeMap<&str, Vec<(usize, u64)>> = Default::default();
    for i in 0..n {
        let c = generator::generate(i);
        let data = c.data().await;
        let mut cov = Coverage::new();
        let _ = reference::run(&c.seed, &c.config, &data, Mutations::default(), &mut cov);
        for r in rare {
            if cov.contains_key(r) {
                found.entry(r).or_default().push((c.txs.len(), i));
            }
        }
    }
    for (r, mut v) in found {
        v.sort();
        println!(
            "{r}: {} graphs; smallest {:?}",
            v.len(),
            &v[..v.len().min(5)]
        );
    }
}
