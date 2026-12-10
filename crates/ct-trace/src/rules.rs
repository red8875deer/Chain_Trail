//! The rules behind every verdict a trace reports, for "Why am I seeing this?" (ADR-0036
//! stage 4).
//!
//! Each rule says what it detects, how it decides (its thresholds, written from the constants
//! the code uses, so the explanation cannot drift from the code), where `docs/TRACING.md`
//! describes it, and what it does not establish. An inference names its rule by its
//! `heuristic`; a rule whose id is a family (`allocation`) also covers every heuristic that
//! starts with that id and a dot (`allocation.fifo`). Verdicts without a claim of their own
//! have a rule too: change outputs and peel steps on Bitcoin flows, swaps on account flows,
//! on-chain facts and labels.
//!
//! The UI reads them from `app/ui/src/lib/rules.json`, generated from this list; a test fails
//! when the file is out of date (`CT_UPDATE_RULES=1 cargo test -p ct-trace rules` rewrites it).

use std::sync::LazyLock;

use ct_core::claim::{HIGH_SCORE, MEDIUM_SCORE};
use ct_heuristics::account::{
    ACCOUNT_SERVICE_HIGH, ACCOUNT_SERVICE_MEDIUM, DEPOSIT_HIGH_SENDERS, DEPOSIT_HIGH_SWEEPS,
    SWEEP_LEFTOVER_PER_MILLE,
};
use ct_heuristics::btc::change::{
    NOT_ROUND_MAX_ZEROS, ROUND_MIN_ZEROS, W_ADDRESS_REUSE, W_OPTIMAL_CHANGE, W_ROUND_PAYMENT,
    W_SCRIPT_TYPE,
};
use ct_heuristics::btc::coinjoin::{
    CHANGE_MATCH_MIN_SATS, CHANGE_MATCH_TOLERANCE_PCT, CHIP_MIN_COUNT, GENERIC_HIGH_EQUAL,
    GENERIC_MAX_INPUTS_PER_EQUAL, GENERIC_MIN_EQUAL, SEPARATE_OWNERS_PCT, STANDARD_MIN_SATS,
    TX0_COORDINATOR_END, TX0_FEE_DIVISORS, TX0_MAX_OTHER_OUTPUTS, TX0_MAX_PREMIX_OVER_POOL_PCT,
    WABISABI_MIN_IO, WABISABI_MIN_STD_SHARE, WHIRLPOOL_MAX_INPUTS, WHIRLPOOL_MIN_INPUTS,
    WHIRLPOOL_POOLS,
};
use ct_heuristics::btc::dormancy::{DORMANT_AFTER_DAYS, SAMPLE_INPUTS};
use ct_heuristics::btc::service::{
    SERVICE_HIGH_SPENDS, SERVICE_HIGH_TXS, SERVICE_MEDIUM_SPENDS, SERVICE_MEDIUM_TXS,
};
use ct_heuristics::btc::shape::{
    BATCH_HIGH_OUTPUTS, BATCH_MIN_OUTPUTS, BATCH_SERVICE_OUTPUTS, CONSOLIDATION_MIN_INPUTS,
    CONSOLIDATION_SERVICE_INPUTS, PEEL_CHANGE_MULTIPLE, PEEL_MAX_INPUTS,
    SPEND_INPUTS_PER_RECIPIENT,
};
use serde::Serialize;

use crate::account::report::AccountTraceConfig;
use crate::btc::{
    ADDRESS_CHECKS_PER_TX, CHOSEN_AMOUNT_UNIT, MAX_CHAIN_TXS, MINED_HIGH_COVERAGE_PCT,
    POSTMIX_FROM_COINJOIN_PCT, POSTMIX_MIN_INPUTS, POSTMIX_STANDARD_PCT, REGATHER_FUNDED_PCT,
    REGATHER_MIN_FUNDED,
};
use crate::report::TraceConfig;

/// Bitcoin traces.
const BITCOIN: &[&str] = &["bitcoin"];
/// Ethereum, its rollups and Tron.
const ACCOUNT: &[&str] = &["account"];
const BOTH: &[&str] = &["bitcoin", "account"];

#[derive(Debug, Clone, Serialize)]
pub struct Rule {
    /// The claim's heuristic, a family of them (`allocation` for `allocation.fifo`), or a
    /// verdict without a claim of its own (`fact`, `label`, `change`, `peel`, `swap`).
    pub id: &'static str,
    /// Short name, as the UI titles it.
    pub name: &'static str,
    /// `bitcoin`, `account` (Ethereum, its rollups and Tron) or both.
    pub chains: &'static [&'static str],
    /// The section of `docs/TRACING.md` that describes it ("3.2").
    pub section: &'static str,
    /// What it detects.
    pub detects: String,
    /// How it decides: each condition and threshold, with the values the code uses.
    pub thresholds: Vec<String>,
    /// What it does not establish.
    pub limits: String,
}

static RULES: LazyLock<Vec<Rule>> = LazyLock::new(build);

/// Every rule, in the order the UI lists them.
pub fn rules() -> &'static [Rule] {
    &RULES
}

/// The rule for a claim's heuristic: the rule of that id, else the family it belongs to
/// (`allocation.fifo` → `allocation`).
pub fn rule_for(heuristic: &str) -> Option<&'static Rule> {
    RULES.iter().find(|r| r.id == heuristic).or_else(|| {
        RULES.iter().find(|r| {
            heuristic
                .strip_prefix(r.id)
                .is_some_and(|rest| rest.starts_with('.'))
        })
    })
}

/// 1000 → "1,000".
fn n(v: u64) -> String {
    let s = v.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// Sats as BTC: 1_000_000 → "0.01".
fn btc(sats: u64) -> String {
    ct_core::Amount::new(sats as u128, 8).to_string()
}

/// A share of 100 as a percentage: 5.0 → "5", 2.5 → "2.5".
fn pct(p: f64) -> String {
    let s = format!("{p:.2}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

fn build() -> Vec<Rule> {
    let stop = TraceConfig::default().stop_confidence;
    let pools = WHIRLPOOL_POOLS
        .iter()
        .map(|p| btc(*p))
        .collect::<Vec<_>>()
        .join(", ");
    let fees = TX0_FEE_DIVISORS
        .iter()
        .map(|d| format!("{}%", pct(100.0 / *d as f64)))
        .collect::<Vec<_>>();
    let coordinator_end = ct_core::time::format_utc(TX0_COORDINATOR_END);
    let coordinator_end = &coordinator_end[..10];
    vec![
        Rule {
            id: "fact",
            name: "On-chain fact",
            chains: BOTH,
            section: "6",
            detects: "Read directly from the blockchain: the transactions, their amounts and the addresses they \
                      paid. An amount is a fact only while the traced funds were never mixed with other funds on \
                      the way."
                .into(),
            thresholds: vec![
                "\"Verify facts\" checks them against independent sources: for Bitcoin the transaction's own \
                 hash, its Merkle proof and its block's proof of work; for Ethereum, its rollups and Tron a \
                 second data source."
                    .into(),
            ],
            limits: "Who controls an address: that is never on the chain, so a fact about funds is not a fact \
                     about people."
                .into(),
        },
        Rule {
            id: "label",
            name: "Address label",
            chains: BOTH,
            section: "2",
            detects: "The address is listed in a label pack (a sanctions list, a published dataset, or your own \
                      labels) as a named service's or person's."
                .into(),
            thresholds: vec![
                format!(
                    "It ends the trace when its category is an endpoint (an exchange, mixer, bridge or other \
                     service) and its confidence is at least the trace's stop level ({stop:?} unless the trace \
                     set another)."
                ),
                "Perpetrators' wallets (ransomware, hack, scam, terrorist financing) and individuals' wallets \
                 are followed through, as is the address a trace starts at (on Ethereum, its rollups and \
                 Tron unless it is a contract); sanctioned entities stop the trace, sanctioned individuals do \
                 not."
                    .into(),
                "When several labels exist, the strongest wins; at equal confidence a sanctions label comes \
                 first, then your own."
                    .into(),
            ],
            limits: "That the named party controls the address: a label is its source's claim, as of its date, \
                     and a lead to follow up."
                .into(),
        },
        Rule {
            id: "change",
            name: "Change detection",
            chains: BITCOIN,
            section: "3.2",
            detects: "Which output of a payment went back to the sender (its change), so the trace stays with \
                      the same owner."
                .into(),
            thresholds: vec![
                format!("Address reuse (weight {W_ADDRESS_REUSE:.2}): exactly one output pays an input address."),
                format!(
                    "Script type ({W_SCRIPT_TYPE:.2}): all inputs share a script type and exactly one output \
                     has it."
                ),
                format!(
                    "Round payment ({W_ROUND_PAYMENT:.2}): the other outputs are round amounts (at least \
                     {ROUND_MIN_ZEROS} trailing zeros in sats) and this one is not (at most \
                     {NOT_ROUND_MAX_ZEROS})."
                ),
                format!(
                    "Optimal change ({W_OPTIMAL_CHANGE:.2}): exactly one output is smaller than every input \
                     (two or more inputs)."
                ),
                "Signals for the same output add up (one minus the product of their misses); a signal for \
                 another output cancels (best × (1 − runner-up)), so conflicting signals end up Low."
                    .into(),
                format!(
                    "Score {HIGH_SCORE:.2} or more: High; {MEDIUM_SCORE:.2} or more: Medium, followed as the \
                     same owner; lower: Low, not followed as change."
                ),
                format!(
                    "In an equal-output CoinJoin with a single equal amount: an input's change is the one \
                     output within {CHANGE_MATCH_TOLERANCE_PCT}% of that amount (or {} sats, if that is more) \
                     of the input's value minus the amount, when no other input matches it too (High).",
                    n(CHANGE_MATCH_MIN_SATS)
                ),
            ],
            limits: "That the output is the sender's: the signals are common wallet habits, which a wallet that \
                     avoids them, or a payment that happens to look like change, defeats. Nor who owns either \
                     output."
                .into(),
        },
        Rule {
            id: "peel",
            name: "Peel chain",
            chains: BITCOIN,
            section: "3.4",
            detects: "A large amount repeatedly splitting off a smaller payment and moving the rest on as change."
                .into(),
            thresholds: vec![
                format!(
                    "A step has at most {PEEL_MAX_INPUTS} inputs and two outputs, its change found with at \
                     least Medium confidence and at least {PEEL_CHANGE_MULTIPLE} times the payment."
                ),
                format!(
                    "Steps along the change do not count toward the hop limit and are read outside the \
                     transaction budget, up to {MAX_CHAIN_TXS} per trace."
                ),
            ],
            limits: "Who received the payments peeled off (the same owner can be among them); each step rests \
                     on change detection."
                .into(),
        },
        Rule {
            id: "coinjoin",
            name: "CoinJoin detection",
            chains: BITCOIN,
            section: "3.3",
            detects: "Many people's coins combined into outputs of equal value, so that outputs cannot be linked \
                      to inputs. The trace stops there, as at a mixer."
                .into(),
            thresholds: vec![
                format!(
                    "Whirlpool-style: {WHIRLPOOL_MIN_INPUTS} to {WHIRLPOOL_MAX_INPUTS} inputs and as many \
                     outputs, all equal: High."
                ),
                format!(
                    "WabiSabi (Wasabi 2.x): at least {WABISABI_MIN_IO} inputs and outputs, at least {}% of the \
                     outputs standard denominations (2ⁿ, 3ⁿ, 2·3ⁿ, 10ⁿ, 2·10ⁿ or 5·10ⁿ sats, from {} sats): \
                     High.",
                    pct(WABISABI_MIN_STD_SHARE * 100.0),
                    n(STANDARD_MIN_SATS)
                ),
                format!(
                    "Equal outputs (JoinMarket, Wasabi 1.x): at least {GENERIC_MIN_EQUAL} equal outputs, at \
                     least as many inputs but at most {GENERIC_MAX_INPUTS_PER_EQUAL} per equal output, inputs \
                     from two or more addresses, at most one change per mixed output plus one coordinator \
                     fee (outputs at any repeated value count as mixed): Medium, High with \
                     {GENERIC_HIGH_EQUAL} or more equal outputs."
                ),
                format!(
                    "Chip split (ChipMixer-style): at least {CHIP_MIN_COUNT} outputs of one value 2ᵏ × 0.001 \
                     BTC and at most one small remainder, inputs from two or more addresses: Medium."
                ),
                format!(
                    "In every kind the equal outputs go to separate addresses (at least {SEPARATE_OWNERS_PCT}% \
                     distinct). Batch payouts and consolidations are not CoinJoins. A labelled mixer address \
                     in the transaction names it."
                ),
            ],
            limits: "That the transaction has a CoinJoin's pattern (strong evidence, not proof); not who took \
                     part, and not which output is whose."
                .into(),
        },
        Rule {
            id: "coinjoin.whirlpool_tx0",
            name: "Whirlpool Tx0",
            chains: BITCOIN,
            section: "3.3",
            detects: "One wallet preparing coins for Whirlpool mixes (a Tx0). Forward, its premix outputs are one \
                      mixer lead; its change and fee are followed as usual."
                .into(),
            thresholds: vec![
                format!(
                    "Two or more equal premix outputs to separate addresses, each above a pool amount ({pools} \
                     BTC) by at most {TX0_MAX_PREMIX_OVER_POOL_PCT}% and never exactly it; one OP_RETURN; at \
                     most {TX0_MAX_OTHER_OUTPUTS} other outputs (coordinator fee, change)."
                ),
                format!(
                    "High only when an output equals the coordinator's fee for the pool ({} of the pool, or {} \
                     with a discount code) and it was confirmed before {coordinator_end}, when the Samourai \
                     coordinator was shut down; otherwise Medium, and followed like any transaction.",
                    fees.first().map(String::as_str).unwrap_or_default(),
                    fees.get(1).map(String::as_str).unwrap_or_default()
                ),
            ],
            limits: "That a wallet prepared coins for Whirlpool, not that they were mixed (a mix is recognised \
                     at the mix itself), nor whose wallet it is."
                .into(),
        },
        Rule {
            id: "service.busy_address",
            name: "Busy address",
            chains: BITCOIN,
            section: "3.3a",
            detects: "An address that receives and spends constantly, as an exchange's or another service's hot \
                      wallet does. The trace stops there."
                .into(),
            thresholds: vec![
                format!(
                    "At least {} transactions and {} spent outputs: Medium; at least {} and {}: High.",
                    n(SERVICE_MEDIUM_TXS),
                    n(SERVICE_MEDIUM_SPENDS),
                    n(SERVICE_HIGH_TXS),
                    n(SERVICE_HIGH_SPENDS)
                ),
                "Addresses that only receive (donation addresses, dust targets) are not services.".into(),
                format!(
                    "Addresses are checked up to {ADDRESS_CHECKS_PER_TX} per transaction of the trace's \
                     budget; past that only labels are used, and the report says how many were skipped."
                ),
            ],
            limits: "That it is a custodial service, or which one: being busy is a sign, not proof. The counts \
                     cover the address's whole history to date, not only up to the traced transfer, so an address \
                     that became busy later is over-reported."
                .into(),
        },
        Rule {
            id: "service.busy_wallet",
            name: "Busy wallet",
            chains: ACCOUNT,
            section: "4",
            detects: "An address with a very long history, as an exchange's or another service's hot wallet has. \
                      The trace stops there."
                .into(),
            thresholds: vec![
                format!(
                    "At least {} transactions or token transfers (whichever is larger): Medium; at least {}: \
                     High.",
                    n(ACCOUNT_SERVICE_MEDIUM),
                    n(ACCOUNT_SERVICE_HIGH)
                ),
                format!(
                    "Or more movements of the asset than the trace's history limit ({} unless the trace set \
                     another): Medium. At the address a trace starts at, or a wallet labelled as a \
                     perpetrator's or a person's, that is reported as not followed instead, never as a \
                     service.",
                    n(AccountTraceConfig::default().max_history.into())
                ),
                "Some sources count only so far: such a count is a lower bound, and the evidence says \"at \
                 least\". A wallet labelled as a perpetrator's or a person's, and the address a trace starts \
                 at, are not stopped by the activity count."
                    .into(),
            ],
            limits: "That it is a custodial service, or which one: being busy is a sign, not proof. The counts \
                     cover the address's whole history to date, not only up to the traced transfer, so an address \
                     that became busy later is over-reported."
                .into(),
        },
        Rule {
            id: "service.tx_shape",
            name: "Transaction shape",
            chains: BITCOIN,
            section: "3.3a",
            detects: "A transaction shaped like a service's: many deposit addresses swept together (a \
                      consolidation), or one wallet paying many people at once (a batch payout). The trace \
                      stops there unless the rules below make it the owner's own."
                .into(),
            thresholds: vec![
                format!(
                    "Consolidation (at most two recipients): {CONSOLIDATION_MIN_INPUTS} or more distinct input \
                     addresses is Low (noted, followed), {CONSOLIDATION_SERVICE_INPUTS} or more Medium (stops). \
                     With more recipients, the same when there are at least {SPEND_INPUTS_PER_RECIPIENT} input \
                     addresses per recipient."
                ),
                format!(
                    "Batch payout (many distinct output addresses, fewer inputs): {BATCH_MIN_OUTPUTS} or more \
                     is Low, {BATCH_SERVICE_OUTPUTS} or more Medium, {BATCH_HIGH_OUTPUTS} or more High."
                ),
                format!(
                    "Not a service, followed: a consolidation most of whose {SAMPLE_INPUTS} largest inputs had \
                     been unspent for over {DORMANT_AFTER_DAYS} days (an owner moving old coins)."
                ),
                format!(
                    "Not a service: a consolidation of {POSTMIX_MIN_INPUTS} or more inputs, at least \
                     {POSTMIX_STANDARD_PCT}% of them standard CoinJoin amounts and at least \
                     {POSTMIX_FROM_COINJOIN_PCT}% of the sampled ones made by CoinJoins (one user merging mixed \
                     coins)."
                ),
                format!(
                    "Not a service: a consolidation paying a chosen amount (exactly one of its two outputs is a \
                     multiple of {} BTC) whose sampled inputs were mostly funded by one address (at least \
                     {REGATHER_MIN_FUNDED}, and {REGATHER_FUNDED_PCT}%, of them): one owner regathering coins.",
                    btc(CHOSEN_AMOUNT_UNIT)
                ),
                "Not a service: at least half of the input addresses carry a perpetrator's or a sanctioned \
                 person's label (that wallet's own transaction)."
                    .into(),
            ],
            limits: "That the transaction looks like a service's, not which service, nor that it is one: a \
                     large owner, or a launderer paying many mules, can look the same."
                .into(),
        },
        Rule {
            id: "service.mining_payout",
            name: "Mining pool payout",
            chains: BITCOIN,
            section: "3.3",
            detects: "Traced back, a batch payout funded by newly mined coins: a mining pool paying its miners."
                .into(),
            thresholds: vec![format!(
                "Its sampled inputs (up to {SAMPLE_INPUTS}, the largest) are all newly mined (coinbase) \
                 outputs: High when they hold at least {MINED_HIGH_COVERAGE_PCT}% of the input value, otherwise \
                 Medium."
            )],
            limits: "Which pool, unless a label names it, or which miner's share the traced funds were.".into(),
        },
        Rule {
            id: "label.same_wallet",
            name: "Named from the same wallet",
            chains: BITCOIN,
            section: "2",
            detects: "A service found by its transaction's shape, named from a label on another address of the \
                      same wallet."
                .into(),
            thresholds: vec![
                "The label is on an input of the same transaction (inputs spent together usually belong to one \
                 wallet) or, for a consolidation, on the address that received the swept funds (then at most \
                 Medium)."
                    .into(),
                "Confidence: the lower of the shape's and the label's.".into(),
            ],
            limits: "That the named service owns the wallet: inputs spent together usually, not always, share \
                     a wallet, and a label is its source's claim."
                .into(),
        },
        Rule {
            id: "unconfirmed",
            name: "Unconfirmed transaction",
            chains: BITCOIN,
            section: "2",
            detects: "A transaction on the route is not in a block yet.".into(),
            thresholds: vec![
                "Funds at rest in it are Medium, not a fact; any lead whose route passes through it is at most \
                 Medium."
                    .into(),
            ],
            limits: "That the transaction will be confirmed as it stands: it can still be replaced or dropped, \
                     and the amounts and where they went with it."
                .into(),
        },
        Rule {
            id: "allocation",
            name: "Allocation after mixing",
            chains: BOTH,
            section: "5",
            detects: "The traced funds were mixed with other funds at an address or in a transaction. From there \
                      on, which payments carried them is decided by the trace's allocation rule."
                .into(),
            thresholds: vec![
                "Pro-rata (the default): each payment carries a proportional share. FIFO: first in, first out. \
                 LIFO: last in, first out. LIBR: the lowest intermediate balance rule. Poison: every payment \
                 counts as wholly traced (an upper bound)."
                    .into(),
                "Bitcoin traces use pro-rata; Ethereum, its rollups and Tron can use any of the five.".into(),
                "On Ethereum, its rollups and Tron, whatever the rule, the part the other funds could not have \
                 covered is traced funds: it is shown as \"at least\"."
                    .into(),
            ],
            limits: "Which coins or units went where after mixing: the chain cannot tell. Another rule can give \
                     other amounts, and Poison overstates on purpose."
                .into(),
        },
        Rule {
            id: "swap",
            name: "Swap",
            chains: ACCOUNT,
            section: "4.3",
            detects: "Traced funds sent to a contract while the same transaction paid the sender another asset: \
                      a swap. The trace continues in the asset received."
                .into(),
            thresholds: vec![
                "The traced share of what was sent is applied to what came back (an allocation, Medium)."
                    .into(),
                "A swap that pays a different address (swap and send) ends at the contract. Wrapping ether \
                 into WETH and unwrapping it are swaps at the WETH contract."
                    .into(),
            ],
            limits: "That the address received another asset in the same transaction, not that those units are \
                     the traced funds: amounts after a swap are allocations."
                .into(),
        },
        Rule {
            id: "account.deposit_address",
            name: "Deposit address",
            chains: ACCOUNT,
            section: "4.1",
            detects: "An address that forwards everything it receives to one service wallet, as a customer's \
                      deposit address at an exchange does. The trace stops there."
                .into(),
            thresholds: vec![
                format!(
                    "Every payment it made in the asset went to one wallet and left at most {}% of the payment \
                     behind, and it received from at least one other address.",
                    pct(SWEEP_LEFTOVER_PER_MILLE as f64 / 10.0)
                ),
                "The wallet it pays is a custodial service by label (exchange, token issuer, swap service, \
                 payment processor, wallet service, gambling, darknet market, sanctioned, unidentified \
                 service), or busy and not a contract. Always paying a DEX pool, bridge, DeFi protocol or mixer \
                 is swapping or bridging, not depositing."
                    .into(),
                format!(
                    "Medium; High with {DEPOSIT_HIGH_SWEEPS} or more sweeps from {DEPOSIT_HIGH_SENDERS} or more \
                     senders, or, for a token, when the address's first native coin (to pay the fee) came from \
                     the collecting wallet itself (gas funding). Named from the collecting wallet's label when \
                     it has one; the confidence is then the lower of the two."
                ),
            ],
            limits: "That the address behaves like a deposit address, not whose account it is: the service can be \
                     asked who it belongs to."
                .into(),
        },
        Rule {
            id: "account.contract",
            name: "Sent to a contract",
            chains: ACCOUNT,
            section: "4",
            detects: "The address holds contract code: funds sent to it are pooled with other users' funds, so \
                      the trace stops there."
                .into(),
            thresholds: vec![
                "Whether an address holds code is read from the chain. Smart-contract wallets that hold their \
                 owners' funds like a plain address (Safe multisigs: on Ethereum by their code, on Tron by \
                 their contract name) are followed instead."
                    .into(),
            ],
            limits: "Who runs the contract (a verified contract name is a fact about its code, not its \
                     operator), or which of its later payments carried the funds."
                .into(),
        },
        Rule {
            id: "account.unexplained_credit",
            name: "Credit without a transfer",
            chains: ACCOUNT,
            section: "4",
            detects: "Traced back, the address paid out more than its history shows it received, or the payment \
                      itself is not in its history: where those funds came from is not shown as a transfer."
                .into(),
            thresholds: vec![
                "Medium. Staking withdrawals, rewards and some bridge or contract credits do not appear as \
                 transfers in an address's history."
                    .into(),
            ],
            limits: "Where the credit came from: it is not in the history.".into(),
        },
    ]
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;
    use crate::account::AllocationRule;

    /// Every heuristic id the engines write.
    fn emitted() -> BTreeSet<String> {
        let mut ids = BTreeSet::new();
        for src in [include_str!("btc.rs"), include_str!("account/engine.rs")] {
            for part in src.split("heuristic: ").skip(1) {
                if let Some(rest) = part.strip_prefix('"') {
                    ids.insert(rest[..rest.find('"').unwrap()].to_string());
                } else if let Some(rest) = part.strip_prefix("format!(\"") {
                    // `format!("allocation.{}", rule.as_str())`: the family and each rule.
                    let family = &rest[..rest.find('{').unwrap()];
                    for r in [
                        AllocationRule::ProRata,
                        AllocationRule::Fifo,
                        AllocationRule::Lifo,
                        AllocationRule::Libr,
                        AllocationRule::Poison,
                    ] {
                        ids.insert(format!("{family}{}", r.as_str()));
                    }
                }
            }
        }
        ids
    }

    #[test]
    fn every_heuristic_the_engines_write_has_a_rule() {
        let ids = emitted();
        for expected in [
            "coinjoin",
            "service.tx_shape",
            "account.deposit_address",
            "allocation.pro-rata",
        ] {
            assert!(ids.contains(expected), "{expected} not found in {ids:?}");
        }
        for id in &ids {
            assert!(rule_for(id).is_some(), "no rule for {id}");
        }
        // Change guesses carry `change.*` ids (`ct_core::claim`'s example) and Bitcoin's
        // allocation claims `allocation.pro_rata`.
        assert_eq!(rule_for("change.address_type").unwrap().id, "change");
        assert_eq!(rule_for("allocation.pro_rata").unwrap().id, "allocation");
        assert_eq!(
            rule_for("coinjoin.whirlpool_tx0").unwrap().id,
            "coinjoin.whirlpool_tx0"
        );
        assert!(rule_for("allocationx").is_none());
    }

    #[test]
    fn ids_are_unique_and_sections_exist() {
        let doc = include_str!("../../../docs/TRACING.md");
        let mut seen = BTreeSet::new();
        for r in rules() {
            assert!(seen.insert(r.id), "{} twice", r.id);
            assert!(
                doc.lines()
                    .any(|l| l.starts_with(&format!("## {}. ", r.section))
                        || l.starts_with(&format!("### {} ", r.section))),
                "{}: TRACING.md has no section {}",
                r.id,
                r.section
            );
            assert!(!r.detects.is_empty() && !r.limits.is_empty(), "{}", r.id);
            for t in r.thresholds.iter().chain([&r.detects, &r.limits]) {
                assert!(!t.contains("  "), "{}: double space in {t:?}", r.id);
            }
        }
    }

    #[test]
    fn thresholds_come_from_the_constants() {
        let change = rule_for("change.x").unwrap();
        assert!(
            change.thresholds[0].contains("0.95"),
            "{:?}",
            change.thresholds
        );
        assert!(
            change
                .thresholds
                .iter()
                .any(|t| t.contains("0.85") && t.contains("0.60"))
        );
        let busy = rule_for("service.busy_address").unwrap();
        assert!(busy.thresholds[0].contains("1,000 transactions and 100 spent outputs"));
        let tx0 = rule_for("coinjoin.whirlpool_tx0").unwrap();
        assert!(
            tx0.thresholds[0].contains("0.001, 0.01, 0.05, 0.5 BTC"),
            "{:?}",
            tx0.thresholds
        );
        assert!(
            tx0.thresholds[1].contains("5% of the pool, or 2.5%"),
            "{:?}",
            tx0.thresholds
        );
        assert!(tx0.thresholds[1].contains("2024-04-24"));
        let deposit = rule_for("account.deposit_address").unwrap();
        assert!(deposit.thresholds[0].contains("at most 1% of the payment behind"));
        let shape = rule_for("service.tx_shape").unwrap();
        assert!(
            shape
                .thresholds
                .iter()
                .any(|t| t.contains("multiple of 0.01 BTC"))
        );
        assert_eq!(n(1_000), "1,000");
        assert_eq!(n(100), "100");
        assert_eq!(n(1_234_567), "1,234,567");
    }

    /// The UI's copy (`app/ui/src/lib/rules.json`) is these rules.
    #[test]
    fn rules_file_is_current() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../app/ui/src/lib/rules.json"
        );
        let want = serde_json::json!({
            "note": "Generated from crates/ct-trace/src/rules.rs; do not edit. Regenerate with CT_UPDATE_RULES=1 cargo test -p ct-trace rules",
            "rules": rules(),
        });
        if std::env::var_os("CT_UPDATE_RULES").is_some() {
            let text = serde_json::to_string_pretty(&want).unwrap() + "\n";
            std::fs::write(path, text).unwrap();
            return;
        }
        let have: serde_json::Value = std::fs::read_to_string(path)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();
        assert!(
            have == want,
            "app/ui/src/lib/rules.json is out of date: run CT_UPDATE_RULES=1 cargo test -p ct-trace rules"
        );
    }
}
