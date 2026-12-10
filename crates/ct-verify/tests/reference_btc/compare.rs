//! The exact comparison of the engine's report with the reference's (ADR-0035 A.8): every
//! field TRACING.md makes a rule, no tolerance. Evidence texts and edge notes are explanations,
//! not rules (§2 "Exact rules"), and TRACING.md gives none of their texts for Bitcoin, so only
//! what it says of them is compared: whether an edge has a note where §2 "Flows" says what the
//! note is (an ordinary transaction's edges: "the channel close, else the verdict's note, else
//! its shape when it has one", none otherwise), and that a lead's evidence names the
//! transactions §2 and §6 say it names (the mixing transaction; the first unconfirmed one on
//! its path; for funds at rest in an unconfirmed coin also the coin's own, exactly once when
//! it is the first). Leads, flows and small branches have an order TRACING.md fixes (largest first,
//! then fewer hops, then as made; flows as they arise), so they are compared as lists, each
//! engine entry against the reference's entry at the same place.

use ct_core::Claim;
use ct_trace::{Flow, FlowRole, Lead, SmallBranch, TraceReport};
use serde_json::{Value, json};

use super::reference::{COUNTED, NOTE_ANY};

fn claim(c: &Claim) -> Value {
    match c {
        Claim::Fact => json!("fact"),
        Claim::Inference {
            heuristic,
            confidence,
            ..
        } => json!(["inference", heuristic, confidence]),
        Claim::Attribution {
            source, confidence, ..
        } => json!(["attribution", source, confidence]),
    }
}

/// A lead; `rule` is the reference's lead at the same place, whose evidence lists the
/// transactions the evidence must name, once per naming; a txid marked [`COUNTED`] must be
/// named exactly as many times as the reference lists it (counted in the evidence text).
pub fn lead(l: &Lead, rule: Option<&Lead>) -> Value {
    let evidence = |c: &Claim| match c {
        Claim::Inference { evidence, .. } => evidence.join("\n"),
        Claim::Fact | Claim::Attribution { .. } => String::new(),
    };
    let text = evidence(&l.claim);
    let named: Vec<String> = match rule.map(|r| &r.claim) {
        Some(Claim::Inference { evidence, .. }) => evidence
            .iter()
            .filter_map(|name| match name.strip_suffix(COUNTED) {
                Some(txid) => {
                    let n = text.matches(txid).count();
                    (n > 0).then(|| format!("{txid} named {n} time(s)"))
                }
                None => text.contains(name.as_str()).then(|| name.clone()),
            })
            .collect(),
        _ => Vec::new(),
    };
    json!({
        "kind": l.kind,
        "title": l.title,
        "category": l.category,
        "address": l.address.as_ref().map(|a| a.to_string()),
        "via": l.via.as_ref().map(|a| a.to_string()),
        "txid": l.txid,
        "vout": l.vout,
        "mixed_in": l.mixed_in,
        "amount": l.amount,
        "first_time": l.first_time,
        "hops": l.hops,
        "confidence": l.confidence,
        "claim": claim(&l.claim),
        "evidence names": named,
        "path": l.path,
    })
}

/// A flow; `rule` is the reference's flow at the same place, which says whether its note is
/// compared.
pub fn flow(f: &Flow, rule: Option<&Flow>) -> Value {
    let note = match rule.and_then(|r| r.note.as_deref()) {
        Some(NOTE_ANY) => json!("not compared"),
        _ => json!(f.note.is_some()),
    };
    json!({
        "txid": f.txid,
        "hop": f.hop,
        "time": f.time,
        "from": f.from.as_ref().map(|a| a.to_string()),
        "to": f.to.as_ref().map(|a| a.to_string()),
        "from_coin": f.from_coin,
        "to_coin": f.to_coin,
        "mixed_in": f.mixed_in,
        "amount": f.amount,
        "role": role(&f.role),
        "peel": f.peel,
        "note": note,
    })
}

/// A flow's role and, for change, its confidence. What picked a change output (the engine's
/// `evidence` on the role, shown by the app's "Why am I seeing this?") is an explanation like
/// the other evidence texts: TRACING.md gives none of its texts, so it is not compared, and the
/// reference leaves it empty.
fn role(r: &FlowRole) -> Value {
    match r {
        FlowRole::Change { confidence, .. } => {
            json!({ "role": "change", "confidence": confidence })
        }
        other => json!(other),
    }
}

pub fn small(s: &SmallBranch) -> Value {
    json!({
        "txid": s.txid,
        "vout": s.vout,
        "address": s.address.as_ref().map(|a| a.to_string()),
        "amount": s.amount,
        "hop": s.hop,
        "mixed_in": s.mixed_in,
    })
}

/// The report as the fields compared.
pub fn view(r: &TraceReport) -> Value {
    view_against(r, r)
}

/// The report as the fields compared, the notes and evidence as `reference` says to compare
/// them.
fn view_against(r: &TraceReport, reference: &TraceReport) -> Value {
    json!({
        "direction": r.direction,
        "seed": r.seed,
        "seed_amount": r.seed_amount,
        "seed_outputs": r.seed_outputs.iter().map(|o| json!({
            "txid": o.txid, "vout": o.vout, "address": o.address.as_ref().map(|a| a.to_string()),
            "amount": o.amount, "time": o.time, "traced": o.traced,
        })).collect::<Vec<_>>(),
        "allocation": r.allocation,
        "min_amount": r.min_amount,
        "config": serde_json::to_value(&r.config).unwrap(),
        "labels_seen": r.labels_seen.len(),
        "stats": {
            "txs_examined": r.stats.txs_examined,
            "addresses_checked": r.stats.addresses_checked,
            "fees": r.stats.fees,
            "below_threshold": r.stats.below_threshold,
            "peel_steps": r.stats.peel_steps,
            "budget_exhausted": r.stats.budget_exhausted,
            "address_checks_failed": r.stats.address_checks_failed,
            "address_checks_skipped": r.stats.address_checks_skipped,
            "start_input_checks_failed": r.stats.start_input_checks_failed,
            "chain_txs": r.stats.chain_txs,
        },
        "balances": r.accounted() == r.seed_amount,
        "leads": r.leads.iter().enumerate()
            .map(|(i, l)| lead(l, reference.leads.get(i)))
            .collect::<Vec<_>>(),
        "flows": r.flows.iter().enumerate()
            .map(|(i, f)| flow(f, reference.flows.get(i)))
            .collect::<Vec<_>>(),
        "small_branches": r.small_branches.iter().map(small).collect::<Vec<_>>(),
    })
}

/// Every difference (engine vs. reference), as `path: engine … reference …` lines.
pub fn differences(engine: &TraceReport, reference: &TraceReport) -> Vec<String> {
    let mut out = Vec::new();
    diff(
        &view_against(engine, reference),
        &view(reference),
        String::new(),
        &mut out,
    );
    out
}

fn diff(a: &Value, b: &Value, at: String, out: &mut Vec<String>) {
    match (a, b) {
        (Value::Object(x), Value::Object(y)) => {
            for k in x.keys() {
                match y.get(k) {
                    Some(q) => diff(&x[k], q, format!("{at}.{k}"), out),
                    None => out.push(format!("{at}.{k}: only in the engine's")),
                }
            }
            for k in y.keys().filter(|k| !x.contains_key(*k)) {
                out.push(format!("{at}.{k}: only in the reference's"));
            }
        }
        (Value::Array(x), Value::Array(y)) if x.len() == y.len() => {
            for (i, (p, q)) in x.iter().zip(y).enumerate() {
                diff(p, q, format!("{at}[{i}]"), out);
            }
        }
        (Value::Array(x), Value::Array(y)) => {
            out.push(format!(
                "{at}: {} entries in the engine's, {} in the reference's",
                x.len(),
                y.len()
            ));
            // The entries each has that the other lacks, to show what differs.
            for p in x.iter().filter(|p| !y.contains(p)).take(6) {
                out.push(format!("{at}: engine only: {p}"));
            }
            for q in y.iter().filter(|q| !x.contains(q)).take(6) {
                out.push(format!("{at}: reference only: {q}"));
            }
        }
        _ if a == b => {}
        _ => out.push(format!("{at}: engine {a}, reference {b}")),
    }
}
