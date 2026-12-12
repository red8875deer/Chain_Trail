//! The reference implementation of an account trace (ADR-0035 A.8), written from
//! `docs/TRACING.md` §4.5 (exact rules), §5.1 (allocation arithmetic) and §6 (claims) alone.
//!
//! Input: the seed, the settings and the data the trace read (a recording; for synthetic
//! graphs every history page of every asset of the graph and every address's facts). Output:
//! the report the trace must give, reduced to the fields TRACING.md makes rules. Labels off,
//! address checks off or on (§4.5 rules 13 to 18: contracts, contract wallets, busy addresses
//! by their counts, deposit addresses with gas funding, swaps and WETH both ways); labels on or
//! off (rules 19 to 22, the recorded answers) and forward bridge exits (rules 23 and 24, 24a to
//! 24e; rule 25: no arrival); the rollups (rule 26) and unlisted ether placed by balance
//! (rules 27 to 29, the recorded `balances`); a read the recording lacks is a refusal of its own
//! (`Refusal::Missing`). It imports from `ct-trace` only the seed, settings, recording and
//! report types, and calls no engine function.
//!
//! Section references in comments are to TRACING.md.

#![allow(dead_code)]

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use ct_core::{
    AccountSummary, AccountTx, Address, Asset, Chain, Claim, Confidence, EntityCategory,
    HistoryPage, Label,
};
use ct_core::{ArrivalOutcome, BridgeDeposit, BridgeProtocol};
use ct_trace::account::testing::AccountRecording;
use ct_trace::account::{AccountSeed, AccountTraceConfig, AllocationRule, Wrap};
use ct_trace::{Direction, LeadKind, StopReason};

// ---------------------------------------------------------------------------------------------
// Input data
// ---------------------------------------------------------------------------------------------

/// What the reference may read: transactions by hash, history pages by
/// `address|token|cursor` (the recording's own keys), address facts by address (§4.5 rule 13),
/// and, for synthetic graphs only, the addresses whose lookups (history and facts) fail with
/// the source's message.
#[derive(Debug, Clone, Default)]
pub struct Data {
    pub chain: Option<Chain>,
    pub txs: BTreeMap<String, AccountTx>,
    pub history: BTreeMap<String, HistoryPage>,
    pub accounts: BTreeMap<String, AccountSummary>,
    pub failing: BTreeMap<String, String>,
    /// §4.5 rule 19: every address the trace looked up in its label index and the answer;
    /// `None` with labels off (every lookup then answers none).
    pub labels: Option<BTreeMap<String, Option<Label>>>,
    /// §4.5 rule 28: native balances after a block, keyed `address|block` (decimal).
    pub balances: BTreeMap<String, String>,
    /// Rule 29: the source's name (`tx_source`; none: "replay").
    pub source: Option<String>,
}

impl Data {
    pub fn from_recording(r: &AccountRecording) -> Data {
        Data {
            chain: r.chain,
            txs: r.txs.clone(),
            history: r.history.clone(),
            accounts: r.accounts.clone(),
            failing: BTreeMap::new(),
            labels: r.labels.clone(),
            balances: r.balances.clone(),
            source: r.tx_source.clone(),
        }
    }
}

/// The key of a history page (the recording's documented form).
pub fn history_key(address: &Address, token: Option<&Address>, cursor: Option<&str>) -> String {
    format!(
        "{}|{}|{}",
        address,
        token.map(ToString::to_string).unwrap_or_default(),
        cursor.unwrap_or_default()
    )
}

// ---------------------------------------------------------------------------------------------
// Output: the report's rule fields
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RClaim {
    Fact,
    Inference {
        heuristic: String,
        confidence: Confidence,
    },
    /// A label's attribution (§4.5 rule 19): its pack, confidence, date and url.
    Attribution {
        source: String,
        confidence: Confidence,
        as_of: Option<String>,
        url: Option<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RLead {
    pub kind: LeadKind,
    pub title: String,
    pub category: Option<EntityCategory>,
    pub address: Option<Address>,
    pub via: Option<Address>,
    pub tx_hash: Option<String>,
    pub asset: Asset,
    pub amount: u128,
    pub seed_equivalent: u128,
    pub certain: u128,
    pub first_time: Option<u64>,
    pub hops: u32,
    pub confidence: Confidence,
    pub claim: RClaim,
    pub path: Vec<String>,
    pub mixed_in: Option<String>,
    /// The claim's evidence where TRACING.md gives it exactly (§6 allocations, §4.5 rule 10
    /// credits, rules 9, 14 and 15 endpoints); `None` where the claim is a fact.
    pub evidence: Option<Vec<String>>,
    /// Rule 23: a bridge lead's exits (forward).
    pub exits: Vec<RExit>,
}

/// Rule 23: one exit of a bridge lead.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RExit {
    pub tx_hash: String,
    pub from: Address,
    pub bridge: Address,
    pub asset: Asset,
    pub amount: u128,
    pub transfer_amount: u128,
    pub outcome: ROutcome,
    /// Rule 25: none, but for identical records with their own transactions.
    pub arrival: Option<ArrivalOutcome>,
}

/// Rule 24's outcome.
#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(clippy::large_enum_variant)]
pub enum ROutcome {
    Recorded {
        destination: String,
        destination_claim: RClaim,
        deposit: BridgeDeposit,
        identical: u32,
        wrap: Option<Wrap>,
    },
    Ambiguous {
        recipients: Vec<String>,
    },
    NotRecorded {
        reason: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RFlow {
    pub tx_hash: String,
    pub hop: u32,
    pub time: Option<u64>,
    pub from: Address,
    pub to: Address,
    pub asset: Asset,
    pub amount: u128,
    pub transfer_amount: u128,
    pub seed_equivalent: u128,
    pub certain: u128,
    /// "payment", "source" or "swap".
    pub role: String,
    pub mixed_in: Option<String>,
    /// The swap marker (§4.5 rules 16 and 17): the contract and its verified name.
    pub swap: Option<(Address, Option<String>)>,
    /// The flow's note where TRACING.md gives it (rule 7: none on a plain payment; rules 16 and
    /// 17: the swap notes); `Unfixed` where it does not (rule 10's source flows).
    pub note: Note,
}

/// A flow's note as far as TRACING.md fixes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Note {
    Unfixed,
    Is(Option<String>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RSmall {
    pub tx_hash: String,
    pub from: Address,
    pub to: Address,
    pub asset: Asset,
    pub amount: u128,
    pub seed_equivalent: u128,
    pub hop: u32,
    pub mixed_in: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RStats {
    pub histories: u32,
    pub fees: u128,
    pub below_threshold: u128,
    pub shortfalls: u32,
    pub over_allocated: u128,
    pub budget_exhausted: bool,
    /// Rules 16 and 17 (0 with address checks off: no swap is recognised).
    pub swaps: u32,
    /// Rule 28: addresses whose first placement gave other ether.
    pub unlisted_placed: u32,
    /// Rule 13 (0 with address checks off).
    pub addresses_checked: u32,
}

/// Rule 22: a label seen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RSeen {
    pub address: Address,
    pub entity: String,
    pub category: EntityCategory,
    pub claim: RClaim,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RReport {
    pub seed_amount: u128,
    pub min_amount: u128,
    pub seed_from: Address,
    pub seed_transfer_amount: u128,
    pub leads: Vec<RLead>,
    pub flows: Vec<RFlow>,
    pub small_branches: Vec<RSmall>,
    pub stats: RStats,
    pub labels_seen: Vec<RSeen>,
    /// The rule conserves amounts (all but Poison): the accounting identity holds exactly.
    pub conserves: bool,
}

impl RReport {
    /// §4.5 rule 12: leads + fees + small branches = the traced amount + `over_allocated`.
    pub fn balances(&self) -> bool {
        !self.conserves
            || self
                .leads
                .iter()
                .map(|l| l.seed_equivalent)
                .fold(0u128, u128::saturating_add)
                + self.stats.fees
                + self.stats.below_threshold
                == self.seed_amount + self.stats.over_allocated
    }
}

/// The documented refusals of a seed or its settings (§4.5 rule 1; the minimum: DISAGREEMENTS.md
/// interpretation 1). TRACING.md gives the conditions, not the texts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum SeedRefusal {
    /// "The seed transaction must be confirmed (in a block …)": "a transaction in no block is
    /// refused also without an as-of block" (D2).
    Unconfirmed,
    /// "As of a block, at or below that block": in a block after the as-of block.
    NotConfirmedAsOf,
    /// "… and must have succeeded."
    Failed,
    /// "With none [no seed transfers] the trace is refused."
    NoTransfer,
    /// "The share to follow (more than 0 and at most the sum)."
    Share,
    /// "The one given (at most the traced amount …)."
    Minimum,
}

/// Why the reference gives no report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// A documented refusal of the seed or settings (§4.5 rule 1): the engine must refuse too,
    /// for the same reason.
    Seed(SeedRefusal),
    /// A trace outside the exact rules (§4.5's first paragraph): refused, not guessed.
    OutOfScope(String),
    /// The data lacks something the rules need (a recording made by a different trace).
    Missing(String),
}

// ---------------------------------------------------------------------------------------------
// Mutations (for the mutation tests) and coverage
// ---------------------------------------------------------------------------------------------

/// Deliberate errors the comparison must catch (ADR-0035 A.8).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Mutations {
    /// The remainder of a split (and of an apportioning) on the smallest part.
    pub remainder_smallest: bool,
    /// A traced inflow or outflow not cut to its transfer's amount.
    pub uncapped: bool,
    /// Hop limit off by one: at the limit only past `max_hops`.
    pub hop_off_by_one: bool,
    /// `<=` for `<` at the minimum branch.
    pub min_inclusive: bool,
    /// A movement at the as-of block treated as later.
    pub asof_later: bool,
    /// Busy at `max_history` movements, not more.
    pub busy_off_by_one: bool,
    /// FIFO takes the newest lot.
    pub fifo_newest: bool,
    /// The lower bound ignores other funds (only credits count as other).
    pub bound_ignores_other: bool,
    /// Rule 7: a payment's route from the first of equal largest parts (the rule: the latest).
    pub route_first_of_equal: bool,
    /// §5.1: a product past 128 bits wraps (the rule: exact 256-bit products).
    pub product_wraps: bool,
    /// §5.1: a product past 128 bits is divided first (a ÷ W × w).
    pub product_divides_first: bool,
    /// §5.1 Poison: other funds join the first of equal largest holdings (the rule: the
    /// latest).
    pub poison_first_of_equal: bool,
    /// Rule 5: the second matching pass ignores "of at least the traced inflow's amount".
    pub match_ignores_amount: bool,
    /// Rule 9: an ending key's part of `over_allocated` left at 0.
    pub end_over_zero: bool,
    /// §6: the funds-at-rest mixing point from the first traced inflow (key order), not the
    /// held one with the fewest hops.
    pub rest_mixing_first: bool,
    /// Rule 9 (D1): a recomputed ended key's lead keeps the time it had.
    pub ended_time_kept: bool,
    /// Rule 6 as it read before D3: the forward hop-limit lead keeps the route it was made
    /// with (the rule: at every update, the route of the inflow with the fewest hops among
    /// those it then holds).
    pub hop_route_kept: bool,
    /// Rule 8, the other reading: the funds-at-rest lead's route recomputed at every step the
    /// way it is when the lead is made (the rule: kept even when the inflow it came from no
    /// longer holds anything).
    pub rest_route_recomputed: bool,
    /// Rule 1 before D2: a seed in no block asked to be confirmed only as of a block, and
    /// traced from a stand-in block (height 0, time 0) without one.
    pub unconfirmed_traced: bool,
    /// §5.1: the rounded parts not cut after the weights' total stopped at 2^128 − 1.
    pub sat_no_cut: bool,
    /// Rule 13: one read more than the check budget.
    pub checks_budget_off_by_one: bool,
    /// Rule 13: an address already read counts again at every later check.
    pub checks_counted_again: bool,
    /// Rule 14 step 3: the activity is the sum of the two counts (the rule: the larger).
    pub busy_counts_sum: bool,
    /// Rule 14 step 3: a busy level ends the key whatever the stop confidence.
    pub busy_ignores_stop: bool,
    /// Rule 14 step 3: the seed sender exempt from the busy test backward too.
    pub busy_seed_exempt_backward: bool,
    /// Rule 14 step 2: a name from a stated source makes a contract wallet too.
    pub wallet_any_name: bool,
    /// Rule 14 step 2: the name's evidence always "verified contract name: …".
    pub contract_evidence_plain: bool,
    /// Rule 15 step 3: a leftover of exactly 1% is not a sweep (the rule: it is).
    pub sweep_inclusive: bool,
    /// Rule 15 step 3: the collecting wallet counted among the outside senders.
    pub deposit_counts_collector: bool,
    /// Rule 15 step 5: gas funding from the collecting wallet does not raise the confidence.
    pub gas_from_collector_stays: bool,
    /// Rule 15 step 5: gas funding after the as-of block counts too.
    pub gas_after_as_of: bool,
    /// Rule 16 step 6: the seed equivalent apportioned by the received amounts (the rule: equal weights).
    pub swap_shares_by_amount: bool,
    /// Rule 16 step 1: sent is the transfer's own amount (the rule: the lookup's sum, if larger).
    pub swap_sent_own: bool,
    /// Rule 16 step 2: a swap counted again at every replay that raises its increase.
    pub swap_counted_per_pass: bool,
    /// Rule 17 step 4: the given transfers' flows one hop further (the rule: the traced outflow's hop).
    pub swap_backward_hop_plus_one: bool,
    /// §6 swaps: no mixing point of their own (the rule: the swap's transaction when the payment has none).
    pub swap_no_own_mixing: bool,
    /// Rules 16 and 17: transfers in the key's own asset count as received (or given) too.
    pub swap_any_asset: bool,
    /// Rule 14 step 2: a Safe proxy's code hash does not make a contract wallet.
    pub safe_hash_ignored: bool,
    /// Rule 19: scam taken as an endpoint category.
    pub label_scam_endpoint: bool,
    /// Rule 19: a sanctioned person's note part not trimmed.
    pub person_untrimmed: bool,
    /// Rule 19: a label stops at any confidence.
    pub label_any_confidence: bool,
    /// Rule 20: the seed address forward not exempt from its label.
    pub label_seed_not_exempt: bool,
    /// Rule 20: a followed-through address's busy history ends as a busy wallet.
    pub followed_busy_wallet: bool,
    /// Rule 21: a deposit address's confidence is rule 15's, not the lower one.
    pub deposit_label_conf_own: bool,
    /// Rule 21: a stopping non-DEX label at a payment's recipient still tested for a swap.
    pub label_swap_any: bool,
    /// Rule 22: a later label at the same address listed again.
    pub seen_twice: bool,
    /// Rule 24: an unstated fee covers only its amount exactly.
    pub covers_unstated_exact: bool,
    /// Rule 23: a flow never joins a listed entry.
    pub exits_never_joined: bool,
    /// Rule 24: a bridge label at any confidence.
    pub bridge_label_any: bool,
    /// Rule 24: the depositor's alias not taken.
    pub alias_ignored: bool,
    /// Rule 24 step 9: records that differ taken as identical.
    pub ambiguous_ignored: bool,
    /// Rule 24a step 4: the counts not compared.
    pub pair_count_ignored: bool,
    /// Rule 24e skipped.
    pub passes_skipped: bool,
    /// Rule 25: the identical records' arrival given in the trace's report.
    pub arrival_in_trace: bool,
    /// Rule 24d step 15: the part sent back not stated in the wrap.
    pub wh_no_returned: bool,
    /// Rule 24c step 9: `others` counts every wrap.
    pub weth_others_all: bool,
    /// Rule 26: OP Mainnet and Base's zero address as "Newly issued".
    pub portal_as_issued: bool,
    /// Rule 28: one balance read fewer.
    pub balance_budget_off_by_one: bool,
    /// Rule 27: inflows at the hop limit counted in placing.
    pub unlisted_counts_hop_limit: bool,
    /// Rule 27 step 1: a contract's pieces placed.
    pub contract_placed: bool,
    /// Rule 28: every incoming transfer a marker backward.
    pub markers_all_incoming: bool,
    /// Rule 28: traced inflows not markers.
    pub markers_no_inflows: bool,
    /// Rule 28: a run of the missing amounts never kept as theirs.
    pub missing_never_keeps: bool,
    /// Rule 28: the split at the first marker.
    pub split_first_marker: bool,
    /// Rule 5: a missing inflow's rest not added.
    pub no_missing_rest: bool,
    /// Rule 28: a failure names the listed piece, not the piece being split.
    pub fail_names_listed_piece: bool,
    /// Rule 29: backward pieces numbered before the history's incoming transfers.
    pub pieces_numbered_first: bool,
    /// Rule 29: unlisted-source leads never merged.
    pub unlisted_not_merged: bool,
}

impl Mutations {
    pub fn all() -> Vec<(&'static str, Mutations)> {
        let base = Mutations::default();
        vec![
            (
                "remainder on the smallest part",
                Mutations {
                    remainder_smallest: true,
                    ..base
                },
            ),
            (
                "uncapped share",
                Mutations {
                    uncapped: true,
                    ..base
                },
            ),
            (
                "hop limit off by one",
                Mutations {
                    hop_off_by_one: true,
                    ..base
                },
            ),
            (
                "<= for < at the minimum",
                Mutations {
                    min_inclusive: true,
                    ..base
                },
            ),
            (
                "movement at the as-of block treated as later",
                Mutations {
                    asof_later: true,
                    ..base
                },
            ),
            (
                "busy threshold off by one",
                Mutations {
                    busy_off_by_one: true,
                    ..base
                },
            ),
            (
                "FIFO takes the newest lot",
                Mutations {
                    fifo_newest: true,
                    ..base
                },
            ),
            (
                "lower bound ignores other funds",
                Mutations {
                    bound_ignores_other: true,
                    ..base
                },
            ),
            (
                "payment route from the first of equal largest parts",
                Mutations {
                    route_first_of_equal: true,
                    ..base
                },
            ),
            (
                "products wrap at 128 bits",
                Mutations {
                    product_wraps: true,
                    ..base
                },
            ),
            (
                "wide products divided first",
                Mutations {
                    product_divides_first: true,
                    ..base
                },
            ),
            (
                "Poison: other funds join the first of equal holdings",
                Mutations {
                    poison_first_of_equal: true,
                    ..base
                },
            ),
            (
                "second matching pass ignores the amount",
                Mutations {
                    match_ignores_amount: true,
                    ..base
                },
            ),
            (
                "an ending key's over_allocated part left at 0",
                Mutations {
                    end_over_zero: true,
                    ..base
                },
            ),
            (
                "funds-at-rest mixing point from the first inflow",
                Mutations {
                    rest_mixing_first: true,
                    ..base
                },
            ),
            (
                "a recomputed ended lead keeps its time (D1)",
                Mutations {
                    ended_time_kept: true,
                    ..base
                },
            ),
            (
                "the hop-limit lead keeps the route it was made with (D3)",
                Mutations {
                    hop_route_kept: true,
                    ..base
                },
            ),
            (
                "the funds-at-rest lead's route recomputed at each step",
                Mutations {
                    rest_route_recomputed: true,
                    ..base
                },
            ),
            (
                "an unconfirmed seed traced without an as-of block (D2)",
                Mutations {
                    unconfirmed_traced: true,
                    ..base
                },
            ),
            (
                "parts not cut after a stopped total",
                Mutations {
                    sat_no_cut: true,
                    ..base
                },
            ),
            (
                "check budget off by one",
                Mutations {
                    checks_budget_off_by_one: true,
                    ..base
                },
            ),
            (
                "an address read before counted again",
                Mutations {
                    checks_counted_again: true,
                    ..base
                },
            ),
            (
                "busy activity is the sum of the counts",
                Mutations {
                    busy_counts_sum: true,
                    ..base
                },
            ),
            (
                "busy level ends a key whatever the stop confidence",
                Mutations {
                    busy_ignores_stop: true,
                    ..base
                },
            ),
            (
                "the seed sender exempt from the busy test backward",
                Mutations {
                    busy_seed_exempt_backward: true,
                    ..base
                },
            ),
            (
                "a stated-source name makes a contract wallet",
                Mutations {
                    wallet_any_name: true,
                    ..base
                },
            ),
            (
                "contract name evidence without its source",
                Mutations {
                    contract_evidence_plain: true,
                    ..base
                },
            ),
            (
                "a leftover of exactly 1% is not a sweep",
                Mutations {
                    sweep_inclusive: true,
                    ..base
                },
            ),
            (
                "the collecting wallet counted as an outside sender",
                Mutations {
                    deposit_counts_collector: true,
                    ..base
                },
            ),
            (
                "gas funding from the collector keeps the confidence",
                Mutations {
                    gas_from_collector_stays: true,
                    ..base
                },
            ),
            (
                "gas funding after the as-of block counts",
                Mutations {
                    gas_after_as_of: true,
                    ..base
                },
            ),
            (
                "swap equivalent shared by amounts",
                Mutations {
                    swap_shares_by_amount: true,
                    ..base
                },
            ),
            (
                "swap sent is the transfer's own amount",
                Mutations {
                    swap_sent_own: true,
                    ..base
                },
            ),
            (
                "a swap counted at every raised increase",
                Mutations {
                    swap_counted_per_pass: true,
                    ..base
                },
            ),
            (
                "backward swap flows one hop further",
                Mutations {
                    swap_backward_hop_plus_one: true,
                    ..base
                },
            ),
            (
                "a swap without a mixing point of its own",
                Mutations {
                    swap_no_own_mixing: true,
                    ..base
                },
            ),
            (
                "transfers in the key's own asset count in a swap",
                Mutations {
                    swap_any_asset: true,
                    ..base
                },
            ),
            (
                "a Safe proxy's code hash ignored",
                Mutations {
                    safe_hash_ignored: true,
                    ..base
                },
            ),
            (
                "scam taken as an endpoint category",
                Mutations {
                    label_scam_endpoint: true,
                    ..base
                },
            ),
            (
                "a sanctioned person's note part not trimmed",
                Mutations {
                    person_untrimmed: true,
                    ..base
                },
            ),
            (
                "a label stops at any confidence",
                Mutations {
                    label_any_confidence: true,
                    ..base
                },
            ),
            (
                "the seed address forward not exempt from its label",
                Mutations {
                    label_seed_not_exempt: true,
                    ..base
                },
            ),
            (
                "a followed-through busy history ends as a busy wallet",
                Mutations {
                    followed_busy_wallet: true,
                    ..base
                },
            ),
            (
                "a labelled deposit address keeps rule 15's confidence",
                Mutations {
                    deposit_label_conf_own: true,
                    ..base
                },
            ),
            (
                "a stopping label at a payment's recipient tested for a swap",
                Mutations {
                    label_swap_any: true,
                    ..base
                },
            ),
            (
                "a later label at one address listed again",
                Mutations {
                    seen_twice: true,
                    ..base
                },
            ),
            (
                "an unstated fee covers only its amount",
                Mutations {
                    covers_unstated_exact: true,
                    ..base
                },
            ),
            (
                "a flow never joins a listed exit",
                Mutations {
                    exits_never_joined: true,
                    ..base
                },
            ),
            (
                "a bridge label at any confidence",
                Mutations {
                    bridge_label_any: true,
                    ..base
                },
            ),
            (
                "the depositor's alias not taken",
                Mutations {
                    alias_ignored: true,
                    ..base
                },
            ),
            (
                "differing records taken as identical",
                Mutations {
                    ambiguous_ignored: true,
                    ..base
                },
            ),
            (
                "pairing by amount without counting",
                Mutations {
                    pair_count_ignored: true,
                    ..base
                },
            ),
            (
                "the bridge's passing on not checked",
                Mutations {
                    passes_skipped: true,
                    ..base
                },
            ),
            (
                "identical records' arrival set by the trace",
                Mutations {
                    arrival_in_trace: true,
                    ..base
                },
            ),
            (
                "Wormhole's returned part left out of the wrap",
                Mutations {
                    wh_no_returned: true,
                    ..base
                },
            ),
            (
                "a WETH wrap's others counting itself",
                Mutations {
                    weth_others_all: true,
                    ..base
                },
            ),
            (
                "OP Stack deposits shown as newly issued",
                Mutations {
                    portal_as_issued: true,
                    ..base
                },
            ),
            (
                "199 balance reads",
                Mutations {
                    balance_budget_off_by_one: true,
                    ..base
                },
            ),
            (
                "inflows at the hop limit counted in placing",
                Mutations {
                    unlisted_counts_hop_limit: true,
                    ..base
                },
            ),
            (
                "a contract's unlisted ether placed",
                Mutations {
                    contract_placed: true,
                    ..base
                },
            ),
            (
                "every incoming transfer a marker backward",
                Mutations {
                    markers_all_incoming: true,
                    ..base
                },
            ),
            (
                "traced inflows not markers",
                Mutations {
                    markers_no_inflows: true,
                    ..base
                },
            ),
            (
                "missing inflows never explain a run",
                Mutations {
                    missing_never_keeps: true,
                    ..base
                },
            ),
            (
                "a run split at its first marker",
                Mutations {
                    split_first_marker: true,
                    ..base
                },
            ),
            (
                "a missing inflow's rest left out",
                Mutations {
                    no_missing_rest: true,
                    ..base
                },
            ),
            (
                "a too-many failure names the listed piece",
                Mutations {
                    fail_names_listed_piece: true,
                    ..base
                },
            ),
            (
                "unlisted sources numbered first",
                Mutations {
                    pieces_numbered_first: true,
                    ..base
                },
            ),
            (
                "unlisted-source leads not merged",
                Mutations {
                    unlisted_not_merged: true,
                    ..base
                },
            ),
        ]
    }
}

/// Which documented rules a run reached, by name (the coverage tally).
pub type Coverage = BTreeMap<&'static str, u32>;

fn hit(cov: &mut Coverage, rule: &'static str) {
    *cov.entry(rule).or_default() += 1;
}

// ---------------------------------------------------------------------------------------------
// Integer arithmetic (§5.1): exact 256-bit products, rounding down
// ---------------------------------------------------------------------------------------------

fn mul_wide(a: u128, b: u128) -> (u128, u128) {
    let mask = u64::MAX as u128;
    let (a1, a0) = (a >> 64, a & mask);
    let (b1, b0) = (b >> 64, b & mask);
    let p00 = a0 * b0;
    let p01 = a0 * b1;
    let p10 = a1 * b0;
    let p11 = a1 * b1;
    let mid = (p00 >> 64) + (p01 & mask) + (p10 & mask);
    let lo = (p00 & mask) | ((mid & mask) << 64);
    let hi = p11 + (p01 >> 64) + (p10 >> 64) + (mid >> 64);
    (hi, lo)
}

/// floor(a × b ÷ d); the result fits (callers keep it at most max(a, b)).
fn mul_div(a: u128, b: u128, d: u128) -> u128 {
    assert!(d > 0);
    let (hi, lo) = mul_wide(a, b);
    if hi == 0 {
        return lo / d;
    }
    // Long division of the 256-bit (hi, lo) by d, bit by bit.
    let mut rem: u128 = 0;
    let mut q: u128 = 0;
    for i in (0..256).rev() {
        let bit = if i >= 128 {
            (hi >> (i - 128)) & 1
        } else {
            (lo >> i) & 1
        };
        let carry = rem >> 127;
        rem = (rem << 1) | bit;
        if carry == 1 || rem >= d {
            rem = rem.wrapping_sub(d);
            if i < 128 {
                q |= 1 << i;
            }
        }
    }
    q
}

/// What the arithmetic met in the current trace (read and cleared by [`run`]): a product past
/// 128 bits in a split or apportioning over two or more weights above 0, and an apportioning
/// of an amount above 0 over weights that are all 0.
#[derive(Debug, Clone, Copy, Default)]
struct ArithSeen {
    wide: bool,
    all_zero: bool,
    /// A Split's or Apportion's weights' total stopped at 2^128 − 1.
    stopped: bool,
}

thread_local! {
    static ARITH: std::cell::Cell<ArithSeen> = const {
        std::cell::Cell::new(ArithSeen {
            wide: false,
            all_zero: false,
            stopped: false,
        })
    };
}

thread_local! {
    /// The mutation "parts not cut after a stopped total" (set by [`run`]).
    static MUTATIONS_NO_CUT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn arith_note(f: impl FnOnce(&mut ArithSeen)) {
    ARITH.with(|c| {
        let mut v = c.get();
        f(&mut v);
        c.set(v);
    });
}

/// Each part's floor(a × wᵢ ÷ W), exact (§5.1), or as a mutation computes it. `cap(i)` is what
/// part i may not pass (the mutations keep within it so the replay stays consistent).
fn floor_parts(
    a: u128,
    w: &[u128],
    total: u128,
    m: Mutations,
    cap: impl Fn(usize) -> u128,
) -> Vec<u128> {
    let nonzero = w.iter().filter(|&&x| x > 0).count();
    if nonzero >= 2 && w.iter().any(|&wi| mul_wide(a, wi).0 != 0) {
        arith_note(|s| s.wide = true);
    }
    let mut parts = vec![0u128; w.len()];
    let mut left = a;
    for (i, &wi) in w.iter().enumerate() {
        let (hi, lo) = mul_wide(a, wi);
        let p = if hi != 0 && m.product_wraps {
            (lo / total).min(cap(i)).min(left)
        } else if hi != 0 && m.product_divides_first {
            a / total * wi
        } else {
            mul_div(a, wi, total)
        };
        left -= p.min(left);
        parts[i] = p;
    }
    parts
}

/// §5.1: a sum that stops at 2^128 − 1, and whether it stopped there.
fn sat_sum(w: &[u128]) -> (u128, bool) {
    let mut t: u128 = 0;
    let mut stopped = false;
    for &x in w {
        match t.checked_add(x) {
            Some(v) => t = v,
            None => {
                t = u128::MAX;
                stopped = true;
            }
        }
    }
    (t, stopped)
}

/// §5.1: where the weights' total stopped at 2^128 − 1, the rounded parts cut first to last so
/// that together they are at most `a`.
fn cut_parts(parts: &mut [u128], a: u128) {
    arith_note(|s| s.stopped = true);
    if MUTATIONS_NO_CUT.with(|c| c.get()) {
        return;
    }
    let mut left = a;
    for p in parts.iter_mut() {
        *p = (*p).min(left);
        left -= *p;
    }
}

/// §5.1 Split: `a` over weights `w` (a ≤ their total); remainder to the parts in order of
/// weight, largest first (of equal weights the first), none past its weight.
fn split(a: u128, w: &[u128], m: Mutations) -> Vec<u128> {
    let (total, stopped) = sat_sum(w);
    if total == 0 || a == 0 {
        return vec![0u128; w.len()];
    }
    let mut parts = floor_parts(a, w, total, m, |i| w[i]);
    if stopped {
        cut_parts(&mut parts, a);
    }
    let mut rem = a.saturating_sub(parts.iter().copied().fold(0u128, u128::saturating_add));
    let mut order: Vec<usize> = (0..w.len()).collect();
    if m.remainder_smallest {
        order.sort_by(|&x, &y| w[x].cmp(&w[y]).then(x.cmp(&y)));
    } else {
        order.sort_by(|&x, &y| w[y].cmp(&w[x]).then(x.cmp(&y)));
    }
    for i in order {
        if rem == 0 {
            break;
        }
        let take = rem.min(w[i] - parts[i]);
        parts[i] += take;
        rem -= take;
    }
    parts
}

/// §5.1 Apportion: floor parts, the whole remainder to the largest weight (of equal ones the
/// first); every weight 0: all to the first part.
fn apportion(a: u128, w: &[u128], m: Mutations) -> Vec<u128> {
    let mut parts = vec![0u128; w.len()];
    if w.is_empty() {
        return parts;
    }
    let (total, stopped) = sat_sum(w);
    if total == 0 {
        if a > 0 {
            arith_note(|s| s.all_zero = true);
        }
        parts[0] = a;
        return parts;
    }
    parts = floor_parts(a, w, total, m, |_| a);
    if stopped {
        cut_parts(&mut parts, a);
    }
    let rem = a.saturating_sub(parts.iter().copied().fold(0u128, u128::saturating_add));
    let j = if m.remainder_smallest {
        (0..w.len())
            .filter(|&i| w[i] > 0)
            .min_by(|&x, &y| w[x].cmp(&w[y]).then(x.cmp(&y)))
            .unwrap()
    } else {
        (0..w.len())
            .max_by(|&x, &y| w[x].cmp(&w[y]).then(y.cmp(&x)))
            .unwrap()
    };
    parts[j] += rem;
    parts
}

// ---------------------------------------------------------------------------------------------
// The replay (§5.1)
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ev {
    /// An inflow: a traced inflow (its number) or other funds.
    In(Option<usize>, u128),
    /// An outflow (transfer or fee).
    Out(u128),
}

struct Alloc {
    /// Per event: each traced inflow's part (empty for inflows).
    parts: Vec<Vec<u128>>,
    /// Per event: the outflow is mixed under the rule.
    mixed: Vec<bool>,
    /// Some outflow needed a credit.
    credited: bool,
    end: Vec<u128>,
    end_mixed: bool,
    /// Poison: other funds above 0 joined a traced holding while two or more were the largest
    /// (the rule's "of equal ones the latest" decided where they went).
    poison_tie: bool,
}

fn allocate(rule: AllocationRule, evs: &[Ev], n: usize, m: Mutations) -> Alloc {
    let mut out = Alloc {
        parts: Vec::with_capacity(evs.len()),
        mixed: Vec::with_capacity(evs.len()),
        credited: false,
        end: vec![0; n],
        end_mixed: false,
        poison_tie: false,
    };
    match rule {
        AllocationRule::ProRata | AllocationRule::Poison => {
            let poison = rule == AllocationRule::Poison;
            let mut h = vec![0u128; n];
            let mut o: u128 = 0;
            let mut poisoned = false;
            for ev in evs {
                match *ev {
                    Ev::In(Some(i), a) => {
                        if poison && o > 0 {
                            h[i] = h[i].saturating_add(o);
                            o = 0;
                            poisoned = true;
                        }
                        h[i] = h[i].saturating_add(a);
                        out.parts.push(Vec::new());
                        out.mixed.push(false);
                    }
                    Ev::In(None, a) => {
                        if poison && h.iter().any(|&x| x > 0) {
                            // Joins the largest traced holding (of equal ones the latest).
                            let top = *h.iter().max().unwrap();
                            let tied: Vec<usize> = (0..n).filter(|&x| h[x] == top).collect();
                            if tied.len() > 1 && a > 0 {
                                out.poison_tie = true;
                            }
                            let j = if m.poison_first_of_equal {
                                tied[0]
                            } else {
                                *tied.last().unwrap()
                            };
                            h[j] = h[j].saturating_add(a);
                            if a > 0 {
                                poisoned = true;
                            }
                        } else {
                            o = o.saturating_add(a);
                        }
                        out.parts.push(Vec::new());
                        out.mixed.push(false);
                    }
                    Ev::Out(a) => {
                        let held: u128 = sat_sum(&h).0.saturating_add(o);
                        if a > held {
                            o = o.saturating_add(a - held);
                            out.credited = true;
                        }
                        let traced_held = h.iter().any(|&x| x > 0);
                        let mixed = (traced_held && o > 0) || (poisoned && traced_held);
                        let mut w = h.clone();
                        w.push(o);
                        let p = split(a, &w, m);
                        for i in 0..n {
                            h[i] -= p[i];
                        }
                        o -= p[n];
                        out.parts.push(p[..n].to_vec());
                        out.mixed.push(mixed);
                    }
                }
            }
            let traced_held = h.iter().any(|&x| x > 0);
            out.end_mixed = (traced_held && o > 0) || (poisoned && traced_held);
            out.end = h;
        }
        AllocationRule::Fifo | AllocationRule::Lifo => {
            let newest = rule == AllocationRule::Lifo || m.fifo_newest;
            let mut lots: VecDeque<(Option<usize>, u128)> = VecDeque::new();
            for ev in evs {
                match *ev {
                    Ev::In(t, a) => {
                        if a > 0 {
                            lots.push_back((t, a));
                        }
                        out.parts.push(Vec::new());
                        out.mixed.push(false);
                    }
                    Ev::Out(a) => {
                        let held: u128 = lots.iter().fold(0u128, |s, l| s.saturating_add(l.1));
                        if a > held {
                            lots.push_front((None, a - held));
                            out.credited = true;
                        }
                        let mixed = lots.iter().any(|l| l.0.is_some() && l.1 > 0)
                            && lots.iter().any(|l| l.0.is_none() && l.1 > 0);
                        let mut p = vec![0u128; n];
                        let mut rest = a;
                        while rest > 0 {
                            let lot = if newest {
                                lots.back_mut()
                            } else {
                                lots.front_mut()
                            }
                            .expect("enough held after the credit");
                            let take = lot.1.min(rest);
                            lot.1 -= take;
                            rest -= take;
                            if let Some(i) = lot.0 {
                                p[i] += take;
                            }
                            if lot.1 == 0 {
                                if newest {
                                    lots.pop_back();
                                } else {
                                    lots.pop_front();
                                }
                            }
                        }
                        out.parts.push(p);
                        out.mixed.push(mixed);
                    }
                }
            }
            for l in &lots {
                if let Some(i) = l.0 {
                    out.end[i] = out.end[i].saturating_add(l.1);
                }
            }
            out.end_mixed = lots.iter().any(|l| l.0.is_some() && l.1 > 0)
                && lots.iter().any(|l| l.0.is_none() && l.1 > 0);
        }
        AllocationRule::Libr => {
            let mut b: u128 = 0;
            let mut h = vec![0u128; n];
            for ev in evs {
                match *ev {
                    Ev::In(t, a) => {
                        b = b.saturating_add(a);
                        if let Some(i) = t {
                            h[i] = h[i].saturating_add(a);
                        }
                        out.parts.push(Vec::new());
                        out.mixed.push(false);
                    }
                    Ev::Out(a) => {
                        if a > b {
                            out.credited = true;
                            b = a;
                        }
                        let t: u128 = sat_sum(&h).0;
                        let mixed = b > t && t > 0;
                        b -= a;
                        let mut p = vec![0u128; n];
                        if t > b {
                            p = split(t - b, &h, m);
                            for i in 0..n {
                                h[i] -= p[i];
                            }
                        }
                        out.parts.push(p);
                        out.mixed.push(mixed);
                    }
                }
            }
            let t: u128 = sat_sum(&h).0;
            out.end_mixed = t > 0 && b > t;
            out.end = h;
        }
    }
    out
}

/// §5.1 lower bound: `sure[i]` is event i's sure part (inflows only). Returns each event's
/// bound (0 for inflows) and the end's bound.
fn lower_bound(evs: &[Ev], sure: &[u128], m: Mutations) -> (Vec<u128>, u128) {
    let (mut s, mut o) = (0u128, 0u128);
    let mut bounds = Vec::with_capacity(evs.len());
    for (i, ev) in evs.iter().enumerate() {
        match *ev {
            Ev::In(_, a) => {
                let sp = sure[i].min(a);
                s = s.saturating_add(sp);
                if !m.bound_ignores_other {
                    o = o.saturating_add(a - sp);
                }
                bounds.push(0);
            }
            Ev::Out(a) => {
                let held = s.saturating_add(o);
                if a > held {
                    o = o.saturating_add(a - held);
                }
                bounds.push(a.saturating_sub(o));
                let from_sure = s.min(a);
                s -= from_sure;
                o -= (a - from_sure).min(o);
            }
        }
    }
    (bounds, s)
}

// ---------------------------------------------------------------------------------------------
// Histories (§4.5 rule 2)
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    In,
    Out,
    Fee,
}

#[derive(Debug, Clone)]
struct Mv {
    kind: Kind,
    tx: String,
    block: u64,
    tx_index: u32,
    /// Transfer index (0 for a fee).
    index: u32,
    /// Place in the transaction: index + 1, a fee 0.
    place: u32,
    time: u64,
    /// The other side: sender of an inflow, recipient of an outflow; none for a fee.
    other: Option<Address>,
    amount: u128,
    /// The transfer's asset as the history names it (a fee: the key's).
    asset: Asset,
}

/// The order of a history (Ethereum: block, position, place, hash; Tron: block, kind, hash,
/// place), as one comparable tuple.
type Order = (u64, u32, u32, String, u32);

fn order_of(chain: Chain, kind: Kind, block: u64, tx_index: u32, place: u32, tx: &str) -> Order {
    if chain == Chain::Tron {
        let rank = match kind {
            Kind::In => 0,
            Kind::Fee => 1,
            Kind::Out => 2,
        };
        (block, rank, 0, tx.to_string(), place)
    } else {
        (block, tx_index, place, tx.to_string(), 0)
    }
}

fn mv_order(chain: Chain, mv: &Mv) -> Order {
    order_of(chain, mv.kind, mv.block, mv.tx_index, mv.place, &mv.tx)
}

enum Read {
    Ok(Vec<Mv>, Vec<Piece>),
    Busy,
    Failed(String),
}

// ---------------------------------------------------------------------------------------------
// The trace state
// ---------------------------------------------------------------------------------------------

/// A traced inflow (forward) or traced outflow (backward), §4.5 Terms.
#[derive(Debug, Clone)]
struct Traced {
    block: u64,
    tx_index: u32,
    index: u32,
    tx: String,
    other: Address,
    time: u64,
    amount: u128,
    equiv: u128,
    certain: u128,
    hop: u32,
    path: Vec<String>,
    mixed: Option<String>,
    transfer_amount: u128,
    by_lookup: bool,
    /// Backward: what was traced back of it.
    back_a: u128,
    back_e: u128,
    back_c: u128,
}

impl Traced {
    fn target_order(&self) -> (u64, u32, u32, String, String) {
        (
            self.block,
            self.tx_index,
            self.index + 1,
            self.tx.clone(),
            self.other.to_string(),
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Ending {
    Budget,
    Error,
    Busy,
    Zero,
    HopLimit,
    /// Rules 14 and 15: an endpoint with its own claim (heuristic, confidence, evidence).
    Checked(&'static str, Confidence, Vec<String>),
    /// Rules 20 and 21: an endpoint at a label (its title is the lead's), with its claim.
    Own(Own),
    /// Rules 27 to 29: unlisted ether that cannot be placed (the detail).
    Unlisted(String),
}

/// An endpoint's own claim, category and evidence (rules 14, 15, 20 and 21).
#[derive(Debug, Clone, PartialEq, Eq)]
struct Own {
    claim: RClaim,
    category: EntityCategory,
    evidence: Option<Vec<String>>,
}

#[derive(Debug, Clone, Default)]
struct Rec {
    sa: u128,
    se: u128,
    sc: u128,
}

type OutKey = (u64, u32, u32, String, Option<Address>);

struct Key {
    addr: Address,
    /// The key's asset (Terms "key", 8a8fb9a: set when it is first reached, never changed).
    asset: Asset,
    /// Rule 17: a key that rule 14 ended as "Sent to a contract", backward.
    swap_key: bool,
    pending: u128,
    traced: Vec<Traced>,
    hist: Option<Vec<Mv>>,
    /// Rule 27: the history lists unlisted ether; the key's pieces (after its last
    /// placement); the other pieces this step's placement gave (rule 28).
    listed_pieces: bool,
    pieces: Vec<Piece>,
    other: Vec<Piece>,
    stepped: bool,
    ended: Option<(Ending, usize)>,
    rest: Option<usize>,
    hop_lead: Option<usize>,
    recs: Vec<(OutKey, Rec)>,
    over: u128,
    /// Rule 20 step 3: the exempt seed address's label that stops.
    start_label: Option<Label>,
    /// Rule 20: the address is followed through by its label.
    followed: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Class {
    Rest,
    NotFollowed,
    Busy,
    Burned,
    Issued,
    Credit,
    /// Rules 14 and 15: an endpoint whose claim is its own.
    Checked,
}

#[derive(Debug, Clone)]
struct LeadState {
    class: Class,
    kind: LeadKind,
    title: String,
    address: Address,
    via: Option<Address>,
    tx: Option<String>,
    time: Option<u64>,
    hops: u32,
    path: Vec<String>,
    amount: u128,
    equiv: u128,
    certain: u128,
    mixed: Option<String>,
    /// A credit lead's evidence (§4.5 rule 10).
    credit_evidence: Option<&'static str>,
    asset: Asset,
    /// A checked endpoint's claim (rules 14 and 15) or a busy history's evidence (rule 9).
    own: Option<Own>,
}

/// Whether a lead has a traced inflow's (or outflow's) route: hop count, path, transaction,
/// other side and time (§4.5 Terms).
fn same_route(l: &LeadState, r: &Traced) -> bool {
    l.hops == r.hop
        && l.path == r.path
        && l.tx.as_ref() == Some(&r.tx)
        && l.via.as_ref() == Some(&r.other)
        && l.time == Some(r.time)
}

/// Gives a lead a traced inflow's (or outflow's) route (§4.5 Terms: all five).
fn take_route(l: &mut LeadState, r: &Traced) {
    l.via = Some(r.other.clone());
    l.tx = Some(r.tx.clone());
    l.time = Some(r.time);
    l.hops = r.hop;
    l.path = r.path.clone();
}

/// §4.5 rule 10: the evidence of a credit part's lead and of a lead for a traced outflow the
/// sender's history lacks.
const CREDIT_PART_EVIDENCE: &str =
    "credited without a transfer the history shows (rewards, withdrawals or other credits)";
const CREDIT_NO_OUTFLOW_EVIDENCE: &str = "the transfer is not in the sender's history";

/// An address's facts as read (rule 13).
#[derive(Debug, Clone)]
enum FactRead {
    Ok(AccountSummary),
    Failed(String),
}

struct Trace<'a> {
    data: &'a Data,
    cfg: &'a AccountTraceConfig,
    m: Mutations,
    cov: &'a mut Coverage,
    chain: Chain,
    seed_addr: Address,
    forward: bool,
    min: u128,
    keys: Vec<Key>,
    index: BTreeMap<(Address, Option<Address>), usize>,
    /// Rule 13: facts read so far, and how many reads were made.
    facts: BTreeMap<Address, FactRead>,
    checks: u32,
    /// Rules 16 and 17: the swaps counted (transaction, address, contract).
    swaps: BTreeSet<(String, Address, Address)>,
    leads: Vec<LeadState>,
    flows: Vec<RFlow>,
    small: Vec<RSmall>,
    histories: u32,
    steps: u64,
    fees: u128,
    below: u128,
    shortfalls: u32,
    budget_exhausted: bool,
    /// The mutation "a swap counted at every raised increase": the counts past the first.
    extra_swaps: u32,
    /// The seed transfers' senders (only for the mutation that exempts them backward).
    seed_senders: BTreeSet<Address>,
    /// Rule 22: the labels seen, in the order first added.
    seen: Vec<RSeen>,
    /// Rule 23: each flow's numbering (its transfer's index, numbered by the lookup).
    flow_ids: Vec<(u32, bool)>,
    /// Rule 28: balances read (kept for the trace), reads per address, addresses placed.
    balances: BTreeMap<(Address, u64), u128>,
    balance_reads: BTreeMap<Address, u32>,
    placed: BTreeSet<Address>,
    /// Rule 13 (e): facts read for placing only, kept apart.
    place_facts: BTreeMap<Address, FactRead>,
    /// Rule 29: the backward unlisted-source leads, by key and title.
    unlisted_leads: BTreeMap<(usize, String), usize>,
}

/// A followed outflow's increase and route (rule 7), for the swap test (rule 16).
struct Swap {
    da: u128,
    de: u128,
    dc: u128,
    hop: u32,
    path: Vec<String>,
    mixed: Option<String>,
    /// An earlier step already sent something on this outflow.
    raised: bool,
}

/// Rule 14 step 2: `CONTRACT_WALLET_NAMES`.
const CONTRACT_WALLET_NAMES: [&str; 2] = ["GnosisSafeProxy", "SafeProxy"];

/// Rule 14 step 2: `SAFE_PROXY_CODE_HASHES`, as TRACING.md lists them (8a8fb9a).
pub const SAFE_PROXY_CODE_HASHES: [&str; 4] = [
    "0xf8fffcb9b9c73fbc4ffb6dc52f0001fa998951e0d4177894b1b899f7732b6eaf",
    "0xaea7d4252f6245f301e540cfbee27d3a88de543af8e49c5c62405d5499fab7e5",
    "0xb89c1b3bdf2cf8827818646bce9a8f6e372885f8c55e5c07acbd307cb133b000",
    "0xd7d408ebcd99b2b70be43e20253d6d92a8ea8fab29bd3be7f55b10032331fb4c",
];
/// Rule 14 step 3: `ACCOUNT_SERVICE_HIGH` and `ACCOUNT_SERVICE_MEDIUM`.
const ACCOUNT_SERVICE_HIGH: u64 = 10_000;
const ACCOUNT_SERVICE_MEDIUM: u64 = 1_000;
/// Rule 13: `ACCOUNT_CHECKS_PER_ADDRESS`, and the budget's floor.
const ACCOUNT_CHECKS_PER_ADDRESS: u32 = 4;
const ACCOUNT_CHECKS_AT_LEAST: u32 = 20;
/// Rule 15: `SWEEP_LEFTOVER_PER_MILLE`, `DEPOSIT_HIGH_SWEEPS`, `DEPOSIT_HIGH_SENDERS`.
const SWEEP_LEFTOVER_PER_MILLE: u128 = 10;
const DEPOSIT_HIGH_SWEEPS: u32 = 3;
const DEPOSIT_HIGH_SENDERS: usize = 2;

// ---------------------------------------------------------------------------------------------
// Unlisted ether (§4.5 rules 27 to 29)
// ---------------------------------------------------------------------------------------------

/// Rule 29: an element of a backward replay: a history movement or a placed piece.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum El {
    M(usize),
    P(usize),
}

/// Rule 27: a piece of unlisted ether.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Piece {
    a: u64,
    b: u64,
    inflow: bool,
    amount: u128,
}

/// Rule 28: `MAX_BALANCE_READS`.
const MAX_BALANCE_READS: u32 = 200;

/// Rule 28: signed arithmetic stops at ±(2^127 − 1).
const SMAX: i128 = i128::MAX;

fn signed(v: u128) -> i128 {
    i128::try_from(v).unwrap_or(SMAX)
}

fn s_add(a: i128, b: i128) -> i128 {
    a.saturating_add(b).max(-SMAX)
}

fn s_sub(a: i128, b: i128) -> i128 {
    a.saturating_sub(b).max(-SMAX)
}

/// Rule 29: an amount in the asset's decimals, a point only when needed, no trailing zeros.
fn units(v: u128, decimals: u8) -> String {
    let d = decimals as usize;
    let s = v.to_string();
    if d == 0 {
        return s;
    }
    let s = format!("{s:0>width$}", width = d + 1);
    let (int, frac) = s.split_at(s.len() - d);
    let frac = frac.trim_end_matches('0');
    if frac.is_empty() {
        int.to_string()
    } else {
        format!("{int}.{frac}")
    }
}

/// Why a placement failed (rule 28).
enum PlaceFail {
    SameBlock(Piece),
    Left(Piece),
    TooMany(Piece, u64, u64),
}

// ---------------------------------------------------------------------------------------------
// Bridges (§4.5 rules 23 to 25)
// ---------------------------------------------------------------------------------------------

/// Rule 23: a transfer into a bridge.
#[derive(Debug, Clone)]
struct Entry {
    tx: String,
    from: Address,
    index: u32,
    /// Numbered by the lookup (else by a history).
    lookup: bool,
    transfer_amount: u128,
    part: u128,
}

/// Rule 24: Arbitrum's alias of an address (*F* + 0x1111…1111 modulo 2^160).
fn alias(a: &Address) -> Option<String> {
    let h = a.as_str().strip_prefix("0x")?;
    if h.len() != 40 {
        return None;
    }
    let add = "1111000000000000000000000000000000001111";
    let mut out = [0u8; 40];
    let mut carry = 0u32;
    for i in (0..40).rev() {
        let x = h.as_bytes()[i];
        let v = (x as char).to_digit(16)? + (add.as_bytes()[i] as char).to_digit(16)? + carry;
        out[i] = std::char::from_digit(v % 16, 16)? as u8;
        carry = v / 16;
    }
    Some(format!("0x{}", String::from_utf8(out.to_vec()).ok()?))
}

/// Rule 24: the chain's name in texts.
fn chain_name(c: Chain) -> &'static str {
    match c {
        Chain::Bitcoin => "Bitcoin",
        Chain::Ethereum => "Ethereum",
        Chain::Tron => "Tron",
        Chain::Arbitrum => "Arbitrum One",
        Chain::Optimism => "OP Mainnet",
        Chain::Base => "Base",
    }
}

/// Rule 24: "covers".
fn covers(r: &BridgeDeposit, a: u128, m: Mutations) -> bool {
    if m.covers_unstated_exact && r.fee.unstated {
        return a == r.amount;
    }
    r.amount.checked_add(r.fee.stated.unwrap_or(0)) == Some(a) || (r.fee.unstated && a >= r.amount)
}

fn wormholes(r: &BridgeDeposit) -> bool {
    matches!(
        r.protocol,
        BridgeProtocol::Wormhole | BridgeProtocol::WormholeWithPayload
    )
}

/// Rule 24 step 9: two records that say the same.
fn say_same(a: &BridgeDeposit, b: &BridgeDeposit) -> bool {
    let strip = |r: &BridgeDeposit| {
        let mut r = r.clone();
        r.index = 0;
        r.arrival = None;
        r.withdrawal = None;
        if let Some(w) = &mut r.wormhole {
            w.sequence = 0;
        }
        r
    };
    strip(a) == strip(b)
}

/// Rule 24, step by step: an outcome, or the reason it is not recorded.
type Step<T> = Result<T, String>;

// ---------------------------------------------------------------------------------------------
// Labels (§4.5 rule 19)
// ---------------------------------------------------------------------------------------------

/// Rule 19: category names as titles show them.
fn category_name(c: EntityCategory) -> &'static str {
    use EntityCategory::*;
    match c {
        Exchange => "exchange",
        TokenIssuer => "token issuer",
        Mixer => "mixer",
        Bridge => "bridge",
        Dex => "DEX",
        Defi => "DeFi protocol",
        SwapService => "swap service",
        PaymentProcessor => "payment processor",
        WalletService => "wallet service",
        MiningPool => "mining pool",
        Gambling => "gambling",
        Darknet => "darknet market",
        Scam => "scam",
        Ransomware => "ransomware",
        Hack => "hack / theft",
        TerroristFinancing => "terrorist financing",
        Sanctioned => "sanctioned",
        Individual => "individual",
        UnknownService => "unidentified service",
    }
}

/// Rule 19: a category is an endpoint unless it is one of these five.
fn endpoint_category(c: EntityCategory, m: Mutations) -> bool {
    use EntityCategory::*;
    if m.label_scam_endpoint && c == Scam {
        return true;
    }
    !matches!(
        c,
        Individual | Ransomware | Hack | Scam | TerroristFinancing
    )
}

/// Rule 21: the categories that collect deposits.
fn collects_deposits(c: EntityCategory) -> bool {
    use EntityCategory::*;
    matches!(
        c,
        Exchange
            | TokenIssuer
            | SwapService
            | PaymentProcessor
            | WalletService
            | Gambling
            | Darknet
            | Sanctioned
            | UnknownService
    )
}

/// A label's attribution (rule 19: a label's claim is one).
struct Attr {
    source: String,
    confidence: Confidence,
    as_of: Option<String>,
    url: Option<String>,
}

fn attr(l: &Label) -> Result<Attr, Refusal> {
    match &l.claim {
        Claim::Attribution {
            source,
            confidence,
            as_of,
            url,
        } => Ok(Attr {
            source: source.clone(),
            confidence: *confidence,
            as_of: as_of.clone(),
            url: url.clone(),
        }),
        _ => Err(Refusal::OutOfScope(format!(
            "a label of {} whose claim is not an attribution",
            l.address
        ))),
    }
}

fn label_claim(l: &Label) -> Result<RClaim, Refusal> {
    let a = attr(l)?;
    Ok(RClaim::Attribution {
        source: a.source,
        confidence: a.confidence,
        as_of: a.as_of,
        url: a.url,
    })
}

/// Rule 19: "a sanctioned person's" label.
fn sanctioned_person(l: &Label, m: Mutations) -> bool {
    l.category == EntityCategory::Sanctioned
        && l.note.as_deref().is_some_and(|n| {
            n.split(';').any(|p| {
                if m.person_untrimmed {
                    p == "Individual"
                } else {
                    p.trim() == "Individual"
                }
            })
        })
}

/// Rule 19: a label's title.
fn label_title(l: &Label) -> String {
    if l.entity.is_empty() {
        category_name(l.category).to_string()
    } else {
        format!("{} ({})", l.entity, category_name(l.category))
    }
}

/// Rule 19: a label's evidence.
fn label_evidence(l: &Label) -> Result<String, Refusal> {
    let a = attr(l)?;
    let mut t = if l.entity.is_empty() {
        format!("labelled by {}", a.source)
    } else {
        format!("labelled {} by {}", l.entity, a.source)
    };
    if let Some(d) = &a.as_of {
        t.push_str(&format!(" (as of {d})"));
    }
    if let Some(u) = &a.url {
        t.push_str(&format!(": {u}"));
    }
    Ok(t)
}

fn zero_address(chain: Chain) -> Address {
    match chain {
        Chain::Tron => Address::parse(Chain::Tron, "T9yD14Nj9j7xAB4dbGeiX9h8unkKHxuWwb").unwrap(),
        c => Address::parse(c, "0x0000000000000000000000000000000000000000").unwrap(),
    }
}

fn rule_name(r: AllocationRule) -> &'static str {
    match r {
        AllocationRule::ProRata => "pro-rata",
        AllocationRule::Fifo => "fifo",
        AllocationRule::Lifo => "lifo",
        AllocationRule::Libr => "libr",
        AllocationRule::Poison => "poison",
    }
}

/// Computes the report the trace must give.
pub fn run(
    seed: &AccountSeed,
    cfg: &AccountTraceConfig,
    data: &Data,
    m: Mutations,
    cov: &mut Coverage,
) -> Result<RReport, Refusal> {
    // §4.5: the exact rules cover labels off, address checks off or on, on Ethereum and Tron.
    let chain = data.chain.unwrap_or(Chain::Ethereum);
    if chain == Chain::Bitcoin {
        return Err(Refusal::OutOfScope(format!("chain {chain:?}")));
    }
    let tx = data
        .txs
        .get(&seed.tx_hash)
        .ok_or_else(|| Refusal::Missing(format!("transaction {}", seed.tx_hash)))?;
    ARITH.with(|c| c.set(ArithSeen::default()));
    MUTATIONS_NO_CUT.with(|c| c.set(m.sat_no_cut));
    // Rule 1: the seed, its conditions in rule 1's order: confirmed (in a block; as of a
    // block, at or below it), then succeeded.
    let block = match tx.block.clone() {
        Some(b) => b,
        // The mutation (rule 1 before D2): confirmation asked only as of a block.
        None if m.unconfirmed_traced && cfg.as_of_height.is_none() => ct_core::BlockRef {
            height: 0,
            hash: String::new(),
            time: 0,
        },
        None => {
            hit(cov, "seed.refused");
            if cfg.as_of_height.is_none() {
                // "A transaction in no block is refused also without an as-of block" (D2).
                hit(cov, "seed.unconfirmed_without_as_of");
            }
            return Err(Refusal::Seed(SeedRefusal::Unconfirmed));
        }
    };
    if let Some(h) = cfg.as_of_height
        && block.height > h
    {
        hit(cov, "seed.refused");
        return Err(Refusal::Seed(SeedRefusal::NotConfirmedAsOf));
    }
    if !tx.success {
        hit(cov, "seed.refused");
        return Err(Refusal::Seed(SeedRefusal::Failed));
    }
    if tx
        .transfers
        .iter()
        .any(|t| t.to == seed.to && t.from == seed.to && t.asset.contract == seed.token)
    {
        hit(cov, "seed.self_transfer");
    }
    if tx
        .transfers
        .iter()
        .any(|t| t.to == seed.to && t.asset.contract != seed.token)
    {
        hit(cov, "seed.other_assets");
    }
    let seeds: Vec<&ct_core::Transfer> = tx
        .transfers
        .iter()
        .filter(|t| t.to == seed.to && t.from != seed.to && t.asset.contract == seed.token)
        .collect();
    if seeds.is_empty() {
        hit(cov, "seed.no_transfer");
        return Err(Refusal::Seed(SeedRefusal::NoTransfer));
    }
    let sum: u128 = seeds
        .iter()
        .map(|t| t.amount.raw)
        .fold(0u128, u128::saturating_add);
    let traced = match cfg.seed_share {
        Some(s) if s == 0 || s > sum => {
            hit(
                cov,
                if s == 0 {
                    "seed.share_zero"
                } else {
                    "seed.share_above"
                },
            );
            return Err(Refusal::Seed(SeedRefusal::Share));
        }
        Some(s) => {
            hit(cov, "seed.share");
            s
        }
        None => sum,
    };
    let min = match cfg.min_amount {
        Some(x) if x > traced => {
            hit(cov, "seed.refused");
            return Err(Refusal::Seed(SeedRefusal::Minimum));
        }
        Some(x) => x.max(1),
        None => (traced / 1000).max(1),
    };
    let asset = seeds[0].asset.clone();
    let forward = cfg.direction == Direction::Forward;
    let mut t = Trace {
        data,
        cfg,
        m,
        cov,
        chain,
        seed_addr: seed.to.clone(),
        forward,
        min,
        keys: Vec::new(),
        index: BTreeMap::new(),
        facts: BTreeMap::new(),
        checks: 0,
        swaps: BTreeSet::new(),
        leads: Vec::new(),
        flows: Vec::new(),
        small: Vec::new(),
        histories: 0,
        steps: 0,
        fees: 0,
        below: 0,
        shortfalls: 0,
        budget_exhausted: false,
        extra_swaps: 0,
        seed_senders: seeds.iter().map(|t| t.from.clone()).collect(),
        seen: Vec::new(),
        flow_ids: Vec::new(),
        balances: BTreeMap::new(),
        balance_reads: BTreeMap::new(),
        placed: BTreeSet::new(),
        place_facts: BTreeMap::new(),
        unlisted_leads: BTreeMap::new(),
    };
    hit(
        t.cov,
        if forward {
            "direction.forward"
        } else {
            "direction.backward"
        },
    );
    hit(
        t.cov,
        match cfg.rule {
            AllocationRule::ProRata => "rule.pro_rata",
            AllocationRule::Fifo => "rule.fifo",
            AllocationRule::Lifo => "rule.lifo",
            AllocationRule::Libr => "rule.libr",
            AllocationRule::Poison => "rule.poison",
        },
    );
    if seeds.len() > 1 {
        hit(t.cov, "seed.several_transfers");
    }
    if cfg.mixed_in.is_some() {
        hit(t.cov, "seed.mixed_in");
    }
    if cfg.check_addresses {
        hit(t.cov, "checks.on");
    }
    let amounts: Vec<u128> = seeds.iter().map(|t| t.amount.raw).collect();
    let shares = apportion(traced, &amounts, m);
    let mut seed_entries: Vec<Entry> = Vec::new();
    for (s, share) in seeds.iter().zip(shares) {
        if share == 0 {
            hit(t.cov, "seed.zero_share");
            continue;
        }
        seed_entries.push(Entry {
            tx: tx.hash.clone(),
            from: s.from.clone(),
            index: s.index,
            lookup: true,
            transfer_amount: s.amount.raw,
            part: share,
        });
        let item = Traced {
            block: block.height,
            tx_index: tx.tx_index,
            index: s.index,
            tx: tx.hash.clone(),
            other: if forward {
                s.from.clone()
            } else {
                seed.to.clone()
            },
            time: block.time,
            amount: share,
            equiv: share,
            certain: if cfg.mixed_in.is_some() { 0 } else { share },
            hop: 0,
            path: vec![tx.hash.clone()],
            mixed: cfg.mixed_in.clone(),
            transfer_amount: s.amount.raw,
            by_lookup: true,
            back_a: 0,
            back_e: 0,
            back_c: 0,
        };
        let at = if forward {
            seed.to.clone()
        } else {
            s.from.clone()
        };
        t.reach(&at, &asset, item);
    }
    t.work()?;
    let seen = ARITH.with(|c| c.get());
    if seen.wide {
        hit(t.cov, "split.wide");
    }
    if seen.all_zero {
        hit(t.cov, "apportion.all_zero");
    }
    if seen.stopped {
        hit(t.cov, "sum.stopped");
    }
    let stats = RStats {
        histories: t.histories,
        fees: t.fees,
        below_threshold: t.below,
        shortfalls: t.shortfalls,
        over_allocated: t
            .keys
            .iter()
            .map(|k| k.over)
            .fold(0u128, u128::saturating_add),
        budget_exhausted: t.budget_exhausted,
        swaps: t.swaps.len() as u32 + t.extra_swaps,
        unlisted_placed: t.placed.len() as u32,
        addresses_checked: t.checks,
    };
    let mut leads = t.finish();
    if forward {
        t.exits(&mut leads, &seed_entries, seed.token.as_ref())?;
    }
    Ok(RReport {
        seed_amount: traced,
        min_amount: min,
        seed_from: seeds[0].from.clone(),
        seed_transfer_amount: sum,
        leads,
        flows: t.flows,
        labels_seen: t.seen,
        small_branches: t.small,
        stats,
        conserves: cfg.rule != AllocationRule::Poison,
    })
}

impl Trace<'_> {
    fn at_limit(&self, hop: u32) -> bool {
        if self.m.hop_off_by_one {
            hop > self.cfg.max_hops
        } else {
            hop >= self.cfg.max_hops
        }
    }

    fn is_small(&self, e: u128) -> bool {
        if self.m.min_inclusive {
            e <= self.min
        } else {
            e < self.min
        }
    }

    fn after_as_of(&self, block: u64) -> bool {
        match self.cfg.as_of_height {
            Some(h) if self.m.asof_later => block >= h,
            Some(h) => block > h,
            None => false,
        }
    }

    fn cap(&self, v: u128, cap: u128) -> u128 {
        if self.m.uncapped { v } else { v.min(cap) }
    }

    // -- reaching keys (§4.5 Terms, "Reaching a key again"; rule 3 pending) --

    fn key(&mut self, addr: &Address, asset: &Asset) -> usize {
        let id = (addr.clone(), asset.contract.clone());
        if let Some(&k) = self.index.get(&id) {
            return k;
        }
        if self.keys.iter().any(|k| &k.addr == addr) {
            hit(self.cov, "key.second_asset");
        }
        self.keys.push(Key {
            addr: addr.clone(),
            asset: asset.clone(),
            swap_key: false,
            pending: 0,
            traced: Vec::new(),
            hist: None,
            listed_pieces: false,
            pieces: Vec::new(),
            other: Vec::new(),
            stepped: false,
            ended: None,
            rest: None,
            hop_lead: None,
            recs: Vec::new(),
            over: 0,
            start_label: None,
            followed: false,
        });
        self.index.insert(id, self.keys.len() - 1);
        self.keys.len() - 1
    }

    fn reach(&mut self, addr: &Address, asset: &Asset, mut item: Traced) {
        let k = self.key(addr, asset);
        if item.amount > item.transfer_amount {
            hit(self.cov, "cap.transfer");
        }
        item.amount = self.cap(item.amount, item.transfer_amount);
        item.certain = item.certain.min(item.amount);
        self.keys[k].pending = self.keys[k].pending.saturating_add(item.equiv.max(1));
        let same_exact = |x: &Traced| {
            x.tx == item.tx
                && x.block == item.block
                && x.index == item.index
                && x.other == item.other
        };
        let same_cross = |x: &Traced| {
            x.by_lookup != item.by_lookup
                && x.tx == item.tx
                && x.block == item.block
                && x.other == item.other
                && x.transfer_amount == item.transfer_amount
        };
        // Forward: key order; backward: target order (the list is kept in it).
        let found = self.keys[k]
            .traced
            .iter()
            .position(same_exact)
            .or_else(|| self.keys[k].traced.iter().position(same_cross));
        if let Some(j) = found {
            hit(self.cov, "transfer.joined");
            if self.keys[k].traced[j].index != item.index {
                hit(self.cov, "transfer.joined_renumbered");
            }
            let uncapped = self.m.uncapped;
            let x = &mut self.keys[k].traced[j];
            let sum = x.amount.saturating_add(item.amount);
            if sum > x.transfer_amount {
                hit(self.cov, "cap.transfer");
            }
            x.amount = if uncapped {
                sum
            } else {
                sum.min(x.transfer_amount)
            };
            x.certain = x.certain.saturating_add(item.certain).min(x.amount);
            x.equiv = x.equiv.saturating_add(item.equiv);
            if item.hop < x.hop {
                x.hop = item.hop;
                x.path = item.path;
            }
            if x.mixed.is_none() {
                x.mixed = item.mixed;
            }
            return;
        }
        if !self.keys[k].traced.is_empty() {
            hit(self.cov, "key.reached_twice");
        }
        if self.forward {
            self.keys[k].traced.push(item);
        } else {
            let o = item.target_order();
            let pos = self.keys[k]
                .traced
                .iter()
                .position(|x| x.target_order() > o)
                .unwrap_or(self.keys[k].traced.len());
            self.keys[k].traced.insert(pos, item);
        }
    }

    // -- order of work and budgets (rule 3) --

    fn work(&mut self) -> Result<(), Refusal> {
        let budget = self.cfg.max_addresses as u64 * 8;
        loop {
            let mut best: Option<usize> = None;
            let mut tie = false;
            for (i, k) in self.keys.iter().enumerate() {
                if k.pending == 0 {
                    continue;
                }
                match best {
                    None => best = Some(i),
                    Some(b) => {
                        let p = self.keys[b].pending;
                        if k.pending > p {
                            best = Some(i);
                            tie = false;
                        } else if k.pending == p {
                            best = Some(i);
                            tie = true;
                        }
                    }
                }
            }
            let Some(k) = best else { break };
            if tie {
                hit(self.cov, "work.tie");
            }
            self.keys[k].pending = 0;
            if self.steps >= budget {
                if self.keys[k].ended.is_some() {
                    hit(self.cov, "budget.steps_ended_key");
                    self.recompute(k);
                } else {
                    hit(self.cov, "budget.steps");
                    self.end(
                        k,
                        Ending::Budget,
                        "Not followed: budget used up".into(),
                        None,
                    );
                    self.budget_exhausted = true;
                }
                continue;
            }
            self.steps += 1;
            self.step(k)?;
        }
        if !self.forward {
            self.backward_hop_leads();
        }
        Ok(())
    }

    fn step(&mut self, k: usize) -> Result<(), Refusal> {
        // Rule 10 step 0: a swap key's swap test (rule 17), before its lead is recomputed.
        if self.keys[k].swap_key {
            hit(self.cov, "swap.backward_again");
            self.swap_back(k)?;
        }
        // Rule 4 / 10 step 1.
        if self.keys[k].ended.is_some() {
            self.recompute(k);
            return Ok(());
        }
        // Step 2: the zero address, at the first step only.
        let first = !self.keys[k].stepped;
        self.keys[k].stepped = true;
        if first && self.keys[k].addr == zero_address(self.chain) {
            let sym = self.keys[k].asset.symbol.clone();
            if self.forward {
                hit(self.cov, "zero.destroyed");
                self.end(
                    k,
                    Ending::Zero,
                    format!("Destroyed: {sym} sent to the zero address (burned)"),
                    None,
                );
            } else {
                hit(self.cov, "zero.issued");
                let title = if matches!(self.chain, Chain::Optimism | Chain::Base)
                    && self.keys[k].asset.contract.is_none()
                    && !self.m.portal_as_issued
                {
                    hit(self.cov, "rollup.brought_from_ethereum");
                    format!(
                        "Brought from Ethereum: ETH credited by a deposit through the {} portal",
                        chain_name(self.chain)
                    )
                } else {
                    format!("Newly issued {sym}")
                };
                self.end(k, Ending::Zero, title, None);
            }
            return Ok(());
        }
        // Step 2a: the label (rule 20), then the address checks of rule 14, at the first step
        // only.
        if first && self.first_label(k)? {
            return Ok(());
        }
        if first && self.first_checks(k)? {
            return Ok(());
        }
        // Step 3: everything at the hop limit.
        let all_at_limit = self.keys[k].traced.iter().all(|x| self.at_limit(x.hop));
        if all_at_limit {
            if self.forward {
                hit(self.cov, "hop.only_step");
                self.update_hop_lead(k);
            } else {
                hit(self.cov, "hop.backward_ended");
                self.end(
                    k,
                    Ending::HopLimit,
                    "Not followed: hop limit reached".into(),
                    None,
                );
            }
            return Ok(());
        }
        // Step 4: the history.
        if self.keys[k].hist.is_none() {
            if self.histories >= self.cfg.max_addresses {
                hit(self.cov, "budget.histories");
                self.end(
                    k,
                    Ending::Budget,
                    "Not followed: budget used up".into(),
                    None,
                );
                self.budget_exhausted = true;
                return Ok(());
            }
            self.histories += 1;
            let addr = self.keys[k].addr.clone();
            let token = self.keys[k].asset.contract.clone();
            match self.read(&addr, token.as_ref())? {
                Read::Failed(msg) => {
                    hit(self.cov, "data_error");
                    self.end(
                        k,
                        Ending::Error,
                        format!("Not followed: data error ({msg})"),
                        Some(msg),
                    );
                    return Ok(());
                }
                Read::Busy => {
                    let through = self.keys[k].followed && !self.m.followed_busy_wallet;
                    if through {
                        hit(self.cov, "label.followed_busy");
                    }
                    if self.forward && addr == self.seed_addr || through {
                        if !through {
                            hit(self.cov, "busy.seed_forward");
                        }
                        let msg = format!(
                            "the address has more than {} movements of {}; raise the history limit",
                            self.cfg.max_history, self.keys[k].asset.symbol
                        );
                        self.end(
                            k,
                            Ending::Error,
                            format!("Not followed: data error ({msg})"),
                            Some(msg),
                        );
                    } else {
                        if self.forward {
                            hit(self.cov, "busy.address");
                        } else if self.keys[k].traced.iter().any(|x| x.by_lookup) {
                            hit(self.cov, "busy.seed_backward");
                        } else {
                            hit(self.cov, "busy.address");
                        }
                        // Rule 9: Medium, with the evidence of a busy history.
                        hit(self.cov, "evidence.busy_history");
                        let text = format!(
                            "the address has more than {} movements of {} (busy wallet)",
                            self.cfg.max_history, self.keys[k].asset.symbol
                        );
                        self.end(
                            k,
                            Ending::Checked("service.busy_wallet", Confidence::Medium, vec![text]),
                            "Likely service (busy wallet)".into(),
                            None,
                        );
                    }
                    return Ok(());
                }
                Read::Ok(h, pieces) => {
                    self.keys[k].hist = Some(h);
                    if !pieces.is_empty() {
                        hit(self.cov, "unlisted.history");
                    }
                    self.keys[k].listed_pieces = !pieces.is_empty();
                    self.keys[k].pieces = pieces;
                }
            }
        }
        // Step 4a: the deposit check (rule 15), forward, not at the seed address.
        if self.forward && self.keys[k].addr != self.seed_addr && self.deposit_check(k)? {
            return Ok(());
        }
        // Step 4b: unlisted ether placed (rules 27 and 28), native-coin keys only.
        self.keys[k].other.clear();
        if self.keys[k].asset.contract.is_none() && self.keys[k].listed_pieces && self.place(k)? {
            return Ok(());
        }
        if self.forward {
            self.forward_replay(k)?;
        } else {
            self.backward_replay(k)?;
        }
        Ok(())
    }

    /// Rule 2: reads an address's history of the asset, oldest first.
    fn read(&mut self, addr: &Address, token: Option<&Address>) -> Result<Read, Refusal> {
        if let Some(msg) = self.data.failing.get(addr.as_str()) {
            return Ok(Read::Failed(msg.clone()));
        }
        let mut cursor: Option<String> = None;
        let mut seen: BTreeSet<String> = BTreeSet::new();
        let mut kept: Vec<Mv> = Vec::new();
        let mut pieces: Vec<Piece> = Vec::new();
        loop {
            let key = history_key(addr, token, cursor.as_deref());
            let page = self
                .data
                .history
                .get(&key)
                .ok_or_else(|| Refusal::Missing(format!("history page {key}")))?;
            // Rule 27: the pieces of every page read, less those after the as-of block.
            if token.is_none() {
                for u in &page.unlisted {
                    if self.after_as_of(u.from_block) {
                        hit(self.cov, "unlisted.piece_after_as_of");
                        continue;
                    }
                    pieces.push(Piece {
                        a: u.from_block,
                        b: u.to_block,
                        inflow: u.inflow,
                        amount: u.amount,
                    });
                }
            }
            if !page.unaddressed.is_empty() {
                return Err(Refusal::OutOfScope(
                    "TRX moved through a Bancor exchange".into(),
                ));
            }
            let mut later = false;
            for x in &page.transfers {
                if self.after_as_of(x.block_height) {
                    later = true;
                    hit(self.cov, "asof.after");
                    continue;
                }
                if x.from == x.to || (&x.from != addr && &x.to != addr) {
                    continue;
                }
                if self.cfg.as_of_height == Some(x.block_height) {
                    hit(self.cov, "asof.at");
                }
                let inflow = &x.to == addr;
                kept.push(Mv {
                    kind: if inflow { Kind::In } else { Kind::Out },
                    tx: x.tx_hash.clone(),
                    block: x.block_height,
                    tx_index: x.tx_index,
                    index: x.index,
                    place: x.index + 1,
                    time: x.time,
                    other: Some(if inflow { x.from.clone() } else { x.to.clone() }),
                    amount: x.amount.raw,
                    asset: x.asset.clone(),
                });
            }
            if token.is_none() {
                for f in &page.fees {
                    if self.after_as_of(f.block_height) {
                        later = true;
                        hit(self.cov, "asof.after");
                        continue;
                    }
                    if f.amount == 0 || &f.payer != addr {
                        continue;
                    }
                    if self.cfg.as_of_height == Some(f.block_height) {
                        hit(self.cov, "asof.at");
                    }
                    kept.push(Mv {
                        kind: Kind::Fee,
                        tx: f.tx_hash.clone(),
                        block: f.block_height,
                        tx_index: f.tx_index,
                        index: 0,
                        place: 0,
                        time: f.time,
                        other: None,
                        amount: f.amount,
                        asset: Asset::native(self.chain),
                    });
                }
            }
            let busy = if self.m.busy_off_by_one {
                kept.len() >= self.cfg.max_history as usize
            } else {
                kept.len() > self.cfg.max_history as usize
            };
            if busy {
                return Ok(Read::Busy);
            }
            if later {
                break;
            }
            match &page.next {
                None => break,
                Some(c) => {
                    if !seen.insert(c.clone()) {
                        return Err(Refusal::OutOfScope(
                            "a page cursor given twice (data error text not documented)".into(),
                        ));
                    }
                    cursor = Some(c.clone());
                }
            }
        }
        let chain = self.chain;
        kept.sort_by_key(|mv| mv_order(chain, mv));
        self.history_coverage(&kept, token.is_some());
        Ok(Read::Ok(kept, pieces))
    }

    fn history_coverage(&mut self, h: &[Mv], token: bool) {
        for w in h.windows(2) {
            let (a, b) = (&w[0], &w[1]);
            if a.block != b.block || a.tx == b.tx {
                continue;
            }
            match self.chain {
                Chain::Tron => {
                    if a.index == b.index && a.kind != Kind::Fee && b.kind != Kind::Fee {
                        hit(self.cov, "tron.shared_index");
                    }
                }
                _ => {
                    if !token && a.tx_index != b.tx_index {
                        hit(self.cov, "ethereum.native_positions");
                    }
                    if token && a.tx_index == 0 && b.tx_index == 0 {
                        hit(self.cov, "ethereum.token_log_index");
                    }
                }
            }
        }
        if self.chain == Chain::Tron {
            let blocks: BTreeSet<u64> = h.iter().map(|x| x.block).collect();
            for b in blocks {
                let ins = h.iter().any(|x| x.block == b && x.kind == Kind::In);
                let outs = h.iter().any(|x| x.block == b && x.kind != Kind::In);
                if ins && outs {
                    hit(self.cov, "tron.block_order");
                }
            }
        }
        if !token && h.iter().any(|x| x.kind == Kind::Fee) {
            hit(self.cov, "fees.in_history");
        }
    }

    // -- address checks (rules 13 to 15) --

    fn check_budget(&self) -> u32 {
        (self
            .cfg
            .max_addresses
            .saturating_mul(ACCOUNT_CHECKS_PER_ADDRESS))
        .max(ACCOUNT_CHECKS_AT_LEAST)
    }

    /// Rule 13: an address's facts, read at most once in a trace while fewer reads than the
    /// check budget have been made; none with address checks off or once the budget is spent.
    /// A failed read is kept like any answer (interpretation R3-2).
    fn facts(&mut self, addr: &Address) -> Result<Option<FactRead>, Refusal> {
        if !self.cfg.check_addresses {
            return Ok(None);
        }
        if let Some(f) = self.facts.get(addr) {
            if self.m.checks_counted_again {
                self.checks += 1;
            }
            hit(self.cov, "checks.read_before");
            return Ok(Some(f.clone()));
        }
        let budget = self.check_budget();
        let spent = if self.m.checks_budget_off_by_one {
            self.checks > budget
        } else {
            self.checks >= budget
        };
        if spent {
            hit(self.cov, "checks.budget_spent");
            return Ok(None);
        }
        self.checks += 1;
        let f = match self.data.failing.get(addr.as_str()) {
            Some(msg) => FactRead::Failed(msg.clone()),
            None => FactRead::Ok(
                self.data
                    .accounts
                    .get(addr.as_str())
                    .cloned()
                    .ok_or_else(|| Refusal::Missing(format!("the facts of {addr}")))?,
            ),
        };
        self.facts.insert(addr.clone(), f.clone());
        Ok(Some(f))
    }

    /// Rule 14 step 2: a contract that is not a smart-contract wallet.
    fn plain_contract(&mut self, s: &AccountSummary) -> Result<bool, Refusal> {
        if !s.is_contract {
            return Ok(false);
        }
        let hashed = s
            .code_hash
            .as_deref()
            .is_some_and(|h| SAFE_PROXY_CODE_HASHES.contains(&h.to_lowercase().as_str()));
        if s.code_hash.is_some() {
            hit(
                self.cov,
                if hashed {
                    "contract.wallet_code_hash"
                } else {
                    "contract.other_code_hash"
                },
            );
        }
        if hashed && !self.m.safe_hash_ignored {
            return Ok(false);
        }
        let listed = s
            .contract_name
            .as_deref()
            .is_some_and(|n| CONTRACT_WALLET_NAMES.contains(&n.trim()));
        if listed && s.contract_name_source.is_some() {
            hit(self.cov, "contract.wallet_source_not_enough");
        }
        let wallet = listed && (s.contract_name_source.is_none() || self.m.wallet_any_name);
        if wallet {
            hit(self.cov, "contract.wallet");
        }
        Ok(!wallet)
    }

    /// Rule 14 step 3: the activity's level, if any.
    fn activity(&self, s: &AccountSummary) -> u64 {
        if self.m.busy_counts_sum {
            s.tx_count.saturating_add(s.token_transfer_count)
        } else {
            s.tx_count.max(s.token_transfer_count)
        }
    }

    fn busy_level(&self, s: &AccountSummary) -> Option<Confidence> {
        let a = self.activity(s);
        if a >= ACCOUNT_SERVICE_HIGH {
            Some(Confidence::High)
        } else if a >= ACCOUNT_SERVICE_MEDIUM {
            Some(Confidence::Medium)
        } else {
            None
        }
    }

    /// Rule 14, at a key's first step (rule 4 step 2a, rule 10 step 2a): whether it ended.
    fn first_checks(&mut self, k: usize) -> Result<bool, Refusal> {
        let addr = self.keys[k].addr.clone();
        let Some(f) = self.facts(&addr)? else {
            return Ok(false);
        };
        let s = match f {
            FactRead::Failed(msg) => {
                hit(self.cov, "checks.failed");
                let text = format!("could not check {addr}: {msg}");
                self.end(
                    k,
                    Ending::Error,
                    format!("Not followed: data error ({text})"),
                    Some(text),
                );
                return Ok(true);
            }
            FactRead::Ok(s) => s,
        };
        if self.plain_contract(&s)?
            && let Some(l) = self.keys[k].start_label.clone()
        {
            // Rule 20 step 3: the exempt seed address ends at its start label.
            hit(self.cov, "label.start_contract");
            if l.category == EntityCategory::Bridge {
                hit(self.cov, "label.start_bridge");
            }
            self.end_at_label(k, &l)?;
            return Ok(true);
        }
        if self.plain_contract(&s)? {
            let mut ev = vec![
                "the address holds contract code: funds sent to it are pooled by the contract"
                    .to_string(),
            ];
            let title = match &s.contract_name {
                Some(name) => {
                    match (&s.contract_name_source, self.m.contract_evidence_plain) {
                        (Some(src), false) => {
                            hit(self.cov, "contract.named_source");
                            ev.push(format!("name in its verified source code: {name} ({src})"));
                        }
                        _ => {
                            hit(self.cov, "contract.named");
                            ev.push(format!("verified contract name: {name}"));
                        }
                    }
                    format!("Sent to a contract: {name} (not identified)")
                }
                None => {
                    hit(self.cov, "contract.unnamed");
                    "Sent to a contract (not identified)".to_string()
                }
            };
            if addr == self.seed_addr && self.forward {
                hit(self.cov, "contract.seed_forward");
            }
            if !self.forward {
                // Rule 17: a swap key; its swap test before its lead is made.
                hit(self.cov, "contract.backward_swap_key");
                self.keys[k].swap_key = true;
                self.swap_back(k)?;
            }
            self.end(
                k,
                Ending::Checked("account.contract", Confidence::High, ev),
                title,
                None,
            );
            return Ok(true);
        }
        let exempt = addr == self.seed_addr && self.forward
            || (!self.forward
                && self.m.busy_seed_exempt_backward
                && self.seed_senders.contains(&addr));
        let Some(level) = self.busy_level(&s) else {
            return Ok(false);
        };
        if self.keys[k].followed {
            // Rule 20: no busy test by counts at an address followed through.
            hit(self.cov, "label.followed_counts_skipped");
            return Ok(false);
        }
        if exempt {
            hit(self.cov, "busy.counts_seed_exempt");
            return Ok(false);
        }
        if level < self.cfg.stop_confidence && !self.m.busy_ignores_stop {
            hit(self.cov, "busy.counts_below_stop");
            return Ok(false);
        }
        hit(
            self.cov,
            if level == Confidence::High {
                "busy.counts_high"
            } else {
                "busy.counts_medium"
            },
        );
        if s.tx_count_at_least || s.token_transfer_count_at_least {
            hit(self.cov, "busy.counts_at_least");
        }
        let least = |b: bool| if b { "at least " } else { "" };
        let ev = vec![
            format!(
                "address has {}{} transactions and {}{} token transfers (busy wallet)",
                least(s.tx_count_at_least),
                s.tx_count,
                least(s.token_transfer_count_at_least),
                s.token_transfer_count
            ),
            "counted over the address's whole history to date, not only up to this transfer"
                .to_string(),
        ];
        self.end(
            k,
            Ending::Checked("service.busy_wallet", level, ev),
            "Likely service (busy wallet)".into(),
            None,
        );
        Ok(true)
    }

    /// Rule 15: the deposit check of a key not at the seed address; whether it ended.
    fn deposit_check(&mut self, k: usize) -> Result<bool, Refusal> {
        let hist = self.keys[k].hist.clone().expect("read");
        // Step 1: the outgoing transfers' one recipient.
        let mut d: Option<Address> = None;
        for mv in hist.iter().filter(|m| m.kind == Kind::Out) {
            let to = mv.other.clone().expect("a recipient");
            match &d {
                None => d = Some(to),
                Some(x) if *x != to => {
                    hit(self.cov, "deposit.two_recipients");
                    return Ok(false);
                }
                _ => {}
            }
        }
        let Some(d) = d else {
            return Ok(false);
        };
        // Step 2: its label decides first (rule 21), else its facts (rule 13 b).
        let mut d_label: Option<Label> = None;
        let service = match self.label(&d)?.filter(|l| self.stops(l)) {
            Some(l) if !collects_deposits(l.category) => {
                hit(self.cov, "deposit.label_not_collecting");
                return Ok(false);
            }
            Some(l) => {
                hit(self.cov, "deposit.label_service");
                d_label = Some(l);
                true
            }
            None => match self.facts(&d)? {
                Some(FactRead::Ok(s)) => {
                    !s.is_contract && self.activity(&s) >= ACCOUNT_SERVICE_MEDIUM
                }
                _ => false,
            },
        };
        // Step 3: the sweep test.
        let mut bal: u128 = 0;
        let mut senders: Vec<Address> = Vec::new();
        let mut sweeps: u32 = 0;
        for mv in &hist {
            match mv.kind {
                Kind::In => {
                    let Some(b) = bal.checked_add(mv.amount) else {
                        hit(self.cov, "deposit.balance_past_max");
                        return Ok(false);
                    };
                    bal = b;
                    let from = mv.other.clone().expect("a sender");
                    if !senders.contains(&from) {
                        senders.push(from);
                    }
                }
                Kind::Out => {
                    let p = mv.amount;
                    let left = bal.saturating_sub(p);
                    let lhs = mul_wide(left, 1_000);
                    let rhs = mul_wide(p, SWEEP_LEFTOVER_PER_MILLE);
                    if lhs == rhs && left > 0 {
                        hit(self.cov, "deposit.leftover_boundary");
                    }
                    let fails = if self.m.sweep_inclusive {
                        lhs >= rhs && left > 0
                    } else {
                        lhs > rhs
                    };
                    if fails {
                        hit(self.cov, "deposit.leftover_over");
                        return Ok(false);
                    }
                    bal = left;
                    sweeps += 1;
                }
                Kind::Fee => {}
            }
        }
        let outside = senders
            .iter()
            .filter(|a| self.m.deposit_counts_collector || **a != d)
            .count();
        if sweeps == 0 || outside == 0 {
            return Ok(false);
        }
        if !service {
            hit(self.cov, "deposit.not_service");
            return Ok(false);
        }
        // Step 4: confidence and evidence.
        let mut conf = if sweeps >= DEPOSIT_HIGH_SWEEPS && outside >= DEPOSIT_HIGH_SENDERS {
            hit(self.cov, "deposit.high");
            Confidence::High
        } else {
            hit(self.cov, "deposit.medium");
            Confidence::Medium
        };
        let mut ev = vec![
            format!(
                "every payment from this address ({sweeps}) forwarded its whole balance to {d}"
            ),
            format!("it received from {outside} other address(es)"),
            format!("{d} is a busy or labelled service wallet"),
        ];
        // Step 5: gas funding, for a token key.
        if self.keys[k].asset.contract.is_some() {
            let addr = self.keys[k].addr.clone();
            let key = history_key(&addr, None, None);
            let page = self
                .data
                .history
                .get(&key)
                .ok_or_else(|| Refusal::Missing(format!("history page {key} (gas funding)")))?;
            let mut funder: Option<(&ct_core::Transfer, (u64, u32, u32))> = None;
            for x in &page.transfers {
                if x.to != addr || x.from == addr || x.amount.raw == 0 {
                    continue;
                }
                if !self.m.gas_after_as_of
                    && let Some(h) = self.cfg.as_of_height
                    && x.block_height > h
                {
                    continue;
                }
                let pos = (x.block_height, x.tx_index, x.index);
                if funder.as_ref().is_none_or(|(_, p)| pos < *p) {
                    funder = Some((x, pos));
                }
            }
            let native = self.chain.native_symbol();
            match funder {
                Some((x, _)) if x.from == d => {
                    hit(self.cov, "deposit.gas_from_collector");
                    ev.push(format!("its first {native} (for fees) came from {d} too"));
                    if !self.m.gas_from_collector_stays {
                        conf = Confidence::High;
                    }
                }
                Some((x, _)) => {
                    hit(self.cov, "deposit.gas_other");
                    ev.push(format!(
                        "its first {native} (for fees) came from {}",
                        x.from
                    ));
                }
                None => hit(self.cov, "deposit.gas_none"),
            }
        }
        if let Some(l) = d_label {
            // Rule 21: the label's title and category, the lower confidence, both evidences.
            hit(self.cov, "deposit.labelled");
            let lc = attr(&l)?.confidence;
            if lc < conf {
                hit(self.cov, "deposit.label_lower");
            }
            if !self.m.deposit_label_conf_own {
                conf = conf.min(lc);
            }
            ev.push(label_evidence(&l)?);
            let own = Own {
                claim: RClaim::Inference {
                    heuristic: "account.deposit_address".into(),
                    confidence: conf,
                },
                category: l.category,
                evidence: Some(ev),
            };
            self.end(
                k,
                Ending::Own(own),
                format!("Likely {}: deposit address", label_title(&l)),
                None,
            );
            self.see(&l)?;
            return Ok(true);
        }
        self.end(
            k,
            Ending::Checked("account.deposit_address", conf, ev),
            "Likely service: deposit address".into(),
            None,
        );
        Ok(true)
    }

    // -- swaps (rules 16 to 18) --

    /// A transaction's lookup, as the rules read it.
    fn lookup(&self, hash: &str) -> Result<AccountTx, Refusal> {
        let tx = self
            .data
            .txs
            .get(hash)
            .cloned()
            .ok_or_else(|| Refusal::Missing(format!("transaction {hash}")))?;
        if tx.block.is_none() {
            return Err(Refusal::OutOfScope(format!(
                "a swap in a transaction in no block ({hash})"
            )));
        }
        Ok(tx)
    }

    /// The name a swap marker gives a contract: its verified name, if its facts were read.
    fn read_name(&self, a: &Address) -> Result<Option<String>, Refusal> {
        if let Some(l) = self.label(a)? {
            return Ok(Some(label_title(&l)));
        }
        Ok(match self.facts.get(a) {
            Some(FactRead::Ok(s)) => s.contract_name.clone(),
            _ => None,
        })
    }

    // -- labels (rules 19 to 22) --

    /// Rule 19: the recorded answer for an address (none with labels off).
    fn label(&self, a: &Address) -> Result<Option<Label>, Refusal> {
        match &self.data.labels {
            None => Ok(None),
            Some(map) => map
                .get(a.as_str())
                .cloned()
                .ok_or_else(|| Refusal::Missing(format!("the label of {a}"))),
        }
    }

    /// Rule 19: a label that stops.
    fn stops(&self, l: &Label) -> bool {
        let conf = l.claim.confidence();
        endpoint_category(l.category, self.m)
            && !sanctioned_person(l, self.m)
            && (conf >= self.cfg.stop_confidence || self.m.label_any_confidence)
    }

    /// Rule 19: a label followed through.
    fn through(&self, l: &Label) -> bool {
        (!endpoint_category(l.category, self.m) || sanctioned_person(l, self.m))
            && l.claim.confidence() >= self.cfg.stop_confidence
    }

    // -- bridges (rules 23 to 25) --

    /// Rule 23: every bridge lead's exits, forward.
    fn exits(
        &mut self,
        leads: &mut [RLead],
        seeds: &[Entry],
        seed_token: Option<&Address>,
    ) -> Result<(), Refusal> {
        for l in leads.iter_mut() {
            if l.kind != LeadKind::Endpoint || l.category != Some(EntityCategory::Bridge) {
                continue;
            }
            hit(self.cov, "bridge.lead");
            let b = l.address.clone().expect("an endpoint's address");
            let x = l.asset.contract.clone();
            let mut es: Vec<Entry> = Vec::new();
            if b == self.seed_addr && x.as_ref() == seed_token {
                hit(self.cov, "bridge.seed_entries");
                es.extend(seeds.iter().cloned());
            }
            for (f, &(index, lookup)) in self.flows.iter().zip(&self.flow_ids) {
                if f.to != b || f.asset.contract != x || f.amount == 0 {
                    continue;
                }
                let same = |e: &Entry| {
                    e.tx == f.tx_hash
                        && e.from == f.from
                        && if e.lookup == lookup {
                            e.index == index
                        } else {
                            e.transfer_amount == f.transfer_amount
                        }
                };
                match es.iter_mut().find(|e| same(e)) {
                    Some(e) if !self.m.exits_never_joined => {
                        hit(self.cov, "bridge.entry_joined");
                        e.part = e.part.saturating_add(f.amount);
                    }
                    _ => es.push(Entry {
                        tx: f.tx_hash.clone(),
                        from: f.from.clone(),
                        index,
                        lookup,
                        transfer_amount: f.transfer_amount,
                        part: f.amount,
                    }),
                }
            }
            if es.len() > 1 {
                hit(self.cov, "bridge.several_exits");
            }
            for e in es {
                let tx =
                    self.data.txs.get(&e.tx).cloned().ok_or_else(|| {
                        Refusal::Missing(format!("bridge exit transaction {}", e.tx))
                    })?;
                let outcome = match self.record(&tx, &b, x.as_ref(), &e)? {
                    Ok(o) => o,
                    Err(reason) => ROutcome::NotRecorded { reason },
                };
                // Rule 25: the trace gives every exit without an arrival; the one arrival a
                // reference may add is set after the trace (`read_arrivals`), outside the
                // trace's report (DISAGREEMENTS.md, interpretation 41).
                let arrival = if self.m.arrival_in_trace {
                    self.arrival(&outcome)
                } else {
                    let _ = self.arrival(&outcome);
                    None
                };
                l.exits.push(RExit {
                    tx_hash: e.tx.clone(),
                    from: e.from.clone(),
                    bridge: b.clone(),
                    asset: l.asset.clone(),
                    amount: e.part,
                    transfer_amount: e.transfer_amount,
                    outcome,
                    arrival,
                });
            }
        }
        Ok(())
    }

    /// Rule 25: the one arrival a reference gives.
    fn arrival(&mut self, o: &ROutcome) -> Option<ArrivalOutcome> {
        let ROutcome::Recorded {
            deposit, identical, ..
        } = o
        else {
            return None;
        };
        if *identical == 0 {
            return None;
        }
        let (word, chain) = match (&deposit.withdrawal, &deposit.arrival) {
            (Some(w), _) => ("withdrawals", w.chain),
            (None, Some(a)) => ("deposits", a.chain),
            _ => return None,
        };
        hit(self.cov, "bridge.identical_arrival");
        Some(ArrivalOutcome::Unknown {
            reason: format!(
                "the transaction has {} identical {word}, each with its own transaction on {}: which of them is this transfer's is not known",
                identical + 1,
                chain_name(chain)
            ),
        })
    }

    /// Rule 24: an address's bridge label.
    fn bridge_label(&self, a: &Address) -> Result<Option<Label>, Refusal> {
        Ok(self.label(a)?.filter(|l| {
            l.category == EntityCategory::Bridge
                && !l.entity.is_empty()
                && (l.claim.confidence() >= self.cfg.stop_confidence || self.m.bridge_label_any)
        }))
    }

    fn of_bridge(&self, a: &Address, n: &str) -> Result<bool, Refusal> {
        Ok(self.bridge_label(a)?.is_some_and(|l| l.entity == n))
    }

    /// Rule 24: into(*Y*, *a*).
    fn bridge_into(
        &self,
        tx: &AccountTx,
        y: Option<&Address>,
        a: u128,
        n: &str,
    ) -> Result<Vec<ct_core::Transfer>, Refusal> {
        let mut out = Vec::new();
        for t in &tx.transfers {
            if t.asset.contract.as_ref() == y
                && t.amount.raw == a
                && self.of_bridge(&t.to, n)?
                && !self.of_bridge(&t.from, n)?
            {
                out.push(t.clone());
            }
        }
        Ok(out)
    }

    /// Rule 24: the outcome for one exit.
    fn record(
        &mut self,
        tx: &AccountTx,
        b: &Address,
        x: Option<&Address>,
        e: &Entry,
    ) -> Result<Step<ROutcome>, Refusal> {
        let (f, k) = (&e.from, e.transfer_amount);
        // Step 1.
        if !matches!(
            self.chain,
            Chain::Ethereum | Chain::Arbitrum | Chain::Optimism | Chain::Base
        ) {
            hit(self.cov, "bridge.tron");
            return Ok(Err(format!(
                "bridge records are not read on {}",
                chain_name(self.chain)
            )));
        }
        // Step 2.
        let Some(bl) = self.bridge_label(b)? else {
            let own = self.label(b)?;
            return Ok(Err(
                if own.is_some_and(|l| l.category == EntityCategory::Bridge && l.entity.is_empty())
                {
                    hit(self.cov, "bridge.no_entity");
                    format!(
                        "{b}'s bridge label names no bridge (its entity is empty): which contracts are the same bridge, and so which records are its, is not known"
                    )
                } else {
                    hit(self.cov, "bridge.not_labelled");
                    format!("{b} is not a labelled bridge")
                },
            ));
        };
        let n = bl.entity.clone();
        // Step 3.
        let Some(all) = tx.bridge_deposits.clone() else {
            hit(self.cov, "bridge.no_records_read");
            return Ok(Err(
                "the transaction was read without its deposit records (read again to see them)"
                    .into(),
            ));
        };
        let mut rs: Vec<BridgeDeposit> = Vec::new();
        for r in &all {
            let relay_ok = match &r.relay {
                None => true,
                Some(x) => self.of_bridge(x, &n)?,
            };
            if self.of_bridge(&r.contract, &n)? && relay_ok {
                rs.push(r.clone());
            }
        }
        let fa = alias(f);
        let names = |r: &BridgeDeposit| match &r.depositor {
            None => true,
            Some(d) => {
                d == f
                    || (r.withdrawal.is_none()
                        && !wormholes(r)
                        && !self.m.alias_ignored
                        && fa.as_deref() == Some(d.as_str()))
            }
        };
        // Step 4.
        let mut mm: Vec<BridgeDeposit> = rs
            .iter()
            .filter(|r| r.token.as_ref() == x && covers(r, k, self.m) && names(r))
            .cloned()
            .collect();
        if mm
            .iter()
            .any(|r| r.depositor.as_ref() != Some(f) && r.depositor.is_some())
        {
            hit(self.cov, "bridge.alias");
        }
        // Step 5.
        if mm.iter().any(|r| r.depositor.is_none()) {
            hit(self.cov, "bridge.pairing");
            mm = match self.pair_by_amount(tx, &rs, x, k, f, b, &n)? {
                Ok(v) => v,
                Err(why) => return Ok(Err(why)),
            };
        } else if mm.iter().any(wormholes) {
            hit(self.cov, "bridge.wormhole_named");
            mm = match self.wormhole_named(tx, &rs, x, k, f, b, &n)? {
                Ok(v) => v,
                Err(why) => return Ok(Err(why)),
            };
        }
        // Step 6.
        let w = self.weth(x);
        let mut wrap: Option<Wrap> = None;
        if let Some(w) = &w
            && mm.is_empty()
        {
            let found = if rs.iter().any(wormholes) {
                hit(self.cov, "bridge.wormhole_ether");
                Some(self.wormhole_ether(tx, &rs, w, k, f, b, &n)?)
            } else if rs.iter().any(|r| {
                r.token.as_ref() == Some(w) && r.depositor.is_none() && covers(r, k, self.m)
            }) {
                hit(self.cov, "bridge.weth_paid");
                Some(self.weth_paid(tx, &rs, w, k, f, b, &n)?)
            } else {
                None
            };
            match found {
                Some(Ok((v, wr))) => {
                    mm = v;
                    wrap = Some(wr);
                }
                Some(Err(why)) => return Ok(Err(why)),
                None => {}
            }
        }
        // Step 7.
        if mm.iter().any(|r| r.fee.unstated) {
            let mut c = 0usize;
            for t in &tx.transfers {
                if t.asset.contract.as_ref() == x && &t.from == f && self.of_bridge(&t.to, &n)? {
                    c += 1;
                }
            }
            if c > 1 || mm.len() > 1 {
                hit(self.cov, "bridge.unstated_fee");
                return Ok(Err(format!(
                    "{n} recorded {} deposit(s) by this sender without stating its fee, and the sender made {c} transfer(s) of the asset into it in the transaction: which record is this transfer's is not shown",
                    mm.len()
                )));
            }
            hit(self.cov, "bridge.unstated_fee_one");
        }
        // Step 8.
        if mm.is_empty() {
            let reason = if all.is_empty() {
                hit(self.cov, "bridge.no_records");
                "the transaction has no deposit record this app reads (a bridge, a version of one or a method it does not decode, or not a deposit)".to_string()
            } else if rs.is_empty() {
                hit(self.cov, "bridge.other_bridge");
                format!(
                    "the transaction's {} deposit record(s) are not by contracts of {n}",
                    all.len()
                )
            } else if !rs
                .iter()
                .any(|r| r.token.as_ref() == x || (w.is_some() && r.token == w))
            {
                hit(self.cov, "bridge.other_asset");
                format!(
                    "{n}'s {} deposit record(s) in the transaction that this app read are all of another asset than this transfer's: a deposit of funds converted first (a swap) is not paired with the transfer",
                    rs.len()
                )
            } else {
                hit(self.cov, "bridge.none_for_transfer");
                format!(
                    "none of {n}'s {} deposit record(s) in the transaction is for this transfer (asset, amount and depositor)",
                    rs.len()
                )
            };
            return Ok(Err(reason));
        }
        // Step 9.
        if mm.iter().any(|r| !say_same(r, &mm[0])) && !self.m.ambiguous_ignored {
            hit(self.cov, "bridge.ambiguous");
            let mut rec: Vec<String> = mm.iter().map(|r| r.recipient.clone()).collect();
            rec.sort();
            rec.dedup();
            return Ok(Ok(ROutcome::Ambiguous { recipients: rec }));
        }
        // Step 10.
        let dl = self
            .bridge_label(&mm[0].contract)?
            .expect("a record of the bridge has its bridge label");
        if mm.len() > 1 {
            hit(self.cov, "bridge.identical");
        }
        if mm[0].depositor.is_none() {
            hit(self.cov, "bridge.recorded_paired");
        } else {
            hit(self.cov, "bridge.recorded");
        }
        Ok(Ok(ROutcome::Recorded {
            destination: dl.entity.clone(),
            destination_claim: label_claim(&dl)?,
            deposit: mm[0].clone(),
            identical: (mm.len() - 1) as u32,
            wrap,
        }))
    }

    /// Rule 24c: ether paid for records of WETH, for *k*.
    #[allow(clippy::too_many_arguments)]
    fn weth_paid(
        &mut self,
        tx: &AccountTx,
        rs: &[BridgeDeposit],
        w: &Address,
        k: u128,
        f: &Address,
        b: &Address,
        n: &str,
    ) -> Result<Step<(Vec<BridgeDeposit>, Wrap)>, Refusal> {
        // Step 1.
        let u: Vec<BridgeDeposit> = rs
            .iter()
            .filter(|r| r.token.as_ref() == Some(w) && covers(r, k, self.m))
            .cloned()
            .collect();
        if u.iter().any(|r| r.depositor.is_none() && r.fee.unstated) {
            hit(self.cov, "weth.no_fee");
            return Ok(Err(format!(
                "a record of {n} names neither the depositor nor the fee: which transfer paid it is not shown"
            )));
        }
        if u.iter().any(|r| r.depositor.is_some()) {
            hit(self.cov, "weth.mixed");
            return Ok(Err(format!(
                "{n} recorded deposits of this amount of the asset in the transaction that name the depositor and others that do not: which is this transfer's is not shown"
            )));
        }
        // Step 2.
        if tx.internal_unlisted {
            return Ok(Err(format!(
                "{n}'s record is of WETH and does not name the depositor, and the source lists no ether moved by contracts on {}: whether its contracts wrapped this ether is not known",
                chain_name(self.chain)
            )));
        }
        // Step 3.
        if self.of_bridge(w, n)? {
            hit(self.cov, "weth.weth_of_bridge");
            return Ok(Err(format!(
                "{n}'s record is of WETH, and the WETH contract is labelled as one of its contracts: not paired"
            )));
        }
        // Step 4.
        let e = self.bridge_into(tx, None, k, n)?;
        if !e.iter().any(|t| &t.from == f && &t.to == b) {
            hit(self.cov, "weth.not_among");
            return Ok(Err(format!(
                "{n}'s record is of WETH and does not name the depositor, and this transfer is not among the transaction's transfers of ether into it from outside it"
            )));
        }
        // Step 5.
        let mut wraps: Vec<ct_core::Transfer> = Vec::new();
        for t in &tx.transfers {
            if t.asset.contract.as_ref() == Some(w)
                && &t.from == w
                && t.amount.raw == k
                && self.of_bridge(&t.to, n)?
            {
                wraps.push(t.clone());
            }
        }
        if wraps.len() != e.len() {
            hit(self.cov, "weth.wrap_count");
            return Ok(Err(format!(
                "{n}'s record is of WETH, and its contracts were credited {} wrap(s) of this amount of ether in the transaction, which made {} transfer(s) of that amount of ether into it from outside it: ether is paired with a wrap only when there are as many of each",
                wraps.len(),
                e.len()
            )));
        }
        // Step 6.
        let credited: BTreeSet<Address> = wraps.iter().map(|t| t.to.clone()).collect();
        for c in &credited {
            if rs.iter().any(|r| &r.contract == c && r.token.is_none()) {
                hit(self.cov, "weth.also_ether");
                return Ok(Err(format!(
                    "{n}'s contract {c} was credited a wrap of this amount and also recorded a deposit of ether in the transaction: whether the ether it wrapped is this transfer's is not shown"
                )));
            }
            let cw = wraps.iter().filter(|t| &t.to == c).count();
            let p = tx
                .transfers
                .iter()
                .filter(|t| {
                    t.asset.contract.is_none() && &t.from == c && &t.to == w && t.amount.raw == k
                })
                .count();
            if p < cw {
                hit(self.cov, "weth.unpaid");
                return Ok(Err(format!(
                    "{n}'s contract {c} was credited {cw} wrap(s) of this amount and paid the WETH contract {p} transfer(s) of that amount of ether in the transaction: what it wrapped is not shown"
                )));
            }
        }
        // Step 7.
        if let Err(why) = self.passes(tx, rs, None, n)? {
            return Ok(Err(why));
        }
        // Step 8.
        let i = self.bridge_into(tx, Some(w), k, n)?;
        if i.len() != u.len() {
            hit(self.cov, "weth.count");
            return Ok(Err(format!(
                "{n} recorded {} deposit(s) of this amount of WETH in the transaction, not naming the depositor, and the transaction made {} transfer(s) of that amount of WETH into it from outside it (its wraps among them): a record that does not name the depositor is paired only when there are as many of each",
                u.len(),
                i.len()
            )));
        }
        // Step 9.
        if let Err(why) = self.passes(tx, rs, Some(w), n)? {
            return Ok(Err(why));
        }
        hit(self.cov, "weth.paired");
        let wrap = Wrap {
            weth: w.clone(),
            index: wraps[0].index,
            credited: wraps[0].to.clone(),
            others: (wraps.len() - usize::from(!self.m.weth_others_all)) as u32,
            returned: None,
            message_fee: None,
        };
        Ok(Ok((u, wrap)))
    }

    /// Rule 24d: ether into Wormhole's token bridge, for *k*.
    #[allow(clippy::too_many_arguments)]
    fn wormhole_ether(
        &mut self,
        tx: &AccountTx,
        rs: &[BridgeDeposit],
        w: &Address,
        k: u128,
        f: &Address,
        b: &Address,
        n: &str,
    ) -> Result<Step<(Vec<BridgeDeposit>, Wrap)>, Refusal> {
        const UNIT: u128 = 10_000_000_000;
        // Step 1.
        let h: Vec<BridgeDeposit> = rs.iter().filter(|r| wormholes(r)).cloned().collect();
        let t = h[0].contract.clone();
        if h.iter().any(|r| r.contract != t) {
            hit(self.cov, "wh.two_contracts");
            return Ok(Err(format!(
                "{n}'s records in the transaction were made by more than one contract: not paired"
            )));
        }
        // Step 2.
        if b != &t {
            hit(self.cov, "wh.other_contract");
            return Ok(Err(format!(
                "{n}'s records are its token bridge's ({t}), which wraps the ether paid into it; this ether went to {b}, another of its contracts: not paired"
            )));
        }
        // Step 3.
        if tx.internal_unlisted {
            return Ok(Err(format!(
                "the source lists no ether moved by contracts on {}: whether {n}'s token bridge wrapped this ether is not known",
                chain_name(self.chain)
            )));
        }
        // Step 4.
        if self.of_bridge(w, n)? {
            hit(self.cov, "wh.weth_of_bridge");
            return Ok(Err(format!(
                "{n}'s records are of WETH, and the WETH contract is labelled as one of its contracts: not paired"
            )));
        }
        // Step 5.
        let fee_of = |r: &BridgeDeposit| r.wormhole.as_ref().and_then(|m| m.message_fee);
        let core = h[0].relay.clone();
        let fee = fee_of(&h[0]);
        let (Some(core), Some(fee)) = (core, fee) else {
            hit(self.cov, "wh.fee_unknown");
            return Ok(Err(format!(
                "the message fee of {n}'s core contract at the block was not read the same before the block and after it: how much of the ether the token bridge passed on to it is not known"
            )));
        };
        if h.iter().any(|r| fee_of(r) != Some(fee)) {
            hit(self.cov, "wh.fee_unknown");
            return Ok(Err(format!(
                "the message fee of {n}'s core contract at the block was not read the same before the block and after it: how much of the ether the token bridge passed on to it is not known"
            )));
        }
        // Step 6.
        let split = |a: u128| -> Option<(u128, u128)> {
            let nn = a.checked_sub(fee)?;
            let r = nn % UNIT;
            (nn > r).then_some((r, nn - r))
        };
        // Step 7.
        let moves: Vec<&ct_core::Transfer> = tx
            .transfers
            .iter()
            .filter(|x| x.asset.contract.is_none() && x.from != x.to && (x.to == t || x.from == t))
            .collect();
        let mut expected: Vec<(Address, u128)> = Vec::new();
        let mut wrap_amounts: Vec<u128> = Vec::new();
        for m in moves.iter().filter(|m| m.to == t) {
            if self.of_bridge(&m.from, n)? {
                hit(self.cov, "wh.from_bridge");
                return Ok(Err(format!(
                    "{n}'s contract {} sent ether to its token bridge in the transaction: how the token bridge's ether was used is not shown",
                    m.from
                )));
            }
            let a = m.amount.raw;
            if a == fee && fee > 0 {
                expected.push((core.clone(), fee));
                continue;
            }
            let Some((r, wv)) = split(a) else {
                hit(self.cov, "wh.not_wrapped");
                return Ok(Err(format!(
                    "{n}'s token bridge was paid {a} wei by {} in the transaction, which it does not wrap (not more than one of Wormhole's units, 10^10 wei, beyond the core's message fee of {fee} wei): how its ether was used is not shown",
                    m.from
                )));
            };
            if r > 0 {
                expected.push((m.from.clone(), r));
            }
            expected.push((w.clone(), wv));
            if fee > 0 {
                expected.push((core.clone(), fee));
            }
            wrap_amounts.push(wv);
        }
        // Step 8.
        let mut out: Vec<(Address, u128)> = moves
            .iter()
            .filter(|m| m.from == t)
            .map(|m| (m.to.clone(), m.amount.raw))
            .collect();
        out.sort();
        expected.sort();
        if out != expected {
            hit(self.cov, "wh.moves");
            return Ok(Err(format!(
                "{n}'s token bridge's moves of ether in the transaction are not those its code makes for the ether paid into it (to each caller the part below Wormhole's units of 10^10 wei, the core's message fee of {fee} wei to the core, the rest to WETH): how its ether was used is not shown"
            )));
        }
        // Step 9.
        let mut credits: Vec<(usize, ct_core::Transfer)> = Vec::new();
        for (i, x) in tx.transfers.iter().enumerate() {
            if x.asset.contract.as_ref() == Some(w) && &x.from == w && self.of_bridge(&x.to, n)? {
                credits.push((i, x.clone()));
            }
        }
        let mut ca: Vec<u128> = credits.iter().map(|(_, x)| x.amount.raw).collect();
        ca.sort();
        let mut wa = wrap_amounts.clone();
        wa.sort();
        if ca != wa || credits.iter().any(|(_, x)| x.to != t) {
            hit(self.cov, "wh.credits");
            return Ok(Err(format!(
                "{n}'s contracts were credited {} wrap(s) by WETH in the transaction, not the {} its token bridge's code makes of the ether paid into it, of the same amounts: what it wrapped is not shown",
                credits.len(),
                wrap_amounts.len()
            )));
        }
        // Step 10.
        if !moves
            .iter()
            .any(|m| &m.from == f && m.to == t && m.amount.raw == k)
        {
            hit(self.cov, "wh.not_among");
            return Ok(Err(format!(
                "this transfer is not among the transaction's transfers of ether into {n}'s token bridge: not paired"
            )));
        }
        // Step 11.
        if fee > 0 && k == fee {
            hit(self.cov, "wh.fee_itself");
            return Ok(Err(format!(
                "this ether is the message fee of {n}'s core contract at the block ({fee} wei, read from it), which the token bridge passed on to the core, as it does with a message it publishes: not a deposit"
            )));
        }
        // Step 12.
        let (r, wv) = split(k).expect("step 7 split every payment into the token bridge");
        let wrapped = if r > 0 {
            format!("{n}'s token bridge sent {r} wei of this ether back and wrapped {wv} wei")
        } else {
            format!("{n}'s token bridge wrapped {wv} wei of this ether")
        };
        let v: Vec<BridgeDeposit> = h
            .iter()
            .filter(|x| x.token.as_ref() == Some(w) && covers(x, wv, self.m))
            .cloned()
            .collect();
        if v.is_empty() {
            hit(self.cov, "wh.no_record");
            return Ok(Err(format!(
                "{wrapped} as WETH, and none of its records in the transaction is of that amount of WETH (with its fee)"
            )));
        }
        // Step 13.
        let i = self.bridge_into(tx, Some(w), wv, n)?;
        let paired = if v.iter().any(|x| x.depositor.is_some()) {
            if v.iter().any(|x| x.depositor.is_none()) {
                hit(self.cov, "wh.mixed");
                return Ok(Err(format!(
                    "{wrapped} as WETH, and {n} recorded deposits of that amount of WETH that name the depositor and others that do not: which is this transfer's is not shown"
                )));
            }
            let mine: Vec<BridgeDeposit> = v
                .iter()
                .filter(|x| x.depositor.as_ref() == Some(f))
                .cloned()
                .collect();
            let o = i.iter().filter(|x| &x.from == f).count()
                + moves
                    .iter()
                    .filter(|m| {
                        &m.from == f
                            && m.to == t
                            && split(m.amount.raw).map(|s| s.1) == Some(wv)
                            && !(m.amount.raw == fee && fee > 0)
                    })
                    .count();
            if o != mine.len() {
                hit(self.cov, "wh.own_count");
                return Ok(Err(format!(
                    "{wrapped} as WETH, and {n} recorded {} deposit(s) of that amount of WETH naming this sender as its depositor, which paid it {o} such amount(s) of ether or WETH in the transaction: a record is paired only when there are as many of each",
                    mine.len()
                )));
            }
            mine
        } else {
            v.clone()
        };
        // Step 14.
        if i.len() != v.len() {
            hit(self.cov, "wh.count");
            return Ok(Err(format!(
                "{wrapped} as WETH, and {n} recorded {} deposit(s) of that amount of WETH in the transaction, which made {} transfer(s) of that amount of WETH into it from outside it (its wraps among them): a record is paired only when there are as many of each",
                v.len(),
                i.len()
            )));
        }
        // Step 15.
        if let Err(why) = self.passes(tx, rs, Some(w), n)? {
            return Ok(Err(why));
        }
        hit(self.cov, "wh.paired");
        let of_w: Vec<&(usize, ct_core::Transfer)> =
            credits.iter().filter(|(_, x)| x.amount.raw == wv).collect();
        let first = of_w
            .iter()
            .min_by_key(|(i, x)| (x.index, *i))
            .expect("a credit of the wrapped amount");
        let wrap = Wrap {
            weth: w.clone(),
            index: first.1.index,
            credited: t.clone(),
            others: (of_w.len() - 1) as u32,
            returned: (r > 0 && !self.m.wh_no_returned).then_some(r),
            message_fee: (fee > 0).then_some(fee),
        };
        Ok(Ok((paired, wrap)))
    }

    /// Rule 24: *W*, the chain's WETH9 for ether.
    fn weth(&self, x: Option<&Address>) -> Option<Address> {
        if x.is_some() {
            return None;
        }
        let w = match self.chain {
            Chain::Ethereum => "0xc02aaa39b223fe8d0a0e5c4f27ead9083c756cc2",
            Chain::Optimism | Chain::Base => "0x4200000000000000000000000000000000000006",
            _ => return None,
        };
        Address::parse(self.chain, w).ok()
    }

    /// Rule 24a: pairing by amount, in *Y* for *a*.
    #[allow(clippy::too_many_arguments)]
    fn pair_by_amount(
        &mut self,
        tx: &AccountTx,
        rs: &[BridgeDeposit],
        y: Option<&Address>,
        a: u128,
        f: &Address,
        b: &Address,
        n: &str,
    ) -> Result<Step<Vec<BridgeDeposit>>, Refusal> {
        let u: Vec<BridgeDeposit> = rs
            .iter()
            .filter(|r| r.token.as_ref() == y && covers(r, a, self.m))
            .cloned()
            .collect();
        if u.iter().any(|r| r.depositor.is_none() && r.fee.unstated) {
            hit(self.cov, "pair.no_fee");
            return Ok(Err(format!(
                "a record of {n} names neither the depositor nor the fee: which transfer paid it is not shown"
            )));
        }
        if u.iter().any(|r| r.depositor.is_some()) {
            hit(self.cov, "pair.mixed");
            return Ok(Err(format!(
                "{n} recorded deposits of this amount of the asset in the transaction that name the depositor and others that do not: which is this transfer's is not shown"
            )));
        }
        if y.is_none() && tx.internal_unlisted {
            hit(self.cov, "pair.unlisted");
            return Ok(Err(format!(
                "{n}'s record does not name the depositor, and the source lists no ether moved by contracts on {}: how many transfers of the amount went into it is not known",
                chain_name(self.chain)
            )));
        }
        let i = self.bridge_into(tx, y, a, n)?;
        if !i.iter().any(|t| &t.from == f && &t.to == b) {
            hit(self.cov, "pair.not_among");
            return Ok(Err(format!(
                "{n}'s record does not name the depositor, and this transfer is not among the transaction's transfers of the asset into it from outside it"
            )));
        }
        if i.len() != u.len() && !self.m.pair_count_ignored {
            hit(self.cov, "pair.count");
            return Ok(Err(format!(
                "{n} recorded {} deposit(s) of this amount of the asset in the transaction, not naming the depositor, and the transaction made {} transfer(s) of that amount into it from outside it: a record that does not name the depositor is paired with a transfer only when there are as many of each",
                u.len(),
                i.len()
            )));
        }
        if let Err(why) = self.passes(tx, rs, y, n)? {
            return Ok(Err(why));
        }
        hit(self.cov, "pair.paired");
        Ok(Ok(u))
    }

    /// Rule 24b: Wormhole's records that name their caller, in *X* for *k*.
    #[allow(clippy::too_many_arguments)]
    fn wormhole_named(
        &mut self,
        tx: &AccountTx,
        rs: &[BridgeDeposit],
        x: Option<&Address>,
        k: u128,
        f: &Address,
        b: &Address,
        n: &str,
    ) -> Result<Step<Vec<BridgeDeposit>>, Refusal> {
        let v: Vec<BridgeDeposit> = rs
            .iter()
            .filter(|r| r.token.as_ref() == x && covers(r, k, self.m))
            .cloned()
            .collect();
        if v.iter().any(|r| r.depositor.is_none()) {
            hit(self.cov, "wormhole.mixed");
            return Ok(Err(format!(
                "{n} recorded deposits of this amount of the asset in the transaction that name the depositor and others that do not: which is this transfer's is not shown"
            )));
        }
        let mine: Vec<BridgeDeposit> = v
            .iter()
            .filter(|r| r.depositor.as_ref() == Some(f))
            .cloned()
            .collect();
        let i = self.bridge_into(tx, x, k, n)?;
        if !i.iter().any(|t| &t.from == f && &t.to == b) {
            hit(self.cov, "wormhole.not_among");
            return Ok(Err(format!(
                "this transfer is not among the transaction's transfers of the asset into {n} from outside it"
            )));
        }
        let o = i.iter().filter(|t| &t.from == f).count();
        if o != mine.len() {
            hit(self.cov, "wormhole.own_count");
            return Ok(Err(format!(
                "{n} recorded {} deposit(s) of this amount of the asset naming this sender as its depositor, and the sender made {o} transfer(s) of that amount into it in the transaction: a record is paired with a transfer only when there are as many of each",
                mine.len()
            )));
        }
        if i.len() != v.len() {
            hit(self.cov, "wormhole.count");
            return Ok(Err(format!(
                "{n} recorded {} deposit(s) of this amount of the asset in the transaction, and the transaction made {} transfer(s) of that amount into it from outside it: a record is paired with a transfer only when there are as many of each",
                v.len(),
                i.len()
            )));
        }
        if let Err(why) = self.passes(tx, rs, x, n)? {
            return Ok(Err(why));
        }
        hit(self.cov, "wormhole.paired");
        Ok(Ok(mine))
    }

    /// Rule 24e: the bridge passes on asset *Y*.
    fn passes(
        &mut self,
        tx: &AccountTx,
        rs: &[BridgeDeposit],
        y: Option<&Address>,
        n: &str,
    ) -> Result<Step<()>, Refusal> {
        if self.m.passes_skipped {
            return Ok(Ok(()));
        }
        // Step 1.
        let mut moves: Vec<(usize, ct_core::Transfer)> = Vec::new();
        for (i, t) in tx.transfers.iter().enumerate() {
            if t.asset.contract.as_ref() == y
                && t.from != t.to
                && (self.of_bridge(&t.from, n)? || self.of_bridge(&t.to, n)?)
            {
                moves.push((i, t.clone()));
            }
        }
        moves.sort_by_key(|(i, t)| (t.index, *i));
        let recs: Vec<&BridgeDeposit> = rs.iter().filter(|r| r.token.as_ref() == y).collect();
        let rc: BTreeSet<Address> = recs.iter().map(|r| r.contract.clone()).collect();
        // Step 2.
        for (_, t) in &moves {
            if rc.contains(&t.from) && self.of_bridge(&t.to, n)? {
                hit(self.cov, "passes.recording_to_bridge");
                return Ok(Err(format!(
                    "{n}'s contract {}, which made a record of the asset, sent some of it to its contract {} in the transaction: what paid the records is not shown",
                    t.from, t.to
                )));
            }
        }
        // Step 3.
        for c in &rc {
            let mut took: Vec<u128> = Vec::new();
            for r in recs.iter().filter(|r| &r.contract == c) {
                match r.amount.checked_add(r.fee.stated.unwrap_or(0)) {
                    Some(v) if !r.fee.unstated => took.push(v),
                    _ => {
                        hit(self.cov, "passes.unstated");
                        return Ok(Err(format!(
                            "{n}'s contract {c} made a record of the asset that does not state what it took: what paid its records is not shown"
                        )));
                    }
                }
            }
            let mut got: Vec<u128> = moves
                .iter()
                .filter(|(_, t)| &t.to == c)
                .map(|(_, t)| t.amount.raw)
                .collect();
            let (r, p) = (took.len(), got.len());
            took.sort();
            got.sort();
            if took != got {
                hit(self.cov, "passes.received_differs");
                return Ok(Err(format!(
                    "{n}'s contract {c} made {r} record(s) of the asset and received {p} transfer(s) of it in the transaction, not one of each record's amount: what paid its records is not shown"
                )));
            }
        }
        // Step 4.
        let mut lists: BTreeMap<Address, Vec<u128>> = BTreeMap::new();
        for (_, t) in &moves {
            if !rc.contains(&t.from) && self.of_bridge(&t.from, n)? {
                let l = lists.entry(t.from.clone()).or_default();
                match l.iter().position(|v| *v == t.amount.raw) {
                    Some(p) => {
                        l.remove(p);
                    }
                    None => {
                        hit(self.cov, "passes.from_balance");
                        return Ok(Err(format!(
                            "{n}'s contract {}, which made no record of the asset, did not pass on what it received of it: it sent an amount it had not received before in the transaction (from a balance it held): what paid the records is not shown",
                            t.from
                        )));
                    }
                }
            }
            if !rc.contains(&t.to) && self.of_bridge(&t.to, n)? {
                lists.entry(t.to.clone()).or_default().push(t.amount.raw);
            }
        }
        // Step 5.
        if let Some((c, _)) = lists.iter().find(|(_, l)| !l.is_empty()) {
            hit(self.cov, "passes.kept");
            return Ok(Err(format!(
                "{n}'s contract {c}, which made no record of the asset, did not pass on all it received of it in the transaction: what paid the records is not shown"
            )));
        }
        hit(self.cov, "passes.ok");
        Ok(Ok(()))
    }

    // -- unlisted ether (rules 27 to 29) --

    /// Rule 29: a piece's text.
    fn piece_text(&self, k: usize, p: &Piece) -> String {
        let a = &self.keys[k].asset;
        let blocks = if p.a == p.b {
            format!(" in block {}", p.a)
        } else {
            format!(" in blocks {} to {}", p.a, p.b)
        };
        format!(
            "{} {} more {} this address{blocks} than its listed transfers show (its balance says so); {} does not list ether moved by contracts",
            units(p.amount, a.decimals),
            a.symbol,
            if p.inflow { "reached" } else { "left" },
            self.data.source.as_deref().unwrap_or("replay")
        )
    }

    /// Rule 27: whether a traced inflow is missing from the history.
    fn missing(hist: &[Mv], t: &Traced) -> bool {
        !hist.iter().any(|m| {
            m.kind == Kind::In
                && m.tx == t.tx
                && m.other.as_ref() == Some(&t.other)
                && m.amount == t.transfer_amount
        })
    }

    /// Rule 13 (e): the facts placing uses.
    fn placing_facts(&mut self, a: &Address) -> Result<FactRead, Refusal> {
        if let Some(f) = self.facts.get(a) {
            hit(self.cov, "unlisted.facts_from_check");
            return Ok(f.clone());
        }
        if let Some(f) = self.place_facts.get(a) {
            return Ok(f.clone());
        }
        let f = match self.data.failing.get(a.as_str()) {
            Some(msg) => FactRead::Failed(msg.clone()),
            None => FactRead::Ok(
                self.data
                    .accounts
                    .get(a.as_str())
                    .cloned()
                    .ok_or_else(|| Refusal::Missing(format!("the facts of {a} (placing)")))?,
            ),
        };
        self.place_facts.insert(a.clone(), f.clone());
        Ok(f)
    }

    /// Rule 28: a balance after a block (`None`: too many reads).
    fn balance(&mut self, a: &Address, block: u64) -> Result<Option<u128>, Refusal> {
        if let Some(v) = self.balances.get(&(a.clone(), block)) {
            return Ok(Some(*v));
        }
        let max = MAX_BALANCE_READS - u32::from(self.m.balance_budget_off_by_one);
        let reads = self.balance_reads.entry(a.clone()).or_default();
        if *reads >= max {
            return Ok(None);
        }
        *reads += 1;
        let key = format!("{a}|{block}");
        let v: u128 = self
            .data
            .balances
            .get(&key)
            .ok_or_else(|| Refusal::Missing(format!("balance {key}")))?
            .parse()
            .map_err(|_| Refusal::Missing(format!("balance {key} (not a number)")))?;
        self.balances.insert((a.clone(), block), v);
        Ok(Some(v))
    }

    /// Rules 27 and 28 at step 4b: whether the key ended.
    fn place(&mut self, k: usize) -> Result<bool, Refusal> {
        hit(self.cov, "unlisted.placing");
        let addr = self.keys[k].addr.clone();
        let hist = self.keys[k].hist.clone().expect("read");
        let active: Vec<Traced> = if self.forward {
            self.keys[k]
                .traced
                .iter()
                .filter(|t| !self.at_limit(t.hop) || self.m.unlisted_counts_hop_limit)
                .cloned()
                .collect()
        } else {
            Vec::new()
        };
        if self.forward && self.keys[k].traced.iter().any(|t| self.at_limit(t.hop)) {
            hit(self.cov, "unlisted.hop_limit_inflow");
        }
        let miss: Vec<(u64, u128)> = active
            .iter()
            .map(|t| {
                let m = Self::missing(&hist, t);
                (t.block, if m { t.transfer_amount } else { 0 })
            })
            .collect();
        if miss.iter().any(|(_, m)| *m > 0) {
            hit(self.cov, "unlisted.missing_inflow");
        }
        let missing_in = |a: u64, b: u64| -> u128 {
            miss.iter()
                .filter(|(blk, _)| *blk >= a && *blk <= b)
                .map(|(_, m)| *m)
                .fold(0u128, u128::saturating_add)
        };
        // Rule 27 step 1.
        let f = self.placing_facts(&addr)?;
        let unplaced = match &f {
            FactRead::Ok(s) => s.is_contract && !self.m.contract_placed,
            FactRead::Failed(_) => true,
        };
        if unplaced {
            hit(self.cov, "unlisted.contract");
            for p in self.keys[k].pieces.clone() {
                let explained = p.inflow && p.amount == missing_in(p.a, p.b);
                if !explained {
                    hit(self.cov, "unlisted.contract_unexplained");
                    let d = format!("{}, so when it moved is unknown", self.piece_text(k, &p));
                    self.end(
                        k,
                        Ending::Unlisted(d.clone()),
                        format!("Not followed: {d}"),
                        None,
                    );
                    return Ok(true);
                }
                hit(self.cov, "unlisted.contract_explained");
            }
            return Ok(false);
        }
        // Rule 28.
        let mut listed: Vec<(u64, i128)> = Vec::new();
        let mut markers: Vec<u64> = Vec::new();
        let with_in = !self.forward
            && (!matches!(
                self.cfg.rule,
                AllocationRule::ProRata | AllocationRule::Poison
            ) || self.m.markers_all_incoming);
        for m in &hist {
            match m.kind {
                Kind::In => {
                    listed.push((m.block, signed(m.amount)));
                    if with_in {
                        markers.push(m.block);
                    }
                }
                Kind::Out | Kind::Fee => {
                    listed.push((m.block, -signed(m.amount)));
                    markers.push(m.block);
                }
            }
        }
        if !self.m.markers_no_inflows {
            markers.extend(active.iter().map(|t| t.block));
        }
        markers.sort();
        markers.dedup();
        let mut work: VecDeque<(u64, u64, Piece)> = self.keys[k]
            .pieces
            .iter()
            .map(|p| (p.a, p.b, p.clone()))
            .collect();
        let mut kept: Vec<(Piece, bool)> = Vec::new();
        let mut fail: Option<PlaceFail> = None;
        while let Some((a, b0, pp)) = work.pop_front() {
            let b = match self.cfg.as_of_height {
                Some(h) if h < b0 => {
                    hit(self.cov, "unlisted.cut_as_of");
                    h
                }
                _ => b0,
            };
            if a > b {
                continue;
            }
            let before = if a == 0 {
                Some(0)
            } else {
                self.balance(&addr, a - 1)?
            };
            let after = match before {
                Some(_) => self.balance(&addr, b)?,
                None => None,
            };
            let (Some(before), Some(after)) = (before, after) else {
                hit(self.cov, "unlisted.too_many");
                fail = Some(PlaceFail::TooMany(pp, a, b));
                break;
            };
            let moved = listed
                .iter()
                .filter(|(blk, _)| *blk >= a && *blk <= b)
                .fold(0i128, |acc, (_, v)| s_add(acc, *v));
            let d = s_sub(s_sub(signed(after), signed(before)), moved);
            if d == 0 {
                hit(self.cov, "unlisted.run_zero");
                continue;
            }
            let p = Piece {
                a,
                b,
                inflow: d > 0,
                amount: d.unsigned_abs(),
            };
            if !p.inflow {
                hit(self.cov, "unlisted.left");
                fail = Some(PlaceFail::Left(p));
                break;
            }
            if missing_in(a, b) == p.amount && !self.m.missing_never_keeps {
                hit(self.cov, "unlisted.kept_missing");
                kept.push((p, false));
                continue;
            }
            let mk: Vec<u64> = markers
                .iter()
                .copied()
                .filter(|m| *m >= a && *m <= b)
                .collect();
            if mk.is_empty() {
                hit(self.cov, "unlisted.other");
                kept.push((p, true));
                continue;
            }
            if a == b {
                hit(self.cov, "unlisted.same_block");
                fail = Some(PlaceFail::SameBlock(p));
                break;
            }
            hit(self.cov, "unlisted.split");
            let m = if self.m.split_first_marker {
                mk[0]
            } else {
                mk[mk.len() / 2]
            };
            let p = if self.m.fail_names_listed_piece {
                pp.clone()
            } else {
                p
            };
            let mut next: Vec<(u64, u64, Piece)> = Vec::new();
            if m > a {
                next.push((a, m - 1, p.clone()));
            }
            next.push((m, m, p.clone()));
            if m < b {
                next.push((m + 1, b, p.clone()));
            }
            for x in next.into_iter().rev() {
                work.push_front(x);
            }
        }
        if let Some(f) = fail {
            let d = match f {
                PlaceFail::SameBlock(p) => format!(
                    "{}, in a block where the address also moved ether or traced funds reached it: their order within the block is unknown",
                    self.piece_text(k, &p)
                ),
                PlaceFail::Left(p) => {
                    format!("{}, so when it moved is unknown", self.piece_text(k, &p))
                }
                PlaceFail::TooMany(p, a, b) => {
                    let run = if a == b {
                        format!("block {a}")
                    } else {
                        format!("blocks {a} to {b}")
                    };
                    format!(
                        "{}, and placing it in {run} would take more than 200 balance reads",
                        self.piece_text(k, &p)
                    )
                }
            };
            self.end(
                k,
                Ending::Unlisted(d.clone()),
                format!("Not followed: {d}"),
                None,
            );
            return Ok(true);
        }
        let other: Vec<Piece> = kept
            .iter()
            .filter(|(_, o)| *o)
            .map(|(p, _)| p.clone())
            .collect();
        if self.balance_reads.get(&addr) == Some(&MAX_BALANCE_READS) {
            hit(self.cov, "unlisted.reads_at_max");
        }
        if !other.is_empty() && self.placed.insert(addr) {
            hit(self.cov, "unlisted.placed");
        }
        self.keys[k].pieces = kept.into_iter().map(|(p, _)| p).collect();
        self.keys[k].other = other;
        Ok(false)
    }

    /// Rule 22: a label added to the labels seen (the first at an address only).
    fn see(&mut self, l: &Label) -> Result<(), Refusal> {
        if self.seen.iter().any(|x| x.address == l.address) && !self.m.seen_twice {
            hit(self.cov, "label.seen_again");
            return Ok(());
        }
        self.seen.push(RSeen {
            address: l.address.clone(),
            entity: l.entity.clone(),
            category: l.category,
            claim: label_claim(l)?,
        });
        Ok(())
    }

    /// Rule 20 step 2: a key ended at a label that stops.
    fn end_at_label(&mut self, k: usize, l: &Label) -> Result<(), Refusal> {
        let own = Own {
            claim: label_claim(l)?,
            category: l.category,
            evidence: None,
        };
        self.end(k, Ending::Own(own), label_title(l), None);
        Ok(())
    }

    /// Rule 20 at a key's first step: whether it ended at its label.
    fn first_label(&mut self, k: usize) -> Result<bool, Refusal> {
        let addr = self.keys[k].addr.clone();
        let Some(l) = self.label(&addr)? else {
            return Ok(false);
        };
        hit(self.cov, "label.found");
        if l.entity.is_empty() {
            hit(self.cov, "label.no_entity");
        }
        if l.claim.confidence() < self.cfg.stop_confidence {
            hit(self.cov, "label.below_stop");
        }
        if sanctioned_person(&l, Mutations::default()) {
            hit(self.cov, "label.sanctioned_person");
        }
        let exempt = self.forward && addr == self.seed_addr && !self.m.label_seed_not_exempt;
        if self.stops(&l) && !exempt {
            hit(self.cov, "label.stop");
            self.see(&l)?;
            if !self.forward && matches!(l.category, EntityCategory::Dex | EntityCategory::Defi) {
                // Rule 13 (d) and rule 17: a swap key when its facts say a plain contract.
                hit(self.cov, "label.backward_dex");
                if let Some(FactRead::Ok(s)) = self.facts(&addr)?
                    && self.plain_contract(&s)?
                {
                    hit(self.cov, "label.backward_swap_key");
                    self.keys[k].swap_key = true;
                    self.swap_back(k)?;
                }
            }
            self.end_at_label(k, &l)?;
            return Ok(true);
        }
        if self.stops(&l) {
            hit(self.cov, "label.start");
            self.keys[k].start_label = Some(l.clone());
        }
        if self.through(&l) {
            hit(self.cov, "label.followed_through");
            self.keys[k].followed = true;
        }
        self.see(&l)?;
        Ok(false)
    }

    /// Rule 16: whether the followed outgoing transfer `mv` of key `k` is a swap, and if so
    /// its flows and the traced inflows it makes.
    fn swap_forward(
        &mut self,
        k: usize,
        mv: &Mv,
        facts: Option<FactRead>,
        sw: Swap,
        label: Option<String>,
    ) -> Result<bool, Refusal> {
        let Some(FactRead::Ok(f)) = facts else {
            return Ok(false);
        };
        if !self.plain_contract(&f)? {
            return Ok(false);
        }
        let tx = self.lookup(&mv.tx)?;
        let key_asset = self.keys[k].asset.clone();
        let addr = self.keys[k].addr.clone();
        let c = mv.other.clone().expect("a recipient");
        let received: Vec<ct_core::Transfer> = tx
            .transfers
            .iter()
            .filter(|x| {
                x.to == addr
                    && x.amount.raw > 0
                    && (self.m.swap_any_asset || x.asset.contract != key_asset.contract)
            })
            .cloned()
            .collect();
        if received.is_empty() {
            hit(self.cov, "swap.no_return");
            return Ok(false);
        }
        hit(self.cov, "swap.forward");
        if received.len() > 1 {
            hit(self.cov, "swap.two_outputs");
        }
        if received.iter().any(|r| r.from != c) {
            hit(self.cov, "swap.other_sender");
        }
        if sw.raised {
            hit(self.cov, "swap.raised");
        }
        if addr == self.seed_addr {
            hit(self.cov, "swap.seed_address");
        }
        // Step 1: sent.
        let sent_lookup = sat_sum(
            &tx.transfers
                .iter()
                .filter(|x| x.from == addr && x.asset.contract == key_asset.contract)
                .map(|x| x.amount.raw)
                .collect::<Vec<_>>(),
        )
        .0;
        if sent_lookup > mv.amount {
            hit(self.cov, "swap.sent_lookup");
        }
        let sent = if self.m.swap_sent_own {
            mv.amount
        } else {
            sent_lookup.max(mv.amount)
        };
        // Step 2: counted once per transaction, address and contract.
        if !self.swaps.insert((mv.tx.clone(), addr.clone(), c.clone())) {
            hit(self.cov, "swap.counted_once");
            if self.m.swap_counted_per_pass {
                self.extra_swaps += 1;
            }
        }
        // Step 3: via and the marker.
        let name = f.contract_name.clone();
        if name.as_deref() == Some("WETH9") {
            hit(
                self.cov,
                if key_asset.contract.is_none() {
                    "swap.wrap"
                } else {
                    "swap.unwrap"
                },
            );
        }
        // Rule 21: the label's title first (any category, any confidence).
        if label.is_some() {
            hit(self.cov, "swap.label_named");
        }
        let shown = label.or(name);
        let via = shown.clone().unwrap_or_else(|| format!("contract {c}"));
        let marker = Some((c.clone(), shown));
        // Step 4: the mixing point.
        let m = if self.m.swap_no_own_mixing {
            sw.mixed.clone()
        } else {
            sw.mixed.clone().or_else(|| Some(mv.tx.clone()))
        };
        // Step 5: the payment flow.
        self.flow_ids.push((mv.index, false));
        self.flows.push(RFlow {
            tx_hash: mv.tx.clone(),
            hop: sw.hop,
            time: Some(mv.time),
            from: addr.clone(),
            to: c.clone(),
            asset: key_asset.clone(),
            amount: sw.da,
            transfer_amount: mv.amount,
            seed_equivalent: sw.de,
            certain: sw.dc,
            role: "payment".into(),
            mixed_in: m.clone(),
            swap: marker.clone(),
            note: Note::Is(Some(format!("swapped via {via}"))),
        });
        // Step 6: the seed equivalent shared with equal weights.
        let w: Vec<u128> = if self.m.swap_shares_by_amount {
            received.iter().map(|r| r.amount.raw).collect()
        } else {
            vec![1; received.len()]
        };
        let shares = apportion(sw.de, &w, self.m);
        // Step 7: each received transfer.
        let block = tx.block.as_ref().expect("in a block");
        for (r, share) in received.iter().zip(shares) {
            let amount = if sent == 0 {
                0
            } else {
                mul_div(r.amount.raw, sw.da, sent)
            };
            self.flow_ids.push((r.index, true));
            self.flows.push(RFlow {
                tx_hash: mv.tx.clone(),
                hop: sw.hop,
                time: Some(mv.time),
                from: r.from.clone(),
                to: addr.clone(),
                asset: r.asset.clone(),
                amount,
                transfer_amount: r.amount.raw,
                seed_equivalent: share,
                certain: 0,
                role: "swap".into(),
                mixed_in: m.clone(),
                swap: marker.clone(),
                note: Note::Is(Some(format!(
                    "{} funds swapped for {} via {via}: the traced share of what was sent, applied to what came back",
                    key_asset.symbol, r.asset.symbol
                ))),
            });
            let before = self.keys.len();
            let item = Traced {
                block: block.height,
                tx_index: tx.tx_index,
                index: r.index,
                tx: tx.hash.clone(),
                other: r.from.clone(),
                time: r.time,
                amount,
                equiv: share,
                certain: 0,
                hop: sw.hop,
                path: sw.path.clone(),
                mixed: m.clone(),
                transfer_amount: r.amount.raw,
                by_lookup: true,
                back_a: 0,
                back_e: 0,
                back_c: 0,
            };
            self.reach(&addr, &r.asset, item);
            if self.keys.len() == before {
                hit(self.cov, "swap.key_reached_again");
            }
        }
        Ok(true)
    }

    /// Rule 17: a swap key's swap test, on its traced outflows in target order.
    fn swap_back(&mut self, k: usize) -> Result<(), Refusal> {
        let key_asset = self.keys[k].asset.clone();
        let addr = self.keys[k].addr.clone();
        for ti in 0..self.keys[k].traced.len() {
            let t = self.keys[k].traced[ti].clone();
            // Step 1.
            if t.amount <= t.back_a && t.equiv <= t.back_e {
                continue;
            }
            // Step 2: the given transfers.
            let tx = self.lookup(&t.tx)?;
            let r = t.other.clone();
            let given: Vec<ct_core::Transfer> = tx
                .transfers
                .iter()
                .filter(|x| {
                    x.from == r
                        && x.amount.raw > 0
                        && (self.m.swap_any_asset || x.asset.contract != key_asset.contract)
                })
                .cloned()
                .collect();
            if given.is_empty() {
                hit(self.cov, "swap.backward_not_swap");
                continue;
            }
            hit(self.cov, "swap.backward");
            if given.len() > 1 {
                hit(self.cov, "swap.backward_two_given");
            }
            if t.back_a > 0 || t.back_e > 0 {
                hit(self.cov, "swap.backward_raised");
            }
            if self.at_limit(t.hop) {
                hit(self.cov, "swap.backward_at_hop_limit");
            }
            // Step 3.
            if !self.swaps.insert((t.tx.clone(), r.clone(), addr.clone())) {
                hit(self.cov, "swap.counted_once");
                if self.m.swap_counted_per_pass {
                    self.extra_swaps += 1;
                }
            }
            let a = t.amount.saturating_sub(t.back_a);
            let e = t.equiv.saturating_sub(t.back_e);
            {
                let x = &mut self.keys[k].traced[ti];
                x.back_a = x.amount;
                x.back_e = x.equiv;
            }
            let received = sat_sum(
                &tx.transfers
                    .iter()
                    .filter(|x| x.to == r && x.asset.contract == key_asset.contract)
                    .map(|x| x.amount.raw)
                    .collect::<Vec<_>>(),
            )
            .0
            .max(a);
            let w: Vec<u128> = if self.m.swap_shares_by_amount {
                given.iter().map(|g| g.amount.raw).collect()
            } else {
                vec![1; given.len()]
            };
            let shares = apportion(e, &w, self.m);
            let mixed = if self.m.swap_no_own_mixing {
                t.mixed.clone()
            } else {
                t.mixed.clone().or_else(|| Some(t.tx.clone()))
            };
            let hop = if self.m.swap_backward_hop_plus_one {
                t.hop + 1
            } else {
                t.hop
            };
            let block = tx.block.as_ref().expect("in a block");
            // Step 4.
            for (g, share) in given.iter().zip(shares) {
                if self.at_limit(t.hop) || self.is_small(share) {
                    hit(self.cov, "swap.backward_no_tests");
                }
                let amount = if received == 0 {
                    0
                } else {
                    mul_div(g.amount.raw, a, received)
                };
                let marker = Some((g.to.clone(), self.read_name(&g.to)?));
                self.flow_ids.push((0, false));
                self.flows.push(RFlow {
                    tx_hash: t.tx.clone(),
                    hop,
                    time: Some(g.time),
                    from: r.clone(),
                    to: g.to.clone(),
                    asset: g.asset.clone(),
                    amount,
                    transfer_amount: g.amount.raw,
                    seed_equivalent: share,
                    certain: 0,
                    role: "swap".into(),
                    mixed_in: mixed.clone(),
                    swap: marker,
                    note: Note::Is(Some(format!(
                        "{} came out of a swap: traced back through the {} given for it",
                        key_asset.symbol, g.asset.symbol
                    ))),
                });
                let item = Traced {
                    block: block.height,
                    tx_index: tx.tx_index,
                    index: g.index,
                    tx: tx.hash.clone(),
                    other: g.to.clone(),
                    time: g.time,
                    amount,
                    equiv: share,
                    certain: 0,
                    hop: t.hop,
                    path: t.path.clone(),
                    mixed: mixed.clone(),
                    transfer_amount: g.amount.raw,
                    by_lookup: true,
                    back_a: 0,
                    back_e: 0,
                    back_c: 0,
                };
                self.reach(&r, &g.asset, item);
            }
        }
        Ok(())
    }

    /// Coverage: the key's asset is named otherwise than its history names it (Terms, "same
    /// asset": symbol and decimals are not compared).
    fn renamed_coverage(&mut self, k: usize, hist: &[Mv]) {
        let a = &self.keys[k].asset;
        if hist.iter().any(|m| {
            m.kind != Kind::Fee && (m.asset.symbol != a.symbol || m.asset.decimals != a.decimals)
        }) {
            hit(self.cov, "asset.renamed");
        }
    }

    // -- forward (rules 5 to 8) --

    fn forward_replay(&mut self, k: usize) -> Result<(), Refusal> {
        let chain = self.chain;
        let hist = self.keys[k].hist.clone().expect("read");
        self.renamed_coverage(k, &hist);
        let active: Vec<usize> = (0..self.keys[k].traced.len())
            .filter(|&i| !self.at_limit(self.keys[k].traced[i].hop))
            .collect();
        let tr: Vec<Traced> = active
            .iter()
            .map(|&i| self.keys[k].traced[i].clone())
            .collect();
        // Rule 5: matching.
        let mut mv_match: Vec<Option<usize>> = vec![None; hist.len()];
        let mut in_match: Vec<Option<usize>> = vec![None; tr.len()];
        for (ai, t) in tr.iter().enumerate() {
            if let Some(m) = (0..hist.len()).find(|&m| {
                let mv = &hist[m];
                mv.kind == Kind::In
                    && mv_match[m].is_none()
                    && mv.tx == t.tx
                    && mv.block == t.block
                    && mv.index == t.index
                    && mv.other.as_ref() == Some(&t.other)
            }) {
                mv_match[m] = Some(ai);
                in_match[ai] = Some(m);
            }
        }
        for (ai, t) in tr.iter().enumerate() {
            if in_match[ai].is_some() {
                continue;
            }
            let candidate = |m: usize| {
                let mv = &hist[m];
                mv.kind == Kind::In
                    && mv_match[m].is_none()
                    && mv.tx == t.tx
                    && mv.other.as_ref() == Some(&t.other)
            };
            let ignore_amount = self.m.match_ignores_amount;
            let found = (0..hist.len())
                .find(|&m| candidate(m) && (ignore_amount || hist[m].amount >= t.amount));
            if found != (0..hist.len()).find(|&m| candidate(m)) {
                // "Of at least the traced inflow's amount" decided the match.
                hit(self.cov, "match.amount_decides");
            }
            if let Some(m) = found {
                mv_match[m] = Some(ai);
                in_match[ai] = Some(m);
                hit(self.cov, "match.second_pass");
                if t.by_lookup {
                    hit(self.cov, "seed.renumbered");
                }
            }
        }
        // The slots: each history movement (a matched inflow: its traced part, then the rest).
        struct Slot {
            ev: Ev,
            mv: Option<usize>,
            traced: Option<usize>,
            order: Order,
        }
        let mut slots: Vec<Slot> = Vec::new();
        for (mi, mv) in hist.iter().enumerate() {
            let order = mv_order(chain, mv);
            match mv.kind {
                Kind::In => {
                    if let Some(ai) = mv_match[mi] {
                        let part = tr[ai].amount.min(mv.amount);
                        slots.push(Slot {
                            ev: Ev::In(Some(ai), part),
                            mv: Some(mi),
                            traced: Some(ai),
                            order: order.clone(),
                        });
                        if mv.amount > part {
                            slots.push(Slot {
                                ev: Ev::In(None, mv.amount - part),
                                mv: Some(mi),
                                traced: None,
                                order,
                            });
                        }
                    } else {
                        slots.push(Slot {
                            ev: Ev::In(None, mv.amount),
                            mv: Some(mi),
                            traced: None,
                            order,
                        });
                    }
                }
                Kind::Out | Kind::Fee => slots.push(Slot {
                    ev: Ev::Out(mv.amount),
                    mv: Some(mi),
                    traced: None,
                    order,
                }),
            }
        }
        // Unmatched traced inflows: at their own position, after what orders the same.
        for (ai, t) in tr.iter().enumerate() {
            if in_match[ai].is_some() {
                continue;
            }
            hit(self.cov, "match.unmatched_added");
            let order = order_of(chain, Kind::In, t.block, t.tx_index, t.index + 1, &t.tx);
            let pos = slots
                .iter()
                .rposition(|s| s.order <= order)
                .map_or(0, |p| p + 1);
            // Rule 5: at a key whose history lists unlisted ether, the rest of a missing
            // transfer arrived unlisted with it, right after it.
            let rest = t.transfer_amount.saturating_sub(t.amount);
            if self.keys[k].listed_pieces
                && rest > 0
                && Self::missing(&hist, t)
                && !self.m.no_missing_rest
            {
                hit(self.cov, "unlisted.missing_rest");
                slots.insert(
                    pos,
                    Slot {
                        ev: Ev::In(None, rest),
                        mv: None,
                        traced: None,
                        order: order.clone(),
                    },
                );
            }
            slots.insert(
                pos,
                Slot {
                    ev: Ev::In(Some(ai), t.amount),
                    mv: None,
                    traced: Some(ai),
                    order,
                },
            );
        }
        // Route order (Terms): a traced part goes right after the last movement of an
        // earlier transaction of its route, where that is later.
        let mut anchor: Vec<Option<usize>> = vec![None; slots.len()];
        for (si, s) in slots.iter().enumerate() {
            let Some(ai) = s.traced else { continue };
            let t = &tr[ai];
            let on_path: BTreeSet<&String> = t.path.iter().filter(|p| **p != t.tx).collect();
            if on_path.is_empty() {
                continue;
            }
            let last = (0..slots.len())
                .rev()
                .find(|&j| slots[j].mv.is_some_and(|mi| on_path.contains(&hist[mi].tx)));
            if let Some(j) = last
                && j > si
            {
                anchor[si] = slots[j].mv;
            }
        }
        let mut order: Vec<usize> = Vec::with_capacity(slots.len());
        for si in 0..slots.len() {
            if anchor[si].is_none() {
                order.push(si);
            }
            if let Some(mi) = slots[si].mv {
                let last_of_mv = slots[si + 1..].iter().all(|s| s.mv != Some(mi));
                if last_of_mv {
                    for (sj, a) in anchor.iter().enumerate() {
                        if *a == Some(mi) {
                            order.push(sj);
                        }
                    }
                }
            }
        }
        if anchor.iter().any(Option::is_some) {
            hit(self.cov, "route.order_forward");
        }
        // Rule 29: each other piece after every movement of its last block.
        let other = self.keys[k].other.clone();
        if !other.is_empty() {
            hit(self.cov, "unlisted.forward_other");
        }
        for p in &other {
            let eff = |si: usize| -> u64 {
                match (anchor.get(si).copied().flatten(), slots[si].mv) {
                    (Some(mi), _) | (None, Some(mi)) => hist[mi].block,
                    _ => slots[si].order.0,
                }
            };
            let pos = order
                .iter()
                .rposition(|&si| eff(si) <= p.b)
                .map_or(0, |x| x + 1);
            slots.push(Slot {
                ev: Ev::In(None, p.amount),
                mv: None,
                traced: None,
                order: (p.b, u32::MAX, u32::MAX, String::new(), u32::MAX),
            });
            order.insert(pos, slots.len() - 1);
        }
        let evs: Vec<Ev> = order.iter().map(|&si| slots[si].ev).collect();
        let ev_mv: Vec<Option<usize>> = order.iter().map(|&si| slots[si].mv).collect();
        let sure: Vec<u128> = order
            .iter()
            .map(|&si| match slots[si].ev {
                Ev::In(Some(ai), a) => tr[ai].certain.min(a),
                _ => 0,
            })
            .collect();
        let n = tr.len();
        let al = allocate(self.cfg.rule, &evs, n, self.m);
        if al.poison_tie {
            hit(self.cov, "poison.equal_holdings");
        }
        let (bounds, end_bound) = lower_bound(&evs, &sure, self.m);
        if al.credited {
            hit(self.cov, "credit.forward");
            self.shortfalls += 1;
        }
        // Rule 7: each traced inflow's equivalent over its parts, then what it holds.
        let mut eq_at: Vec<Vec<u128>> = vec![vec![0; n]; evs.len()];
        let mut eq_end: Vec<u128> = vec![0; n];
        for ai in 0..n {
            let mut idx: Vec<usize> = Vec::new();
            let mut w: Vec<u128> = Vec::new();
            for (ei, p) in al.parts.iter().enumerate() {
                if matches!(evs[ei], Ev::Out(_)) && p[ai] > 0 {
                    idx.push(ei);
                    w.push(p[ai]);
                }
            }
            w.push(al.end[ai]);
            let e = apportion(tr[ai].equiv, &w, self.m);
            for (j, &ei) in idx.iter().enumerate() {
                eq_at[ei][ai] = e[j];
            }
            eq_end[ai] = e[idx.len()];
        }
        let addr = self.keys[k].addr.clone();
        let mut now_e: BTreeMap<OutKey, u128> = BTreeMap::new();
        for ei in 0..evs.len() {
            let Ev::Out(_) = evs[ei] else { continue };
            let a: u128 = al.parts[ei]
                .iter()
                .copied()
                .fold(0u128, u128::saturating_add);
            if a == 0 {
                continue;
            }
            let mv = hist[ev_mv[ei].expect("an outflow is a movement")].clone();
            let e: u128 = eq_at[ei].iter().copied().fold(0u128, u128::saturating_add);
            let okey: OutKey = (
                mv.block,
                mv.tx_index,
                mv.place,
                mv.tx.clone(),
                mv.other.clone(),
            );
            now_e.insert(okey.clone(), e);
            let ri = match self.keys[k].recs.iter().position(|r| r.0 == okey) {
                Some(i) => i,
                None => {
                    self.keys[k].recs.push((okey, Rec::default()));
                    self.keys[k].recs.len() - 1
                }
            };
            let rec = self.keys[k].recs[ri].1.clone();
            let raised = rec.sa > 0 || rec.se > 0;
            let da = a.saturating_sub(rec.sa);
            let de = e.saturating_sub(rec.se);
            if da == 0 && de == 0 {
                continue;
            }
            if rec.sa > 0 || rec.se > 0 {
                hit(self.cov, "increase.later_step");
            }
            let sure_part = a.min(bounds[ei]);
            let dc = sure_part.saturating_sub(rec.sc).min(da);
            {
                let r = &mut self.keys[k].recs[ri].1;
                r.sa = r.sa.max(a);
                r.se = r.se.max(e);
                r.sc = r.sc.saturating_add(dc);
            }
            // The inflow with the largest part (of equal ones the latest in key order).
            let top = *al.parts[ei].iter().max().unwrap();
            let tied: Vec<usize> = (0..n).filter(|&x| al.parts[ei][x] == top).collect();
            let (first, latest) = (tied[0], *tied.last().unwrap());
            if tr[first].hop != tr[latest].hop || tr[first].path != tr[latest].path {
                hit(self.cov, "route.equal_largest");
            }
            let big = if self.m.route_first_of_equal {
                first
            } else {
                latest
            };
            let hop = tr[big].hop + 1;
            let mut path = tr[big].path.clone();
            if path.last() != Some(&mv.tx) {
                path.push(mv.tx.clone());
            }
            // §6 payment mixing point.
            let mixed = (0..n)
                .filter(|&ai| al.parts[ei][ai] > 0)
                .find_map(|ai| tr[ai].mixed.clone())
                .or_else(|| (al.mixed[ei] || sure_part < a).then(|| mv.tx.clone()));
            if mixed.is_some() && dc == da && da > 0 {
                hit(self.cov, "dust.fact_flow");
            }
            if dc < da {
                hit(self.cov, "bound.uncovered");
            }
            match mv.kind {
                Kind::Fee => {
                    hit(self.cov, "fees.traced");
                    self.fees = self.fees.saturating_add(de);
                }
                _ => {
                    let to = mv.other.clone().expect("a recipient");
                    let key_asset = self.keys[k].asset.clone();
                    if self.is_small(de) {
                        hit(self.cov, "min.small_forward");
                        // Coverage only (nothing is read): a payment to a contract.
                        if self.cfg.check_addresses
                            && self
                                .data
                                .accounts
                                .get(to.as_str())
                                .is_some_and(|s| s.is_contract)
                        {
                            hit(self.cov, "swap.small_not_tested");
                        }
                        self.below = self.below.saturating_add(de);
                        self.small.push(RSmall {
                            tx_hash: mv.tx.clone(),
                            from: addr.clone(),
                            to,
                            asset: key_asset,
                            amount: da,
                            seed_equivalent: de,
                            hop,
                            mixed_in: mixed,
                        });
                    } else {
                        if de == self.min {
                            hit(self.cov, "min.equal");
                        }
                        // Rule 21: a recipient whose label stops, not as a DEX or DeFi
                        // protocol, is not tested; else rule 13 (c), its facts, and rule 16.
                        let lab = self.label(&to)?;
                        let skip = lab.as_ref().is_some_and(|l| {
                            self.stops(l)
                                && !matches!(l.category, EntityCategory::Dex | EntityCategory::Defi)
                        }) && !self.m.label_swap_any;
                        let f = if skip {
                            hit(self.cov, "label.swap_not_tested");
                            None
                        } else {
                            self.facts(&to)?
                        };
                        let swap = Swap {
                            da,
                            de,
                            dc,
                            hop,
                            path: path.clone(),
                            mixed: mixed.clone(),
                            raised,
                        };
                        if self.swap_forward(k, &mv, f, swap, lab.as_ref().map(label_title))? {
                            continue;
                        }
                        self.flow_ids.push((mv.index, false));
                        self.flows.push(RFlow {
                            tx_hash: mv.tx.clone(),
                            hop,
                            time: Some(mv.time),
                            from: addr.clone(),
                            to: to.clone(),
                            asset: key_asset,
                            amount: da,
                            transfer_amount: mv.amount,
                            seed_equivalent: de,
                            certain: dc,
                            role: "payment".into(),
                            mixed_in: mixed.clone(),
                            swap: None,
                            note: Note::Is(None),
                        });
                        let item = Traced {
                            block: mv.block,
                            tx_index: mv.tx_index,
                            index: mv.index,
                            tx: mv.tx.clone(),
                            other: addr.clone(),
                            time: mv.time,
                            amount: da,
                            equiv: de,
                            certain: dc,
                            hop,
                            path,
                            mixed,
                            transfer_amount: mv.amount,
                            by_lookup: false,
                            back_a: 0,
                            back_e: 0,
                            back_c: 0,
                        };
                        {
                            // Terms "key": the asset of the key that paid it (8a8fb9a).
                            let ka = self.keys[k].asset.clone();
                            self.reach(&to, &ka, item);
                        }
                    }
                }
            }
        }
        // Rule 7: the key's part of over_allocated.
        let over: u128 = self.keys[k]
            .recs
            .iter()
            .filter(|(_, r)| r.sa > 0 || r.se > 0)
            .map(|(ok, r)| r.se.saturating_sub(*now_e.get(ok).unwrap_or(&0)))
            .fold(0u128, u128::saturating_add);
        if over > 0 {
            hit(self.cov, "over_allocated");
        }
        self.keys[k].over = over;
        // Rule 8: funds at rest.
        let held_a: u128 = al.end.iter().copied().fold(0u128, u128::saturating_add);
        let held_e: u128 = eq_end.iter().copied().fold(0u128, u128::saturating_add);
        let held_c = end_bound.min(held_a);
        let any_mixed = al.end_mixed
            || evs
                .iter()
                .enumerate()
                .any(|(ei, ev)| matches!(ev, Ev::Out(_)) && al.mixed[ei]);
        // The held inflow with the fewest hops (of equal ones the first), else the first.
        let held_route = (0..n)
            .filter(|&ai| al.end[ai] > 0)
            .min_by(|&x, &y| tr[x].hop.cmp(&tr[y].hop).then(x.cmp(&y)));
        let route_of = held_route.or(if n > 0 { Some(0) } else { None });
        let mix_from = if self.m.rest_mixing_first {
            if n > 0 { Some(0) } else { None }
        } else {
            route_of
        };
        let held_mixing = (0..n)
            .filter(|&ai| al.end[ai] > 0)
            .find_map(|ai| tr[ai].mixed.clone());
        let own_mixing = (held_mixing.is_none() && (any_mixed || held_c < held_a))
            .then(|| mix_from.map(|ai| tr[ai].tx.clone()))
            .flatten();
        let mixing = held_mixing.or(own_mixing.clone());
        let takes_mixing = match self.keys[k].rest {
            None => held_a > 0 || held_e > 0,
            Some(id) => self.leads[id].mixed.is_none(),
        };
        if takes_mixing && own_mixing.is_some() {
            if route_of.is_some_and(|ai| tr[ai].tx != tr[0].tx) {
                // The fewest hops, not the first inflow, named the mixing point.
                hit(self.cov, "rest.mixing_fewest_hops");
            }
            if held_route.is_none() {
                hit(self.cov, "rest.none_held");
            }
        }
        match self.keys[k].rest {
            None => {
                if held_a > 0 || held_e > 0 {
                    if held_route.is_none() {
                        hit(self.cov, "rest.none_held");
                    }
                    let r = &tr[route_of.expect("an inflow")];
                    let title = match self.cfg.as_of_height {
                        Some(h) => format!("Funds at rest (still held as of block {h})"),
                        None => "Funds at rest (still held)".to_string(),
                    };
                    let id = self.new_lead(LeadState {
                        class: Class::Rest,
                        kind: LeadKind::AtRest,
                        title,
                        address: addr.clone(),
                        via: Some(r.other.clone()),
                        tx: Some(r.tx.clone()),
                        time: Some(r.time),
                        hops: r.hop,
                        path: r.path.clone(),
                        amount: held_a,
                        equiv: held_e,
                        certain: held_c,
                        mixed: mixing,
                        credit_evidence: None,
                        asset: self.keys[k].asset.clone(),
                        own: None,
                    });
                    self.keys[k].rest = Some(id);
                }
            }
            Some(id) => {
                // Rule 8: later steps keep its route, even when the inflow it came from holds
                // nothing now (that inflow's funds stay in what every replay here pools).
                let made_now = route_of.map(|ai| &tr[ai]);
                if (held_a > 0 || held_e > 0)
                    && let Some(r) = made_now
                    && !same_route(&self.leads[id], r)
                {
                    hit(self.cov, "rest.route_kept");
                }
                let recompute = self.m.rest_route_recomputed;
                let l = &mut self.leads[id];
                if recompute && let Some(r) = made_now {
                    take_route(l, r);
                }
                l.amount = held_a;
                l.equiv = held_e;
                l.certain = held_c;
                if l.mixed.is_none() {
                    l.mixed = mixing;
                }
            }
        }
        self.update_hop_lead(k);
        Ok(())
    }

    /// Rule 6: the key's hop-limit lead holds exactly its traced inflows at the limit; when it
    /// is made and at every update its route is that of the one with the fewest hops among
    /// them (of equal ones the first in key order), so that it never names a transfer whose
    /// funds were followed; holding none, it keeps the route it had. Its mixing point is the
    /// first one's that has one, kept once it has one (§6).
    fn update_hop_lead(&mut self, k: usize) {
        let at: Vec<usize> = (0..self.keys[k].traced.len())
            .filter(|&i| self.at_limit(self.keys[k].traced[i].hop))
            .collect();
        let tr = &self.keys[k].traced;
        let a: u128 = at
            .iter()
            .map(|&i| tr[i].amount)
            .fold(0u128, u128::saturating_add);
        let e: u128 = at
            .iter()
            .map(|&i| tr[i].equiv)
            .fold(0u128, u128::saturating_add);
        let c: u128 = at
            .iter()
            .map(|&i| tr[i].certain)
            .fold(0u128, u128::saturating_add);
        let mixing = at.iter().find_map(|&i| tr[i].mixed.clone());
        let fewest = at
            .iter()
            .copied()
            .min_by(|&x, &y| tr[x].hop.cmp(&tr[y].hop).then(x.cmp(&y)))
            .map(|r| tr[r].clone());
        match self.keys[k].hop_lead {
            Some(id) => {
                if a == 0 && e == 0 && self.leads[id].equiv > 0 {
                    hit(self.cov, "hop.lead_dropped");
                }
                if let Some(r) = &fewest
                    && !same_route(&self.leads[id], r)
                {
                    // The route it had is no longer that of its fewest-hops inflow: it takes
                    // the route of one it still holds (D3).
                    hit(self.cov, "hop.lead_route_retaken");
                }
                let retake = !self.m.hop_route_kept;
                let l = &mut self.leads[id];
                if retake && let Some(r) = &fewest {
                    take_route(l, r);
                }
                l.amount = a;
                l.equiv = e;
                l.certain = c;
                if l.mixed.is_none() {
                    l.mixed = mixing;
                }
            }
            None => {
                if at.is_empty() {
                    return;
                }
                hit(self.cov, "hop.forward_lead");
                let r = fewest.expect("an inflow at the limit");
                let addr = self.keys[k].addr.clone();
                let id = self.new_lead(LeadState {
                    class: Class::NotFollowed,
                    kind: LeadKind::Unexplored {
                        stop: StopReason::HopLimit,
                    },
                    title: "Not followed: hop limit reached".into(),
                    address: addr,
                    via: Some(r.other.clone()),
                    tx: Some(r.tx.clone()),
                    time: Some(r.time),
                    hops: r.hop,
                    path: r.path.clone(),
                    amount: a,
                    equiv: e,
                    certain: c,
                    mixed: mixing,
                    credit_evidence: None,
                    asset: self.keys[k].asset.clone(),
                    own: None,
                });
                self.keys[k].hop_lead = Some(id);
            }
        }
    }

    // -- backward (rule 10) --

    fn backward_replay(&mut self, k: usize) -> Result<(), Refusal> {
        let chain = self.chain;
        let hist = self.keys[k].hist.clone().expect("read");
        self.renamed_coverage(k, &hist);
        // Sources: every incoming transfer, numbered in history order, then the other
        // pieces of unlisted ether in order of their last block (rule 29).
        let mut pieces = self.keys[k].other.clone();
        pieces.sort_by_key(|p| p.b);
        if !pieces.is_empty() {
            hit(self.cov, "unlisted.backward_other");
        }
        let n_in = hist.iter().filter(|m| m.kind == Kind::In).count();
        let first_piece = if self.m.pieces_numbered_first {
            0
        } else {
            n_in
        };
        let first_in = if self.m.pieces_numbered_first {
            pieces.len()
        } else {
            0
        };
        let mut src_of: Vec<Option<usize>> = vec![None; hist.len()];
        let mut n = first_in;
        for (mi, mv) in hist.iter().enumerate() {
            if mv.kind == Kind::In {
                src_of[mi] = Some(n);
                n += 1;
            }
        }
        let n = n_in + pieces.len();
        let ev_of = |e: El| -> Ev {
            match e {
                El::P(pi) => Ev::In(Some(first_piece + pi), pieces[pi].amount),
                El::M(mi) => match hist[mi].kind {
                    Kind::In => Ev::In(src_of[mi], hist[mi].amount),
                    _ => Ev::Out(hist[mi].amount),
                },
            }
        };
        // A piece after every movement of its last block, before later blocks' movements.
        let mut shared_order: Vec<El> = Vec::new();
        let mut next_piece = 0;
        for (mi, mv) in hist.iter().enumerate() {
            while next_piece < pieces.len() && pieces[next_piece].b < mv.block {
                shared_order.push(El::P(next_piece));
                next_piece += 1;
            }
            shared_order.push(El::M(mi));
        }
        while next_piece < pieces.len() {
            shared_order.push(El::P(next_piece));
            next_piece += 1;
        }
        let shared_evs: Vec<Ev> = shared_order.iter().map(|&e| ev_of(e)).collect();
        let shared = allocate(self.cfg.rule, &shared_evs, n, self.m);
        if shared.poison_tie {
            hit(self.cov, "poison.equal_holdings");
        }
        let addr = self.keys[k].addr.clone();
        let count = self.keys[k].traced.len();
        for ti in 0..count {
            let t = self.keys[k].traced[ti].clone();
            if self.at_limit(t.hop) {
                continue;
            }
            // Its outflow.
            let out_mi = (0..hist.len())
                .find(|&mi| {
                    let mv = &hist[mi];
                    mv.kind == Kind::Out
                        && mv.tx == t.tx
                        && mv.block == t.block
                        && mv.index == t.index
                        && mv.other.as_ref() == Some(&t.other)
                })
                .or_else(|| {
                    (0..hist.len()).find(|&mi| {
                        let mv = &hist[mi];
                        mv.kind == Kind::Out && mv.tx == t.tx && mv.other.as_ref() == Some(&t.other)
                    })
                });
            if let Some(mi) = out_mi
                && (hist[mi].index != t.index || hist[mi].block != t.block)
            {
                hit(self.cov, "match.second_pass");
                if t.by_lookup {
                    hit(self.cov, "seed.renumbered");
                }
            }
            let (da, de, dc) = match out_mi {
                Some(mi) => {
                    let oa = hist[mi].amount;
                    let da = t.amount.min(oa).saturating_sub(t.back_a.min(oa));
                    let de = t.equiv.saturating_sub(t.back_e);
                    let dc = t.certain.min(oa).saturating_sub(t.back_c).min(da);
                    (da, de, dc)
                }
                None => {
                    let da = t.amount.saturating_sub(t.back_a);
                    let de = t.equiv.saturating_sub(t.back_e);
                    let dc = t.certain.saturating_sub(t.back_c).min(da);
                    (da, de, dc)
                }
            };
            if da == 0 && de == 0 {
                continue;
            }
            {
                let x = &mut self.keys[k].traced[ti];
                x.back_a = x.amount;
                x.back_e = x.equiv;
                x.back_c = x.back_c.saturating_add(dc);
            }
            let Some(out_mi) = out_mi else {
                hit(self.cov, "credit.backward_no_outflow");
                self.credit_lead(k, &t, da, de, false);
                continue;
            };
            let out = hist[out_mi].clone();
            // Route order: incoming transfers before it, of an earlier transaction of its route.
            let on_path: BTreeSet<&String> = t.path.iter().filter(|p| **p != t.tx).collect();
            let moved: Vec<usize> = (0..out_mi)
                .filter(|&mi| hist[mi].kind == Kind::In && on_path.contains(&hist[mi].tx))
                .collect();
            let own_order: Vec<El>;
            let own_alloc;
            let (ord, al): (&Vec<El>, &Alloc) = if moved.is_empty() {
                (&shared_order, &shared)
            } else {
                hit(self.cov, "route.order_backward");
                let mut o: Vec<El> = Vec::new();
                for &e in &shared_order {
                    if matches!(e, El::M(mi) if moved.contains(&mi)) {
                        continue;
                    }
                    o.push(e);
                    if e == El::M(out_mi) {
                        o.extend(moved.iter().map(|&mi| El::M(mi)));
                    }
                }
                own_order = o;
                let evs: Vec<Ev> = own_order.iter().map(|&e| ev_of(e)).collect();
                own_alloc = allocate(self.cfg.rule, &evs, n, self.m);
                if own_alloc.poison_tie {
                    hit(self.cov, "poison.equal_holdings");
                }
                (&own_order, &own_alloc)
            };
            let evs: Vec<Ev> = ord.iter().map(|&e| ev_of(e)).collect();
            let oe = ord.iter().position(|&e| e == El::M(out_mi)).unwrap();
            let src_parts = al.parts[oe].clone();
            let paid: u128 = src_parts.iter().copied().fold(0u128, u128::saturating_add);
            let credit = out.amount - paid;
            let mut w = src_parts.clone();
            w.push(credit);
            let pa = split(da, &w, self.m);
            let pe = apportion(de, &w, self.m);
            let sources_paying = src_parts.iter().filter(|&&p| p > 0).count();
            // Each source, in source order.
            for (mi, mv) in hist.iter().enumerate() {
                let Some(j) = src_of[mi] else { continue };
                let (aj, ej) = (pa[j], pe[j]);
                if aj == 0 && ej == 0 {
                    continue;
                }
                // least: the bound with only this source sure, in the same replay.
                let sure: Vec<u128> = ord
                    .iter()
                    .map(|&x| if x == El::M(mi) { hist[mi].amount } else { 0 })
                    .collect();
                let (bounds, _) = lower_bound(&evs, &sure, self.m);
                let least = bounds[oe];
                let cj = dc.saturating_add(least).saturating_sub(out.amount).min(aj);
                if cj < aj {
                    hit(self.cov, "bound.uncovered");
                }
                let hop = t.hop + 1;
                let mut path = t.path.clone();
                if path.last() != Some(&mv.tx) {
                    path.push(mv.tx.clone());
                }
                let mixed = t.mixed.clone().or_else(|| {
                    (al.mixed[oe] || sources_paying > 1 || cj < aj).then(|| t.tx.clone())
                });
                if mixed.is_some() && cj == aj && aj > 0 {
                    hit(self.cov, "dust.fact_flow");
                }
                let from = mv.other.clone().expect("a sender");
                if self.is_small(ej) {
                    hit(self.cov, "min.small_backward");
                    self.below = self.below.saturating_add(ej);
                    self.small.push(RSmall {
                        tx_hash: mv.tx.clone(),
                        from,
                        to: addr.clone(),
                        asset: self.keys[k].asset.clone(),
                        amount: aj,
                        seed_equivalent: ej,
                        hop,
                        mixed_in: mixed,
                    });
                } else {
                    if ej == self.min {
                        hit(self.cov, "min.equal");
                    }
                    self.flow_ids.push((0, false));
                    self.flows.push(RFlow {
                        tx_hash: mv.tx.clone(),
                        hop,
                        time: Some(mv.time),
                        from: from.clone(),
                        to: addr.clone(),
                        asset: self.keys[k].asset.clone(),
                        amount: aj,
                        transfer_amount: mv.amount,
                        seed_equivalent: ej,
                        certain: cj,
                        role: "source".into(),
                        mixed_in: mixed.clone(),
                        swap: None,
                        note: Note::Unfixed,
                    });
                    let item = Traced {
                        block: mv.block,
                        tx_index: mv.tx_index,
                        index: mv.index,
                        tx: mv.tx.clone(),
                        other: addr.clone(),
                        time: mv.time,
                        amount: aj,
                        equiv: ej,
                        certain: cj,
                        hop,
                        path,
                        mixed,
                        transfer_amount: mv.amount,
                        by_lookup: false,
                        back_a: 0,
                        back_e: 0,
                        back_c: 0,
                    };
                    {
                        // Terms "key": the asset of the key it paid (8a8fb9a).
                        let ka = self.keys[k].asset.clone();
                        self.reach(&from, &ka, item);
                    }
                }
            }
            let _ = chain;
            // Rule 29: each other piece's part, as any source's.
            for (pi, p) in pieces.iter().enumerate() {
                let j = first_piece + pi;
                let (aj, ej) = (pa[j], pe[j]);
                if aj == 0 && ej == 0 {
                    continue;
                }
                let sure: Vec<u128> = ord
                    .iter()
                    .map(|&x| if x == El::P(pi) { p.amount } else { 0 })
                    .collect();
                let (bounds, _) = lower_bound(&evs, &sure, self.m);
                let cj = dc
                    .saturating_add(bounds[oe])
                    .saturating_sub(out.amount)
                    .min(aj);
                let mixed = t.mixed.clone().or_else(|| {
                    (al.mixed[oe] || sources_paying > 1 || cj < aj).then(|| t.tx.clone())
                });
                if self.is_small(ej) {
                    hit(self.cov, "unlisted.backward_small");
                    self.below = self.below.saturating_add(ej);
                    continue;
                }
                let title = format!(
                    "Not followed: {}, so who paid it is unknown",
                    self.piece_text(k, p)
                );
                self.unlisted_lead(k, title, &t, aj, ej, cj, mixed);
            }
            let (an, en) = (pa[n], pe[n]);
            if an > 0 || en > 0 {
                hit(self.cov, "credit.backward_part");
                self.credit_lead(k, &t, an, en, true);
                self.shortfalls += 1;
            }
        }
        Ok(())
    }

    /// Rule 29: a backward unlisted-source lead, merged per key and title.
    #[allow(clippy::too_many_arguments)]
    fn unlisted_lead(
        &mut self,
        k: usize,
        title: String,
        t: &Traced,
        a: u128,
        e: u128,
        c: u128,
        mixed: Option<String>,
    ) {
        let hop = t.hop + 1;
        if let Some(&li) = self.unlisted_leads.get(&(k, title.clone()))
            && !self.m.unlisted_not_merged
        {
            hit(self.cov, "unlisted.lead_merged");
            let l = &mut self.leads[li];
            l.amount = l.amount.saturating_add(a);
            l.equiv = l.equiv.saturating_add(e);
            l.certain = l.certain.saturating_add(c);
            if hop < l.hops {
                hit(self.cov, "unlisted.lead_fewer_hops");
                l.hops = hop;
                l.path = t.path.clone();
                l.tx = Some(t.tx.clone());
                l.via = Some(t.other.clone());
            }
            l.time = Some(l.time.map_or(t.time, |x| x.min(t.time)));
            if l.mixed.is_none() {
                l.mixed = mixed;
            }
            return;
        }
        hit(self.cov, "unlisted.lead");
        let detail = title
            .strip_prefix("Not followed: ")
            .unwrap_or(&title)
            .to_string();
        let id = self.new_lead(LeadState {
            class: Class::NotFollowed,
            kind: LeadKind::Unexplored {
                stop: StopReason::Unlisted(detail),
            },
            title: title.clone(),
            address: self.keys[k].addr.clone(),
            via: Some(t.other.clone()),
            tx: Some(t.tx.clone()),
            time: Some(t.time),
            hops: hop,
            path: t.path.clone(),
            amount: a,
            equiv: e,
            certain: c,
            mixed,
            credit_evidence: None,
            asset: self.keys[k].asset.clone(),
            own: None,
        });
        self.unlisted_leads.insert((k, title), id);
    }

    fn credit_lead(&mut self, k: usize, t: &Traced, a: u128, e: u128, part: bool) {
        let addr = self.keys[k].addr.clone();
        self.new_lead(LeadState {
            class: Class::Credit,
            kind: LeadKind::Mined,
            title: "Credited without a transfer".into(),
            address: addr,
            via: Some(t.other.clone()),
            tx: Some(t.tx.clone()),
            time: Some(t.time),
            hops: t.hop,
            path: t.path.clone(),
            amount: a,
            equiv: e,
            certain: 0,
            mixed: t.mixed.clone(),
            credit_evidence: Some(if part {
                CREDIT_PART_EVIDENCE
            } else {
                CREDIT_NO_OUTFLOW_EVIDENCE
            }),
            asset: self.keys[k].asset.clone(),
            own: None,
        });
    }

    /// Rule 10's end: keys that did not end, with traced outflows at the hop limit.
    fn backward_hop_leads(&mut self) {
        for k in 0..self.keys.len() {
            if self.keys[k].ended.is_some() {
                continue;
            }
            let at: Vec<usize> = (0..self.keys[k].traced.len())
                .filter(|&i| self.at_limit(self.keys[k].traced[i].hop))
                .collect();
            if at.is_empty() {
                continue;
            }
            hit(self.cov, "hop.backward_end_lead");
            let tr = &self.keys[k].traced;
            let a: u128 = at
                .iter()
                .map(|&i| tr[i].amount)
                .fold(0u128, u128::saturating_add);
            let e: u128 = at
                .iter()
                .map(|&i| tr[i].equiv)
                .fold(0u128, u128::saturating_add);
            let c: u128 = at
                .iter()
                .map(|&i| tr[i].certain)
                .fold(0u128, u128::saturating_add);
            let mixing = at.iter().find_map(|&i| tr[i].mixed.clone());
            let r = at
                .iter()
                .copied()
                .min_by(|&x, &y| tr[x].hop.cmp(&tr[y].hop).then(x.cmp(&y)))
                .unwrap();
            let r = tr[r].clone();
            let addr = self.keys[k].addr.clone();
            self.new_lead(LeadState {
                class: Class::NotFollowed,
                kind: LeadKind::Unexplored {
                    stop: StopReason::HopLimit,
                },
                title: "Not followed: hop limit reached".into(),
                address: addr,
                via: Some(r.other.clone()),
                tx: Some(r.tx.clone()),
                time: Some(r.time),
                hops: r.hop,
                path: r.path.clone(),
                amount: a,
                equiv: e,
                certain: c,
                mixed: mixing,
                credit_evidence: None,
                asset: self.keys[k].asset.clone(),
                own: None,
            });
        }
    }

    // -- ending a key (rule 9) --

    fn end_amounts(&self, k: usize) -> (u128, u128, u128, u128) {
        let key = &self.keys[k];
        let tot_a: u128 = key
            .traced
            .iter()
            .map(|x| x.amount)
            .fold(0u128, u128::saturating_add);
        let tot_e: u128 = key
            .traced
            .iter()
            .map(|x| x.equiv)
            .fold(0u128, u128::saturating_add);
        let tot_c: u128 = key
            .traced
            .iter()
            .map(|x| x.certain)
            .fold(0u128, u128::saturating_add);
        let (sent_a, sent_e) = if self.forward {
            (
                key.recs
                    .iter()
                    .map(|r| r.1.sa)
                    .fold(0u128, u128::saturating_add),
                key.recs
                    .iter()
                    .map(|r| r.1.se)
                    .fold(0u128, u128::saturating_add),
            )
        } else {
            (
                key.traced
                    .iter()
                    .map(|x| x.back_a)
                    .fold(0u128, u128::saturating_add),
                key.traced
                    .iter()
                    .map(|x| x.back_e)
                    .fold(0u128, u128::saturating_add),
            )
        };
        let (rest_a, rest_e) = key
            .rest
            .map_or((0, 0), |id| (self.leads[id].amount, self.leads[id].equiv));
        let a = tot_a.saturating_sub(sent_a.saturating_add(rest_a));
        let e = tot_e.saturating_sub(sent_e.saturating_add(rest_e));
        let c = tot_c.saturating_sub(sent_a.saturating_add(rest_a)).min(a);
        let over = (sent_e.saturating_add(rest_e)).saturating_sub(tot_e);
        (a, e, c, over)
    }

    fn end(&mut self, k: usize, how: Ending, title: String, error: Option<String>) {
        let (a, e, c, over) = self.end_amounts(k);
        let tr = &self.keys[k].traced;
        let r = (0..tr.len())
            .min_by(|&x, &y| tr[x].hop.cmp(&tr[y].hop).then(x.cmp(&y)))
            .expect("a key holds traced funds");
        let r = tr[r].clone();
        let time = tr.iter().map(|x| x.time).min();
        let mixing = tr.iter().find_map(|x| x.mixed.clone());
        let mut own = None;
        let (class, kind, category) = match how.clone() {
            Ending::Budget => (
                Class::NotFollowed,
                LeadKind::Unexplored {
                    stop: StopReason::Budget,
                },
                None,
            ),
            Ending::Error => (
                Class::NotFollowed,
                LeadKind::Unexplored {
                    stop: StopReason::Error(error.unwrap_or_default()),
                },
                None,
            ),
            Ending::Unlisted(d) => (
                Class::NotFollowed,
                LeadKind::Unexplored {
                    stop: StopReason::Unlisted(d),
                },
                None,
            ),
            Ending::HopLimit => (
                Class::NotFollowed,
                LeadKind::Unexplored {
                    stop: StopReason::HopLimit,
                },
                None,
            ),
            Ending::Busy => (
                Class::Busy,
                LeadKind::Endpoint,
                Some(EntityCategory::UnknownService),
            ),
            Ending::Zero if self.forward => (Class::Burned, LeadKind::Burned, None),
            Ending::Zero => (Class::Issued, LeadKind::Mined, None),
            Ending::Own(o) => {
                own = Some(o);
                (Class::Checked, LeadKind::Endpoint, None)
            }
            Ending::Checked(h, c, ev) => {
                own = Some(Own {
                    claim: RClaim::Inference {
                        heuristic: h.into(),
                        confidence: c,
                    },
                    category: EntityCategory::UnknownService,
                    evidence: Some(ev),
                });
                (
                    Class::Checked,
                    LeadKind::Endpoint,
                    Some(EntityCategory::UnknownService),
                )
            }
        };
        let _ = category;
        let addr = self.keys[k].addr.clone();
        let id = self.new_lead(LeadState {
            class,
            kind,
            title,
            address: addr,
            via: Some(r.other.clone()),
            tx: Some(r.tx.clone()),
            time,
            hops: r.hop,
            path: r.path.clone(),
            amount: a,
            equiv: e,
            certain: c,
            mixed: mixing,
            credit_evidence: None,
            asset: self.keys[k].asset.clone(),
            own,
        });
        if let Some(h) = self.keys[k].hop_lead {
            if self.leads[h].equiv > 0 {
                hit(self.cov, "hop.lead_emptied");
            }
            let l = &mut self.leads[h];
            l.amount = 0;
            l.equiv = 0;
            l.certain = 0;
        }
        self.keys[k].ended = Some((how, id));
        self.set_end_over(k, over);
    }

    /// Rule 9: the ending key's part of `over_allocated`.
    fn set_end_over(&mut self, k: usize, over: u128) {
        if over > 0 {
            hit(self.cov, "ended.over_allocated");
        }
        self.keys[k].over = if self.m.end_over_zero { 0 } else { over };
    }

    fn recompute(&mut self, k: usize) {
        hit(self.cov, "ended.recomputed");
        let (a, e, c, over) = self.end_amounts(k);
        let mixing = self.keys[k].traced.iter().find_map(|x| x.mixed.clone());
        let time = self.keys[k].traced.iter().map(|x| x.time).min();
        let id = self.keys[k].ended.as_ref().expect("ended").1;
        let keep_time = self.m.ended_time_kept;
        let l = &mut self.leads[id];
        l.amount = a;
        l.equiv = e;
        l.certain = c;
        if time != l.time && !keep_time {
            hit(self.cov, "ended.earlier_time");
        }
        if !keep_time {
            l.time = time;
        }
        if l.mixed.is_none() {
            l.mixed = mixing;
        }
        self.set_end_over(k, over);
    }

    fn new_lead(&mut self, l: LeadState) -> usize {
        self.leads.push(l);
        self.leads.len() - 1
    }

    // -- the report (rule 12, §6 claims) --

    fn finish(&mut self) -> Vec<RLead> {
        let rule = format!("allocation.{}", rule_name(self.cfg.rule));
        let mut out: Vec<(usize, RLead)> = Vec::new();
        for (i, l) in self.leads.iter().enumerate() {
            if l.amount == 0 && l.equiv == 0 {
                continue;
            }
            let certain = l.certain.min(l.amount);
            let (claim, category, evidence) = match l.class {
                Class::Rest | Class::NotFollowed => {
                    let fact = l.mixed.is_none() || (l.amount > 0 && certain == l.amount);
                    if l.mixed.is_some() && fact {
                        hit(self.cov, "dust.fact_lead");
                    }
                    if fact {
                        (RClaim::Fact, None, None)
                    } else {
                        // §6: the evidence names the mixing point; funds at rest say what is
                        // still held, every other lead what amounts are.
                        let m = l
                            .mixed
                            .as_deref()
                            .expect("an allocation has a mixing point");
                        let tail = if l.class == Class::Rest {
                            "the amount still held is their share"
                        } else {
                            "amounts are their share"
                        };
                        let text = format!(
                            "the traced funds were mixed with other funds (mixing point: transaction {m}); {tail} under the {} rule",
                            rule_name(self.cfg.rule)
                        );
                        hit(
                            self.cov,
                            if l.class == Class::Rest {
                                "evidence.at_rest"
                            } else {
                                "evidence.not_followed"
                            },
                        );
                        (
                            RClaim::Inference {
                                heuristic: rule.clone(),
                                confidence: Confidence::Medium,
                            },
                            None,
                            Some(vec![text]),
                        )
                    }
                }
                Class::Busy => (
                    RClaim::Inference {
                        heuristic: "service.busy_wallet".into(),
                        confidence: Confidence::Medium,
                    },
                    Some(EntityCategory::UnknownService),
                    None,
                ),
                Class::Checked => {
                    let o = l.own.clone().expect("a checked endpoint's claim");
                    (o.claim, Some(o.category), o.evidence)
                }
                Class::Burned | Class::Issued => (RClaim::Fact, None, None),
                Class::Credit => (
                    RClaim::Inference {
                        heuristic: "account.unexplained_credit".into(),
                        confidence: Confidence::Medium,
                    },
                    None,
                    l.credit_evidence.map(|e| vec![e.to_string()]),
                ),
            };
            let confidence = match &claim {
                RClaim::Fact => Confidence::Certain,
                RClaim::Inference { confidence, .. } | RClaim::Attribution { confidence, .. } => {
                    *confidence
                }
            };
            out.push((
                i,
                RLead {
                    kind: l.kind.clone(),
                    title: l.title.clone(),
                    category,
                    address: Some(l.address.clone()),
                    via: l.via.clone(),
                    tx_hash: l.tx.clone(),
                    asset: l.asset.clone(),
                    amount: l.amount,
                    seed_equivalent: l.equiv,
                    certain,
                    first_time: l.time,
                    hops: l.hops,
                    confidence,
                    claim,
                    path: l.path.clone(),
                    mixed_in: l.mixed.clone(),
                    evidence,
                    exits: Vec::new(),
                },
            ));
        }
        out.sort_by(|(i, a), (j, b)| {
            b.seed_equivalent
                .cmp(&a.seed_equivalent)
                .then(a.hops.cmp(&b.hops))
                .then(i.cmp(j))
        });
        out.into_iter().map(|(_, l)| l).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn integer_splits() {
        let m = Mutations::default();
        assert_eq!(split(10, &[4, 4, 4], m), vec![4, 3, 3]);
        assert_eq!(split(10, &[2, 5, 5], m), vec![1, 5, 4]);
        // No part passes its weight: the remainder moves on to the next largest.
        assert_eq!(split(3, &[1, 1, 1], m), vec![1, 1, 1]);
        let smallest = Mutations {
            remainder_smallest: true,
            ..m
        };
        assert_eq!(split(10, &[2, 5, 5], smallest), vec![2, 4, 4]);
        assert_eq!(apportion(10, &[1, 1, 1], m), vec![4, 3, 3]);
        assert_eq!(apportion(7, &[0, 0], m), vec![7, 0]);
        assert_eq!(apportion(10, &[3, 0, 2], m), vec![6, 0, 4]);
        // 14/5, 14/5, 7/5 rounded down: 2, 2, 1; the remainder 2 to the first largest.
        assert_eq!(apportion(7, &[2, 2, 1], m), vec![4, 2, 1]);
        assert_eq!(mul_div(u128::MAX, u128::MAX, u128::MAX), u128::MAX);
        assert_eq!(mul_div(1 << 100, 1 << 100, 1 << 101), 1 << 99);
        // Products past 2^128: 10^30 × 3·10^30 ÷ 4·10^30 = 7.5·10^29.
        let e30: u128 = 1_000_000_000_000_000_000_000_000_000_000;
        assert_eq!(
            mul_div(e30, 3 * e30, 4 * e30),
            750_000_000_000_000_000_000_000_000_000
        );
        // (10^30 + 1) over 3·10^30 and 10^30: 7.5·10^29 + 3/4 and 2.5·10^29 + 1/4 rounded
        // down, the remainder 1 to the larger weight.
        let wide = [3 * e30, e30];
        assert_eq!(
            split(e30 + 1, &wide, m),
            vec![
                750_000_000_000_000_000_000_000_000_001,
                250_000_000_000_000_000_000_000_000_000
            ]
        );
        // The mutations of the wide product differ there.
        let divide_first = Mutations {
            product_divides_first: true,
            ..m
        };
        assert_eq!(split(e30 + 1, &wide, divide_first), vec![e30 + 1, 0]);
        let wraps = Mutations {
            product_wraps: true,
            ..m
        };
        assert_ne!(split(e30 + 1, &wide, wraps), split(e30 + 1, &wide, m));
        every_rule_on_one_history();
    }

    /// One small history under every rule (§5.1), worked by hand. Events: other funds 20; an
    /// outflow of 30 (a credit of 10); traced inflow 0 of 60; other funds 30; an outflow of 50;
    /// traced inflow 1 of 40; other funds 10; an outflow of 70.
    fn every_rule_on_one_history() {
        let m = Mutations::default();
        let evs = [
            Ev::In(None, 20),
            Ev::Out(30),
            Ev::In(Some(0), 60),
            Ev::In(None, 30),
            Ev::Out(50),
            Ev::In(Some(1), 40),
            Ev::In(None, 10),
            Ev::Out(70),
        ];
        // Each outflow's traced parts and mixing, then the end and its mixing.
        let outcome = |a: &Alloc| {
            let outs: Vec<(Vec<u128>, bool)> = [1, 4, 7]
                .iter()
                .map(|&i| (a.parts[i].clone(), a.mixed[i]))
                .collect();
            (outs, a.end.clone(), a.end_mixed, a.credited)
        };
        // Pro rata: 30 needs a credit of 10 (nothing traced held: not mixed); 50 over 60, 0
        // and 30 other: 33, 0, 16 and the remainder 1 to the largest, 34; then 26 and 40
        // traced, 24 other: 70 over them is 20, 31, 18 and the remainder to 40's part, 32.
        assert_eq!(
            outcome(&allocate(AllocationRule::ProRata, &evs, 2, m)),
            (
                vec![
                    (vec![0, 0], false),
                    (vec![34, 0], true),
                    (vec![20, 32], true)
                ],
                vec![6, 8],
                true,
                true
            )
        );
        // Poison: the 30 other funds join inflow 0 (90), which pays all 50; the 10 other
        // funds find 40 and 40 and join the latest (40, 50); 70 over 40 and 50: 31 and 38,
        // the remainder to 50's part, 39.
        let poison = allocate(AllocationRule::Poison, &evs, 2, m);
        assert!(poison.poison_tie);
        assert_eq!(
            outcome(&poison),
            (
                vec![
                    (vec![0, 0], false),
                    (vec![50, 0], true),
                    (vec![31, 39], true)
                ],
                vec![9, 11],
                true,
                true
            )
        );
        let first_of_equal = Mutations {
            poison_first_of_equal: true,
            ..m
        };
        assert_eq!(
            allocate(AllocationRule::Poison, &evs, 2, first_of_equal).end,
            vec![11, 9]
        );
        // FIFO: the credit of 10 is the oldest lot; 50 comes from inflow 0's lot; 70 from the
        // rest of it (10), the other 30 and 30 of inflow 1's lot.
        assert_eq!(
            outcome(&allocate(AllocationRule::Fifo, &evs, 2, m)),
            (
                vec![
                    (vec![0, 0], false),
                    (vec![50, 0], true),
                    (vec![10, 30], true)
                ],
                vec![0, 10],
                true,
                true
            )
        );
        // LIFO: 50 takes the other 30 and 20 of inflow 0; 70 the other 10, all of inflow 1
        // and 20 of inflow 0, leaving only traced funds (not mixed).
        assert_eq!(
            outcome(&allocate(AllocationRule::Lifo, &evs, 2, m)),
            (
                vec![
                    (vec![0, 0], false),
                    (vec![20, 0], true),
                    (vec![20, 40], true)
                ],
                vec![20, 0],
                false,
                true
            )
        );
        // LIBR: the credit raises the balance to 30; 50 leaves a balance of 40 under 60
        // traced: 20 leaves; 70 leaves 20 under 80 traced: 60 leaves, split 30 and 30. The end
        // holds 20 traced in a balance of 20: not mixed.
        assert_eq!(
            outcome(&allocate(AllocationRule::Libr, &evs, 2, m)),
            (
                vec![
                    (vec![0, 0], false),
                    (vec![20, 0], true),
                    (vec![30, 30], true)
                ],
                vec![10, 10],
                false,
                true
            )
        );
        // The lower bound with inflow 0 sure for 45 of its 60 and inflow 1 for all 40: other
        // funds 20, a credit of 10 (bound 0); then sure 45, other 15 + 30: 50 is at least
        // 50 − 45 = 5 traced; then sure 40, other 40 + 10: 70 at least 20; nothing sure is
        // left.
        let sure = [0, 0, 45, 0, 0, 40, 0, 0];
        assert_eq!(
            lower_bound(&evs, &sure, m),
            (vec![0, 0, 0, 0, 5, 0, 0, 20], 0)
        );
        // Backward, for inflow 1 alone (sure for all of it): 70 is at least 20 of it.
        let one = [0, 0, 0, 0, 0, 40, 0, 0];
        assert_eq!(
            lower_bound(&evs, &one, m),
            (vec![0, 0, 0, 0, 0, 0, 0, 20], 0)
        );
    }
}
