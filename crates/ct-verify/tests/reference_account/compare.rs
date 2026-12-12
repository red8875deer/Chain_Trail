//! The engine's report reduced to the fields TRACING.md makes rules, and the exact comparison
//! with the reference's (no tolerance). Evidence is compared where TRACING.md gives its text
//! exactly (§6 allocations, §4.5 rule 10 credits, rule 9 busy histories, rules 14 and 15
//! endpoints), flow notes where it gives them (rule 7: none on a plain payment; rules 16 and
//! 17: the swap notes) and the swap marker (contract and name) on every flow; other evidence
//! and notes (rule 10's source flows) are explanations, not rules, and are not compared.

#![allow(dead_code)]

use ct_core::Claim;
use ct_trace::account::{AccountFlowRole, AccountTraceReport, BridgeOutcome};

use super::reference::{
    Note, RClaim, RExit, RFlow, RLead, ROutcome, RReport, RSeen, RSmall, RStats,
};

fn claim(c: &Claim) -> RClaim {
    match c {
        Claim::Fact => RClaim::Fact,
        Claim::Inference {
            heuristic,
            confidence,
            ..
        } => RClaim::Inference {
            heuristic: heuristic.clone(),
            confidence: *confidence,
        },
        Claim::Attribution {
            source,
            confidence,
            as_of,
            url,
        } => RClaim::Attribution {
            source: source.clone(),
            confidence: *confidence,
            as_of: as_of.clone(),
            url: url.clone(),
        },
    }
}

pub fn normalize(r: &AccountTraceReport) -> RReport {
    RReport {
        seed_amount: r.seed_amount,
        min_amount: r.min_amount,
        seed_from: r.seed_from.clone(),
        seed_transfer_amount: r.seed_transfer_amount,
        leads: r
            .leads
            .iter()
            .map(|l| RLead {
                kind: l.kind.clone(),
                title: l.title.clone(),
                category: l.category,
                address: l.address.clone(),
                via: l.via.clone(),
                tx_hash: l.tx_hash.clone(),
                asset: l.asset.clone(),
                amount: l.amount,
                seed_equivalent: l.seed_equivalent,
                certain: l.certain,
                first_time: l.first_time,
                hops: l.hops,
                confidence: l.confidence,
                claim: match &l.claim {
                    Claim::Fact => RClaim::Fact,
                    Claim::Inference {
                        heuristic,
                        confidence,
                        ..
                    } => RClaim::Inference {
                        heuristic: heuristic.clone(),
                        confidence: *confidence,
                    },
                    c @ Claim::Attribution { .. } => claim(c),
                },
                path: l.path.clone(),
                mixed_in: l.mixed_in.clone(),
                evidence: match &l.claim {
                    Claim::Inference { evidence, .. } => Some(evidence.clone()),
                    _ => None,
                },
                exits: l
                    .bridge_exits
                    .iter()
                    .map(|e| RExit {
                        tx_hash: e.tx_hash.clone(),
                        from: e.from.clone(),
                        bridge: e.bridge.clone(),
                        asset: e.asset.clone(),
                        amount: e.amount,
                        transfer_amount: e.transfer_amount,
                        outcome: match &e.outcome {
                            BridgeOutcome::Recorded {
                                destination,
                                destination_claim,
                                deposit,
                                identical,
                                wrap,
                            } => ROutcome::Recorded {
                                destination: destination.clone(),
                                destination_claim: claim(destination_claim),
                                deposit: (**deposit).clone(),
                                identical: *identical,
                                wrap: wrap.as_deref().cloned(),
                            },
                            BridgeOutcome::Ambiguous { recipients } => ROutcome::Ambiguous {
                                recipients: recipients.clone(),
                            },
                            BridgeOutcome::NotRecorded { reason } => ROutcome::NotRecorded {
                                reason: reason.clone(),
                            },
                        },
                        arrival: e.arrival.clone(),
                    })
                    .collect(),
            })
            .collect(),
        flows: r
            .flows
            .iter()
            .map(|f| RFlow {
                tx_hash: f.tx_hash.clone(),
                hop: f.hop,
                time: f.time,
                from: f.from.clone(),
                to: f.to.clone(),
                asset: f.asset.clone(),
                amount: f.amount,
                transfer_amount: f.transfer_amount,
                seed_equivalent: f.seed_equivalent,
                certain: f.certain,
                role: match f.role {
                    AccountFlowRole::Payment => "payment",
                    AccountFlowRole::Source => "source",
                    AccountFlowRole::Swap => "swap",
                }
                .into(),
                mixed_in: f.mixed_in.clone(),
                swap: f
                    .swap
                    .as_ref()
                    .map(|s| (s.contract.clone(), s.name.clone())),
                note: Note::Is(f.note.clone()),
            })
            .collect(),
        small_branches: r
            .small_branches
            .iter()
            .map(|s| RSmall {
                tx_hash: s.tx_hash.clone(),
                from: s.from.clone(),
                to: s.to.clone(),
                asset: s.asset.clone(),
                amount: s.amount,
                seed_equivalent: s.seed_equivalent,
                hop: s.hop,
                mixed_in: s.mixed_in.clone(),
            })
            .collect(),
        stats: RStats {
            histories: r.stats.histories,
            fees: r.stats.fees,
            below_threshold: r.stats.below_threshold,
            shortfalls: r.stats.shortfalls,
            over_allocated: r.stats.over_allocated,
            budget_exhausted: r.stats.budget_exhausted,
            swaps: r.stats.swaps,
            unlisted_placed: r.stats.unlisted_placed,
            addresses_checked: r.stats.addresses_checked,
        },
        labels_seen: r
            .labels_seen
            .iter()
            .map(|l| RSeen {
                address: l.address.clone(),
                entity: l.entity.clone(),
                category: l.category,
                claim: claim(&l.claim),
            })
            .collect(),
        conserves: r.config.rule != ct_trace::account::AllocationRule::Poison,
    }
}

fn field<T: PartialEq + std::fmt::Debug>(
    out: &mut Vec<String>,
    at: &str,
    reference: &T,
    engine: &T,
) {
    if reference != engine {
        out.push(format!("{at}: reference {reference:?}, engine {engine:?}"));
    }
}

fn lead_diff(out: &mut Vec<String>, at: &str, a: &RLead, b: &RLead) {
    field(out, &format!("{at}.kind"), &a.kind, &b.kind);
    field(out, &format!("{at}.title"), &a.title, &b.title);
    field(out, &format!("{at}.category"), &a.category, &b.category);
    field(out, &format!("{at}.address"), &a.address, &b.address);
    field(out, &format!("{at}.via"), &a.via, &b.via);
    field(out, &format!("{at}.tx_hash"), &a.tx_hash, &b.tx_hash);
    field(out, &format!("{at}.asset"), &a.asset, &b.asset);
    field(out, &format!("{at}.amount"), &a.amount, &b.amount);
    field(
        out,
        &format!("{at}.seed_equivalent"),
        &a.seed_equivalent,
        &b.seed_equivalent,
    );
    field(out, &format!("{at}.certain"), &a.certain, &b.certain);
    field(
        out,
        &format!("{at}.first_time"),
        &a.first_time,
        &b.first_time,
    );
    field(out, &format!("{at}.hops"), &a.hops, &b.hops);
    field(
        out,
        &format!("{at}.confidence"),
        &a.confidence,
        &b.confidence,
    );
    field(out, &format!("{at}.claim"), &a.claim, &b.claim);
    field(out, &format!("{at}.path"), &a.path, &b.path);
    field(out, &format!("{at}.mixed_in"), &a.mixed_in, &b.mixed_in);
    // Evidence only where TRACING.md gives the text (the reference then says it).
    if a.evidence.is_some() {
        field(out, &format!("{at}.evidence"), &a.evidence, &b.evidence);
    }
    if a.exits.len() != b.exits.len() {
        out.push(format!(
            "{at}.exits: reference {} exits, engine {}",
            a.exits.len(),
            b.exits.len()
        ));
    }
    for (i, (x, y)) in a.exits.iter().zip(&b.exits).enumerate() {
        field(out, &format!("{at}.exits[{i}]"), x, y);
    }
}

/// Every difference between the reference's report and the engine's, field by field. Leads,
/// flows and small branches are lists: TRACING.md fixes their order (§4.5 rule 12).
pub fn diff(reference: &RReport, engine: &RReport) -> Vec<String> {
    let mut out = Vec::new();
    let (a, b) = (reference, engine);
    field(&mut out, "seed_amount", &a.seed_amount, &b.seed_amount);
    field(&mut out, "min_amount", &a.min_amount, &b.min_amount);
    field(&mut out, "seed_from", &a.seed_from, &b.seed_from);
    field(
        &mut out,
        "seed_transfer_amount",
        &a.seed_transfer_amount,
        &b.seed_transfer_amount,
    );
    field(&mut out, "stats", &a.stats, &b.stats);
    if a.leads.len() != b.leads.len() {
        out.push(format!(
            "leads: reference {} leads, engine {}",
            a.leads.len(),
            b.leads.len()
        ));
    }
    for (i, (x, y)) in a.leads.iter().zip(&b.leads).enumerate() {
        lead_diff(&mut out, &format!("leads[{i}]"), x, y);
    }
    if a.flows.len() != b.flows.len() {
        out.push(format!(
            "flows: reference {} flows, engine {}",
            a.flows.len(),
            b.flows.len()
        ));
    }
    for (i, (x, y)) in a.flows.iter().zip(&b.flows).enumerate() {
        // A note TRACING.md does not give is not compared.
        let mut y = y.clone();
        if x.note == Note::Unfixed {
            y.note = Note::Unfixed;
        }
        field(&mut out, &format!("flows[{i}]"), x, &y);
    }
    if a.small_branches.len() != b.small_branches.len() {
        out.push(format!(
            "small_branches: reference {}, engine {}",
            a.small_branches.len(),
            b.small_branches.len()
        ));
    }
    for (i, (x, y)) in a.small_branches.iter().zip(&b.small_branches).enumerate() {
        field(&mut out, &format!("small_branches[{i}]"), x, y);
    }
    field(&mut out, "labels_seen", &a.labels_seen, &b.labels_seen);
    if !a.balances() {
        out.push("the reference's accounting does not balance".into());
    }
    if !b.balances() {
        out.push("the engine's accounting does not balance".into());
    }
    out
}
