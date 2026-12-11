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
//!   documented rules they reach (fixed cases make the rarest choices decisive); among them
//!   checked graphs (`generate_checked`: several assets, address checks on, contracts, busy
//!   wallets, deposit addresses, swaps and WETH; §4.5 rules 13 to 18; labels on in about half,
//!   rules 19 to 22), one per [`CHECKED_PER`] generated graphs; and bridge graphs
//!   (`generate_bridge`: labels on, forward, transfers into a labelled bridge with its records;
//!   rules 23 to 25), one per [`BRIDGE_PER`]. The engine runs in a task of its own: a panic is a
//!   difference, not a crash.
//!
//! Where both refuse a seed, the refusal must be of the same kind: the reference's is one of
//! rule 1's conditions, and the engine must refuse the caller's input
//! (`ProviderError::InvalidInput`; DISAGREEMENTS.md, interpretation 23).
//!
//! Mutation tests: each deliberate error in the reference must make it differ from the engine
//! on at least one case where the unmutated reference agrees. Disagreements found are written
//! up in `reference_account/DISAGREEMENTS.md`, never waved through.
//!
//! The reference's arithmetic (the 256-bit products, §5.1's Split and Apportion, each rule's
//! replay and the lower bound) uses the standard algorithms (schoolbook multiplication and
//! long division; the replays as §5.1 words them). It is pinned independently of the engine by
//! `reference::tests::integer_splits`, whose expected values were worked out by hand from
//! §5.1 and are written as literal numbers (one small history under every rule).
//!
//! `CT_REF_CASES=<n>` sets the number of synthetic graphs (default [`DEFAULT_CASES`]; a tenth
//! as many graphs of 18-decimal tokens with amounts past 2^64 are added);
//! `CT_REF_SHOW=<n>` (`w<n>` a wide graph, `c<n>` a checked graph, `f<n>` a fixed case) with
//! `show_synthetic_case -- --nocapture` prints one case in full (`CT_REF_MUTATION=<part of a
//! mutation's name>`: against the mutated reference). That tool and `search_rare_rules` do
//! nothing unless their variable is set; they are not `#[ignore]`d, because an ignored test
//! here is a live check the accuracy gate runs (its jobs take them by name).

mod short;

#[path = "reference_account/compare.rs"]
mod compare;
#[path = "reference_account/generator.rs"]
mod generator;
#[path = "reference_account/reference.rs"]
mod reference;

use ct_providers::ProviderError;
use ct_trace::account::{AccountSeed, AccountTraceConfig, trace_account};

use reference::{Coverage, Data, Mutations, RReport, Refusal, SeedRefusal};

/// The account sets of the short-trace set: the sampled sets and the scenario sets (ADR-0035
/// A.14).
const ACCOUNT_SETS: [&str; 7] = [
    "ethereum",
    "tron",
    "ethereum-scenarios",
    "arbitrum-scenarios",
    "optimism-scenarios",
    "base-scenarios",
    "tron-scenarios",
];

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
    // Rule 1 seeds and refusals (`refused.*`: both refuse, the engine the caller's input).
    "seed.self_transfer",
    "seed.other_assets",
    "seed.no_transfer",
    "seed.share_zero",
    "seed.share_above",
    "seed.unconfirmed_without_as_of",
    "refused.unconfirmed",
    "refused.not_confirmed_as_of",
    "refused.failed",
    "refused.no_transfer",
    "refused.share",
    "refused.minimum",
    // Each a case where the rule's choice changes the report.
    "hop.lead_dropped",
    "hop.lead_route_retaken",
    "route.equal_largest",
    "split.wide",
    "apportion.all_zero",
    "poison.equal_holdings",
    "match.amount_decides",
    "ended.over_allocated",
    "ended.earlier_time",
    "rest.mixing_fewest_hops",
    "rest.none_held",
    "rest.route_kept",
    // Evidence TRACING.md gives exactly.
    "evidence.at_rest",
    "evidence.not_followed",
    "evidence.busy_history",
    // Address checks (rules 13 to 15).
    "checks.on",
    "checks.read_before",
    "checks.budget_spent",
    "checks.failed",
    "contract.named",
    "contract.named_source",
    "contract.unnamed",
    "contract.wallet",
    "contract.wallet_source_not_enough",
    "contract.wallet_code_hash",
    // Labels and bridges (rules 19 to 25).
    "label.found",
    "label.no_entity",
    "label.below_stop",
    "label.sanctioned_person",
    "label.stop",
    "label.backward_dex",
    "label.backward_swap_key",
    "label.start",
    "label.start_contract",
    "label.start_bridge",
    "label.followed_through",
    "label.followed_busy",
    "label.followed_counts_skipped",
    "label.seen_again",
    "label.swap_not_tested",
    "swap.label_named",
    "deposit.label_not_collecting",
    "deposit.label_service",
    "deposit.labelled",
    "deposit.label_lower",
    "bridge.lead",
    "bridge.seed_entries",
    "bridge.entry_joined",
    "bridge.several_exits",
    "bridge.tron",
    "bridge.no_entity",
    "bridge.no_records_read",
    "bridge.no_records",
    "bridge.other_bridge",
    "bridge.other_asset",
    "bridge.none_for_transfer",
    "bridge.alias",
    "bridge.pairing",
    "bridge.wormhole_named",
    "bridge.unstated_fee",
    "bridge.unstated_fee_one",
    "bridge.ambiguous",
    "bridge.identical",
    "bridge.identical_arrival",
    "bridge.recorded",
    "bridge.recorded_paired",
    "pair.no_fee",
    "pair.mixed",
    "pair.not_among",
    "pair.count",
    "pair.paired",
    "wormhole.not_among",
    "wormhole.own_count",
    "wormhole.count",
    "wormhole.paired",
    "passes.recording_to_bridge",
    "passes.unstated",
    "passes.received_differs",
    "passes.from_balance",
    "passes.kept",
    "passes.ok",
    "bridge.weth_paid",
    "bridge.wormhole_ether",
    "weth.also_ether",
    "weth.count",
    "weth.mixed",
    "weth.no_fee",
    "weth.paired",
    "weth.unpaid",
    "weth.weth_of_bridge",
    "weth.wrap_count",
    "wh.count",
    "wh.credits",
    "wh.fee_unknown",
    "wh.from_bridge",
    "wh.moves",
    "wh.other_contract",
    "wh.paired",
    "wh.two_contracts",
    "wh.weth_of_bridge",
    "rollup.brought_from_ethereum",
    "unlisted.backward_other",
    "unlisted.backward_small",
    "unlisted.contract",
    "unlisted.contract_explained",
    "unlisted.contract_unexplained",
    "unlisted.cut_as_of",
    "unlisted.facts_from_check",
    "unlisted.forward_other",
    "unlisted.history",
    "unlisted.hop_limit_inflow",
    "unlisted.kept_missing",
    "unlisted.lead",
    "unlisted.lead_fewer_hops",
    "unlisted.lead_merged",
    "unlisted.left",
    "unlisted.missing_inflow",
    "unlisted.missing_rest",
    "unlisted.other",
    "unlisted.placed",
    "unlisted.placing",
    "unlisted.reads_at_max",
    "unlisted.run_zero",
    "unlisted.same_block",
    "unlisted.split",
    "unlisted.too_many",
    "contract.other_code_hash",
    "contract.seed_forward",
    "contract.backward_swap_key",
    "busy.counts_medium",
    "busy.counts_high",
    "busy.counts_below_stop",
    "busy.counts_seed_exempt",
    "busy.counts_at_least",
    "deposit.medium",
    "deposit.high",
    "deposit.two_recipients",
    "deposit.not_service",
    "deposit.leftover_boundary",
    "deposit.leftover_over",
    "deposit.gas_from_collector",
    "deposit.gas_other",
    "deposit.gas_none",
    "deposit.balance_past_max",
    "sum.stopped",
    // Swaps (rules 16 to 18) and keys in several assets.
    "key.second_asset",
    "swap.forward",
    "swap.two_outputs",
    "swap.other_sender",
    "swap.raised",
    "swap.seed_address",
    "swap.sent_lookup",
    "swap.counted_once",
    "swap.no_return",
    "swap.small_not_tested",
    "swap.key_reached_again",
    "asset.renamed",
    "swap.wrap",
    "swap.unwrap",
    "swap.backward",
    "swap.backward_not_swap",
    "swap.backward_two_given",
    "swap.backward_raised",
    "swap.backward_again",
    "swap.backward_at_hop_limit",
    "swap.backward_no_tests",
];

/// Rules a generated graph (not only a fixed case) must reach.
const GENERATED_RULES: &[&str] = &["hop.lead_emptied", "ended.earlier_time"];

struct Item {
    name: String,
    /// Made by the generator (not a fixed case or a recording).
    generated: bool,
    seed: AccountSeed,
    config: AccountTraceConfig,
    data: Data,
    /// The engine's report, reduced; or why it gave none.
    engine: Result<RReport, EngineRefusal>,
}

/// Why the engine gave no report.
#[derive(Debug)]
struct EngineRefusal {
    /// It refused the caller's input (`ProviderError::InvalidInput`): the kind of refusal
    /// rule 1's conditions are (DISAGREEMENTS.md, interpretation 23).
    invalid_input: bool,
    text: String,
}

impl std::fmt::Display for EngineRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.text)
    }
}

fn synthetic_count() -> u64 {
    std::env::var("CT_REF_CASES")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(DEFAULT_CASES)
}

/// Every recording of the account sets, with today's engine's report of it, and how many
/// each set lists.
async fn recorded() -> (Vec<Item>, Vec<(&'static str, usize)>, Vec<String>) {
    let mut items = Vec::new();
    let mut listed = Vec::new();
    let mut problems = Vec::new();
    for chain in ACCOUNT_SETS {
        let Some(m) = short::load_manifest(chain) else {
            problems.push(format!("{chain}: no manifest"));
            listed.push((chain, 0));
            continue;
        };
        listed.push((chain, m.traces.len()));
        for e in &m.traces {
            let t = match short::read_trace(chain, e) {
                Ok(t) => t,
                Err(err) => {
                    problems.push(err);
                    continue;
                }
            };
            let engine = match short::replayed(&t).await {
                Ok(short::Trace::Account { report, .. }) => Ok(compare::normalize(&report)),
                Ok(_) => Err("not an account trace".to_string()),
                Err(err) => Err(err),
            }
            .map_err(|text| EngineRefusal {
                invalid_input: false,
                text,
            });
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
                generated: false,
                seed,
                config,
                data: Data::from_recording(&recording),
                engine,
            });
        }
    }
    (items, listed, problems)
}

/// The fixed cases, then synthetic graphs 0..n, wide graphs 0..n/10, checked graphs
/// 0..n/CHECKED_PER and the extra graphs, as cases (made one at a time: a large run never holds
/// them all).
fn synthetic_cases(n: u64) -> impl Iterator<Item = (generator::Case, bool)> {
    let extra = generator::EXTRA_CASES
        .iter()
        .copied()
        .filter(move |&i| i >= n);
    let wide = n / 10;
    let extra_wide = generator::EXTRA_WIDE_CASES
        .iter()
        .copied()
        .filter(move |&i| i >= wide);
    generator::fixed_cases()
        .into_iter()
        .map(|c| (c, false))
        .chain((0..n).chain(extra).map(|i| (generator::generate(i), true)))
        .chain(
            (0..wide)
                .chain(extra_wide)
                .map(|i| (generator::generate_wide(i), true)),
        )
        .chain((0..checked_count(n)).map(|i| (generator::generate_checked(i), true)))
        .chain((0..n / BRIDGE_PER).map(|i| (generator::generate_bridge(i), true)))
        .chain((0..n / ROLLUP_PER).map(|i| (generator::generate_rollup(i), true)))
}

/// Checked graphs (address checks on, several assets) per generated graph: one in
/// `CHECKED_PER`.
const CHECKED_PER: u64 = 3;

/// Bridge graphs (labels on, transfers into a labelled bridge) per generated graph.
const BRIDGE_PER: u64 = 5;

/// Rollup graphs (rules 26 to 29: unlisted ether placed by balance) per generated graph.
const ROLLUP_PER: u64 = 4;

fn checked_count(n: u64) -> u64 {
    n / CHECKED_PER
}

async fn item(c: generator::Case, generated: bool) -> Item {
    let p = c.provider();
    let labels = c.label_lookup();
    let (seed, config) = (c.seed.clone(), c.config.clone());
    // In a task of its own, so that an engine that panics is a difference, not a crash.
    let run = tokio::spawn(async move {
        trace_account(&p, &labels, seed, config, &mut |_| {})
            .await
            .map(|r| compare::normalize(&r))
            .map_err(|e| EngineRefusal {
                invalid_input: matches!(e, ProviderError::InvalidInput(_)),
                text: e.to_string(),
            })
    })
    .await;
    let engine = run.unwrap_or_else(|e| {
        Err(EngineRefusal {
            invalid_input: false,
            text: format!("the engine panicked: {e}"),
        })
    });
    Item {
        name: c.name.clone(),
        generated,
        seed: c.seed.clone(),
        config: c.config.clone(),
        data: c.data().await,
        engine,
    }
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
        (Err(Refusal::Seed(k)), Err(e)) => {
            cov_refusal(cov, k);
            // The same kind: a refusal of the caller's input. TRACING.md gives rule 1's
            // conditions, not the refusals' texts, so which condition the text names is not
            // compared (DISAGREEMENTS.md, interpretation 23).
            if e.invalid_input {
                Verdict::BothRefused
            } else {
                Verdict::Differ(vec![format!(
                    "refusal: the reference refuses the seed ({k:?}), the engine fails otherwise ({e})"
                )])
            }
        }
        (Err(Refusal::Seed(why)), Ok(_)) => Verdict::Differ(vec![format!(
            "the reference refuses the seed ({why:?}); the engine traces it"
        )]),
        (Ok(_), Err(e)) => Verdict::Differ(vec![format!(
            "the engine refuses ({e}); the reference traces it"
        )]),
        (Err(other), _) => Verdict::Failed(format!("{other:?}")),
    }
}

fn cov_refusal(cov: &mut Coverage, k: SeedRefusal) {
    let rule = match k {
        SeedRefusal::Unconfirmed => "refused.unconfirmed",
        SeedRefusal::NotConfirmedAsOf => "refused.not_confirmed_as_of",
        SeedRefusal::Failed => "refused.failed",
        SeedRefusal::NoTransfer => "refused.no_transfer",
        SeedRefusal::Share => "refused.share",
        SeedRefusal::Minimum => "refused.minimum",
    };
    *cov.entry(rule).or_default() += 1;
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
    let mut compared: std::collections::BTreeMap<&str, usize> = Default::default();
    let mut differ = Vec::new();
    for it in &items {
        let chain = ACCOUNT_SETS
            .iter()
            .copied()
            .find(|c| it.name.starts_with(&format!("{c} ")))
            .expect("a set's recording");
        match judge(it, Mutations::default(), &mut cov) {
            Verdict::Same => *compared.entry(chain).or_default() += 1,
            Verdict::BothRefused => problems.push(format!("{}: both refuse it", it.name)),
            Verdict::Differ(d) => {
                *compared.entry(chain).or_default() += 1;
                differ.push((it.name.clone(), d));
            }
            Verdict::Failed(why) => {
                problems.push(format!("{}: the reference refuses: {why}", it.name))
            }
        }
    }
    for (chain, n) in &listed {
        let c = compared.get(chain).copied().unwrap_or(0);
        println!("recordings {chain}: {c} compared of {n} listed");
        if *n == 0 {
            problems.push(format!("{chain}: the set lists no recording"));
        }
        if c != *n {
            problems.push(format!("{chain}: {c} compared of {n} listed"));
        }
    }
    println!(
        "recordings: {} compared, {} differ, {} problems",
        compared.values().sum::<usize>(),
        differ.len(),
        problems.len()
    );
    assert!(problems.is_empty(), "{}", problems.join("\n"));
    let compared: usize = compared.values().sum();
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
    let mut cov = Coverage::new();
    let mut generated_cov = Coverage::new();
    let (mut count, mut same, mut both_refused) = (0, 0, 0);
    let mut differ = Vec::new();
    let mut failed = Vec::new();
    for (c, generated) in synthetic_cases(n) {
        let it = &item(c, generated).await;
        count += 1;
        let mut one = Coverage::new();
        match judge(it, Mutations::default(), &mut one) {
            Verdict::Same => same += 1,
            Verdict::BothRefused => both_refused += 1,
            Verdict::Differ(d) => differ.push((it.name.clone(), d)),
            Verdict::Failed(why) => failed.push(format!("{}: {why}", it.name)),
        }
        for (r, c) in one {
            *cov.entry(r).or_default() += c;
            if it.generated {
                *generated_cov.entry(r).or_default() += c;
            }
        }
    }
    let mut missing: Vec<String> = RULES
        .iter()
        .copied()
        .filter(|r| cov.get(r).copied().unwrap_or(0) == 0)
        .map(String::from)
        .collect();
    missing.extend(
        GENERATED_RULES
            .iter()
            .filter(|r| generated_cov.get(*r).copied().unwrap_or(0) == 0)
            .map(|r| format!("{r} (by a generated graph)")),
    );
    println!(
        "synthetic: {count} graphs ({n} generated, {} wide, the rest fixed or extra), {same} the same, {both_refused} refused by both (same refusal), {} differ, {} the reference could not run",
        n / 10,
        differ.len(),
        failed.len()
    );
    println!("coverage: {cov:?}");
    if !differ.is_empty() {
        println!("kinds of difference:\n{}", kinds(&differ));
        println!("differences:\n{}", show(&differ, 40));
    }
    // Every problem at once: an open disagreement must not hide the others.
    let mut problems = Vec::new();
    if !failed.is_empty() {
        problems.push(format!(
            "the reference could not run {} graphs (an open disagreement or a gap):\n{}",
            failed.len(),
            failed.join("\n")
        ));
    }
    if !missing.is_empty() {
        problems.push(format!("rules no synthetic graph reached: {missing:?}"));
    }
    if !differ.is_empty() {
        problems.push(format!(
            "{} of {count} synthetic graphs differ from the reference:\n{}",
            differ.len(),
            show(&differ, 8)
        ));
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

#[tokio::test]
async fn every_mutation_is_caught_by_a_difference() {
    let mutations = Mutations::all();
    // Per mutation: cases caught by a difference, cases caught only by a failure.
    let mut caught = vec![(0u32, 0u32); mutations.len()];
    let mut scratch = Coverage::new();
    let mut count = |it: &Item| {
        // Only cases where the unmutated reference agrees with the engine can show a mutation.
        if !matches!(
            judge(it, Mutations::default(), &mut scratch),
            Verdict::Same | Verdict::BothRefused
        ) {
            return;
        }
        for (i, (_, m)) in mutations.iter().enumerate() {
            match judge(it, *m, &mut scratch) {
                Verdict::Differ(_) => caught[i].0 += 1,
                Verdict::Failed(_) => caught[i].1 += 1,
                _ => {}
            }
        }
    };
    let (recordings, _, _) = recorded().await;
    recordings.iter().for_each(&mut count);
    for (c, generated) in synthetic_cases(synthetic_count()) {
        count(&item(c, generated).await);
    }
    let mut uncaught = Vec::new();
    for ((name, _), (by_difference, only_by_failure)) in mutations.iter().zip(caught) {
        println!(
            "mutation {name:?}: caught by a difference on {by_difference} cases, only by a failure on {only_by_failure}"
        );
        if by_difference == 0 {
            uncaught.push(*name);
        }
    }
    assert!(
        uncaught.is_empty(),
        "mutations no comparison catches: {uncaught:?}"
    );
}

/// The synthetic case `CT_REF_SHOW` names: `<n>` a generated graph, `w<n>` a wide one, `c<n>`
/// a checked one, `b<n>` a bridge graph, `r<n>` a rollup graph, `f<n>` fixed case n (counted
/// from 0 in `generator::fixed_cases`); rule 28's budget case with `u<pairs>`, rule 27's hop-limit
/// case with `h<hops>`, and `k0`..`k4` the other unlisted-ether fixed cases.
fn named_case() -> Option<generator::Case> {
    let v = std::env::var("CT_REF_SHOW").ok()?;
    if let Some(c) = v.strip_prefix('h') {
        return c.parse().ok().map(generator::unlisted_hop_limit_case);
    }
    if let Some(c) = v.strip_prefix('k') {
        return match c {
            "0" => Some(generator::unlisted_backward_case(
                ct_trace::account::AllocationRule::ProRata,
                Some(1),
            )),
            "1" => Some(generator::unlisted_backward_case(
                ct_trace::account::AllocationRule::Fifo,
                Some(1),
            )),
            "2" => Some(generator::unlisted_backward_case(
                ct_trace::account::AllocationRule::ProRata,
                Some(3_000_000_000_000_000_000),
            )),
            "3" => Some(generator::unlisted_hop_limit_contract_case()),
            _ => Some(generator::unlisted_merge_case()),
        };
    }
    if let Some(c) = v.strip_prefix('u') {
        return c.parse().ok().map(generator::unlisted_budget_case);
    }
    if let Some(c) = v.strip_prefix('r') {
        return c.parse().ok().map(generator::generate_rollup);
    }
    if let Some(c) = v.strip_prefix('b') {
        return c.parse().ok().map(generator::generate_bridge);
    }
    if let Some(c) = v.strip_prefix('c') {
        return c.parse().ok().map(generator::generate_checked);
    }
    if let Some(w) = v.strip_prefix('w') {
        return w.parse().ok().map(generator::generate_wide);
    }
    if let Some(f) = v.strip_prefix('f') {
        return f
            .parse::<usize>()
            .ok()
            .and_then(|i| generator::fixed_cases().into_iter().nth(i));
    }
    v.parse().ok().map(generator::generate)
}

/// Prints one synthetic case in full (graph, settings, both reports); nothing without
/// `CT_REF_SHOW`.
#[tokio::test]
async fn show_synthetic_case() {
    let Some(c) = named_case() else {
        return;
    };
    println!("{}", c.name);
    println!("seed {:?}", c.seed);
    println!("config {:?}", c.config);
    println!("failing {:?} page {}", c.failing, c.page);
    println!("facts {:?}", c.facts);
    println!("rename {:?}", c.rename);
    for t in &c.txs {
        println!(
            "tx {} block {} pos {} from {} fee {} ok {}",
            t.hash,
            t.block
                .as_ref()
                .map(|b| b.height.to_string())
                .unwrap_or("none".into()),
            t.tx_index,
            t.from,
            t.fee,
            t.success
        );
        for x in &t.transfers {
            println!(
                "    [{}] {} -> {} {} {}",
                x.index, x.from, x.to, x.amount.raw, x.asset.symbol
            );
        }
    }
    let it = &item(c.clone(), false).await;
    let mut cov = Coverage::new();
    // `CT_REF_MUTATION=<part of a mutation's name>`: the reference with that mutation.
    let m = std::env::var("CT_REF_MUTATION")
        .ok()
        .and_then(|part| {
            Mutations::all()
                .into_iter()
                .find(|(name, _)| name.contains(part.as_str()))
        })
        .map(|(name, m)| {
            println!("mutation: {name}");
            m
        })
        .unwrap_or_default();
    let r = reference::run(&it.seed, &it.config, &it.data, m, &mut cov);
    println!("reference: {r:#?}");
    println!("engine: {:#?}", it.engine);
    if let (Ok(a), Ok(b)) = (&r, &it.engine) {
        println!("diff: {:#?}", compare::diff(a, b));
    }
    println!("coverage: {cov:?}");
}

/// Lists, for each rarely reached rule, the first synthetic graphs that reach it (by the
/// reference alone): `CT_REF_SEARCH=<n> [CT_REF_SEARCH_FROM=<first>] [CT_REF_SEARCH_WIDE=1]
/// [CT_REF_SEARCH_VARY=1] … search_rare_rules -- --nocapture`; nothing without `CT_REF_SEARCH`.
#[tokio::test]
async fn search_rare_rules() {
    let Some(n) = std::env::var("CT_REF_SEARCH")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
    else {
        return;
    };
    let from: u64 = std::env::var("CT_REF_SEARCH_FROM")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    let wide = std::env::var("CT_REF_SEARCH_WIDE").is_ok();
    let checked = std::env::var("CT_REF_SEARCH_CHECKED").is_ok();
    let rare = [
        "over_allocated",
        "hop.lead_dropped",
        "hop.lead_emptied",
        "budget.steps_ended_key",
        "work.tie",
        "budget.steps",
        "route.order_forward",
        "route.order_backward",
        "route.equal_largest",
        "split.wide",
        "apportion.all_zero",
        "poison.equal_holdings",
        "match.amount_decides",
        "ended.over_allocated",
        "ended.earlier_time",
        "rest.mixing_fewest_hops",
        "rest.none_held",
        "rest.route_kept",
        "hop.lead_route_retaken",
        "evidence.not_followed",
        "seed.self_transfer",
    ];
    let mut found: std::collections::BTreeMap<&str, Vec<(usize, u64)>> = Default::default();
    for i in from..from + n {
        let c = if checked {
            generator::generate_checked(i)
        } else if wide {
            generator::generate_wide(i)
        } else {
            generator::generate(i)
        };
        let data = c.data().await;
        let mut cov = Coverage::new();
        let _ = reference::run(&c.seed, &c.config, &data, Mutations::default(), &mut cov);
        for r in rare {
            if cov.contains_key(r) {
                found.entry(r).or_default().push((c.txs.len(), i));
            }
        }
        // `CT_REF_SEARCH_VARY`: graphs with `over_allocated`, run again with other budgets,
        // for an ending key's part of it (rule 9).
        if std::env::var("CT_REF_SEARCH_VARY").is_ok() && cov.contains_key("over_allocated") {
            for max_addresses in 1..=12 {
                let mut cfg = c.config.clone();
                cfg.max_addresses = max_addresses;
                let mut cov = Coverage::new();
                let _ = reference::run(&c.seed, &cfg, &data, Mutations::default(), &mut cov);
                if cov.contains_key("ended.over_allocated") {
                    println!("vary: graph {i} with max-addresses {max_addresses}");
                }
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

/// Lists the rollup graphs (`generator::generate_rollup`) on which a mutation shows
/// (`CT_REF_SEARCH_MUTATION=<part of its name>`) or that reach a rule (`CT_REF_SEARCH_RULE=<name>`):
/// `CT_REF_SEARCH=<n> … search_mutation -- --nocapture`; nothing without them.
#[tokio::test]
async fn search_mutation() {
    let Some(n) = std::env::var("CT_REF_SEARCH")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
    else {
        return;
    };
    let rule = std::env::var("CT_REF_SEARCH_RULE").ok();
    let mutation = std::env::var("CT_REF_SEARCH_MUTATION")
        .ok()
        .and_then(|part| {
            Mutations::all()
                .into_iter()
                .find(|(name, _)| name.contains(part.as_str()))
        });
    if rule.is_none() && mutation.is_none() {
        return;
    }
    let mut found = 0;
    for i in 0..n {
        let it = item(generator::generate_rollup(i), true).await;
        let mut cov = Coverage::new();
        if !matches!(
            judge(&it, Mutations::default(), &mut cov),
            Verdict::Same | Verdict::BothRefused
        ) {
            continue;
        }
        let hit = match (&rule, &mutation) {
            (Some(r), _) => cov.get(r.as_str()).copied().unwrap_or(0) > 0,
            (None, Some((_, m))) => matches!(judge(&it, *m, &mut cov), Verdict::Differ(_)),
            (None, None) => false,
        };
        if hit {
            println!("shows on r{i}");
            found += 1;
            if found == 5 {
                break;
            }
        }
    }
}
