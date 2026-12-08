//! Bridge arrivals a trace read on the chains deposits went to (ADR-0026), each checked
//! against a source of that chain: the transaction there, its block and time, that it
//! succeeded, and that it brought the amount to the recipient (its own value, or the L2
//! standard bridge's delivery event).

use ct_core::BridgeArrival;
use ct_trace::account::testing::AccountRecording;

use super::facts::FactSource;
use crate::{Finding, Severity, Verification};

fn finding(v: &mut Verification, severity: Severity, a: &BridgeArrival, detail: String) {
    v.findings.push(Finding {
        severity,
        subject: a.tx_hash.clone(),
        detail: format!("arrival on {}: {detail}", a.chain.display_name()),
    });
}

/// Check every arrival in `rec` against the source of its chain among `sources`, adding to
/// `v` (each counts as a transaction checked). An arrival whose chain has no source here is a
/// gap.
pub async fn verify_arrivals(
    rec: &AccountRecording,
    sources: &[&dyn FactSource],
    v: &mut Verification,
) {
    for a in &rec.arrivals {
        let Some(s) = sources.iter().find(|s| s.chain() == a.chain) else {
            let gap = format!(
                "bridge arrivals on {}: not checked (needs your Infura key, which checks them on Infura's node for that chain)",
                a.chain.display_name()
            );
            if !v.gaps.contains(&gap) {
                v.gaps.push(gap);
            }
            continue;
        };
        if !v.sources.iter().any(|n| n == s.name()) {
            v.sources.push(s.name().to_string());
        }
        v.transactions.checked += 1;
        let mut wrong = Vec::new();
        match s.tx(&a.tx_hash, Some(a.block_height)).await {
            Err(e) => {
                v.transactions.unverified += 1;
                finding(v, Severity::Unverified, a, format!("not checked: {e}"));
                continue;
            }
            Ok(None) => wrong.push(format!("{} has no such transaction", s.name())),
            Ok(Some(f)) => {
                if f.block_height != a.block_height {
                    wrong.push(format!(
                        "block {} (source: {})",
                        a.block_height, f.block_height
                    ));
                }
                if f.time.is_some_and(|t| t != a.time) {
                    wrong.push(format!("time {} (source: {:?})", a.time, f.time));
                }
                if !f.success {
                    wrong.push("it failed".into());
                }
                let to = a.recipient.as_str().to_ascii_lowercase();
                let token = a
                    .asset
                    .contract
                    .as_ref()
                    .map(|c| c.as_str().to_ascii_lowercase());
                match a.event_index {
                    None => {
                        let carried = f.moves.iter().any(|m| {
                            m.kind == ct_core::TransferKind::Native
                                && m.to == to
                                && m.token.is_none()
                                && m.amount == a.amount
                        });
                        if token.is_some() || !carried {
                            wrong.push(format!("it does not itself send {} to {to}", a.amount));
                        }
                    }
                    Some(i) => match s.bridge_delivery(&a.tx_hash, i).await {
                        Ok(Some(d)) if d.to == to && d.amount == a.amount && d.token == token => {}
                        Ok(Some(d)) => wrong.push(format!(
                            "log {i} delivers {} of {} to {} (the trace: {} of {} to {to})",
                            d.amount,
                            d.token.as_deref().unwrap_or("ether"),
                            d.to,
                            a.amount,
                            token.as_deref().unwrap_or("ether")
                        )),
                        Ok(None) => wrong.push(format!("log {i} is not a bridge delivery")),
                        Err(e) => {
                            v.transactions.unverified += 1;
                            finding(
                                v,
                                Severity::Unverified,
                                a,
                                format!("delivery not checked: {e}"),
                            );
                            continue;
                        }
                    },
                }
            }
        }
        if wrong.is_empty() {
            v.transactions.agreed += 1;
        } else {
            v.transactions.mismatched += 1;
            finding(v, Severity::Mismatch, a, wrong.join("; "));
        }
    }
}
