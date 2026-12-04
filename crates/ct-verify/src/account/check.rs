//! Checking a recorded Ethereum or Tron trace against second sources (ADR-0015).
//!
//! For every transaction the trace read (as a transaction, or as a transfer or fee in an
//! address's history): its block, time, position, success, sender and fee, and every transfer
//! the trace used must be what each second source says; and every transfer a source sees in
//! it that touches an address whose history the trace read, in the asset it read and within
//! the blocks it read, must be in that history (a history missing a transfer replays wrong).
//! A fact is agreed when at least one second source confirms it and none contradicts it;
//! a fact no source can see stays not verified.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};

use ct_core::{AccountTx, FeePayment, Transfer, TransferKind};
use ct_trace::account::testing::AccountRecording;

use super::facts::{FactSource, TxFacts};
use crate::report::{Finding, Progress, Severity, Tally, Verification};

/// What the trace's data says about one transaction.
#[derive(Default)]
struct Claim<'a> {
    tx: Option<&'a AccountTx>,
    transfers: Vec<&'a Transfer>,
    fees: Vec<&'a FeePayment>,
}

/// A transfer as content: transaction, kind, sender, receiver, token, amount.
type MoveKey = (String, &'static str, String, String, Option<String>, u128);

fn kind_name(k: &TransferKind) -> &'static str {
    match k {
        TransferKind::Native => "native",
        TransferKind::Internal => "internal",
        TransferKind::Token => "token",
    }
}

fn transfer_key(t: &Transfer) -> MoveKey {
    (
        t.tx_hash.clone(),
        kind_name(&t.kind),
        t.from.to_string(),
        t.to.to_string(),
        t.asset.contract.as_ref().map(|c| c.to_string()),
        t.amount.raw,
    )
}

/// An address's history of one asset that the trace read, the blocks it covers, and what
/// it holds: each history is replayed on its own, so each must be complete.
struct History {
    address: String,
    token: Option<String>,
    first: u64,
    /// `None`: read to its end.
    last: Option<u64>,
    items: HashMap<MoveKey, usize>,
    /// Transactions whose fee the history holds (native histories).
    fees: HashSet<String>,
}

impl History {
    fn covers(&self, block: u64) -> bool {
        block >= self.first && self.last.is_none_or(|l| block <= l)
    }

    fn holds(&self, kind: &TransferKind, token: Option<&str>) -> bool {
        match kind {
            TransferKind::Token => self.token.as_deref() == token && token.is_some(),
            _ => self.token.is_none() && token.is_none(),
        }
    }
}

fn histories(rec: &AccountRecording) -> Vec<History> {
    // Pages by (address, token): the lowest and highest block they hold, whether the first
    // page (from the address's first movement) was read, and whether the last page was the
    // end. Histories are read oldest first, page after page.
    type Span = (Option<u64>, Option<u64>, bool, bool);
    let mut by: BTreeMap<(String, String), Span> = BTreeMap::new();
    let mut items: HashMap<(String, String), HashMap<MoveKey, usize>> = HashMap::new();
    let mut fees: HashMap<(String, String), HashSet<String>> = HashMap::new();
    for (key, page) in &rec.history {
        let mut parts = key.splitn(3, '|');
        let (Some(a), Some(t), Some(cursor)) = (parts.next(), parts.next(), parts.next()) else {
            continue;
        };
        let id = (a.to_string(), t.to_string());
        let held = items.entry(id.clone()).or_default();
        for x in &page.transfers {
            *held.entry(transfer_key(x)).or_default() += 1;
        }
        fees.entry(id.clone())
            .or_default()
            .extend(page.fees.iter().map(|f| f.tx_hash.clone()));
        let e = by.entry(id).or_insert((None, None, false, false));
        if cursor.is_empty() {
            e.2 = true;
        }
        let heights = page
            .transfers
            .iter()
            .map(|t| t.block_height)
            .chain(page.fees.iter().map(|f| f.block_height));
        for h in heights {
            e.0 = Some(e.0.map_or(h, |x: u64| x.min(h)));
            e.1 = Some(e.1.map_or(h, |x: u64| x.max(h)));
        }
        if page.next.is_none() {
            e.3 = true;
        }
    }
    by.into_iter()
        .filter_map(|((a, t), (first, last, from_start, ended))| {
            let id = (a.clone(), t.clone());
            Some(History {
                items: items.remove(&id).unwrap_or_default(),
                fees: fees.remove(&id).unwrap_or_default(),
                address: a,
                token: (!t.is_empty()).then_some(t),
                // Read from the address's first movement: it covers everything before.
                first: if from_start { 0 } else { first? },
                // Not read to its end: the last block may continue on the next page.
                last: if ended {
                    None
                } else {
                    Some(last.unwrap_or(0).saturating_sub(1))
                },
            })
        })
        .collect()
}

fn describe(
    kind: &TransferKind,
    from: &str,
    to: &str,
    token: Option<&str>,
    amount: u128,
) -> String {
    let k = kind_name(kind);
    format!(
        "{k} {from} → {to} {amount}{}",
        token.map(|t| format!(" of {t}")).unwrap_or_default()
    )
}

/// How one source's view compares with the claim: contradictions, and which claimed
/// transfers it confirmed.
fn compare(
    hash: &str,
    claim: &Claim<'_>,
    f: &TxFacts,
    histories: &[History],
) -> (Vec<String>, Vec<bool>) {
    let mut wrong = Vec::new();
    let heights = claim
        .transfers
        .iter()
        .map(|t| t.block_height)
        .chain(claim.fees.iter().map(|x| x.block_height))
        .chain(claim.tx.and_then(|t| t.block.as_ref().map(|b| b.height)));
    for h in heights.collect::<BTreeSet<_>>() {
        if h != f.block_height {
            wrong.push(format!("block {h} (source: {})", f.block_height));
        }
    }
    if let Some(time) = f.time {
        let times = claim
            .transfers
            .iter()
            .map(|t| t.time)
            .chain(claim.fees.iter().map(|x| x.time))
            .chain(claim.tx.and_then(|t| t.block.as_ref().map(|b| b.time)));
        for t in times.collect::<BTreeSet<_>>() {
            if t != time {
                wrong.push(format!("time {t} (source: {time})"));
            }
        }
    }
    if let Some(ix) = f.tx_index {
        // 0 means the trace's source did not give a position.
        let positions = claim
            .transfers
            .iter()
            .map(|t| t.tx_index)
            .chain(claim.fees.iter().map(|x| x.tx_index))
            .chain(claim.tx.map(|t| t.tx_index))
            .filter(|p| *p != 0);
        for p in positions.collect::<BTreeSet<_>>() {
            if p != ix {
                wrong.push(format!("position {p} in its block (source: {ix})"));
            }
        }
    }
    if let Some(t) = claim.tx {
        if t.success != f.success {
            wrong.push(format!("success {} (source: {})", t.success, f.success));
        }
        if f.from.as_deref().is_some_and(|x| x != t.from.as_str()) {
            wrong.push(format!(
                "sent by {} (source: {})",
                t.from,
                f.from.as_deref().unwrap_or("?")
            ));
        }
        if f.fee.is_some_and(|fee| fee != t.fee) {
            wrong.push(format!(
                "fee {} (source: {})",
                t.fee,
                f.fee.unwrap_or_default()
            ));
        }
    }
    if !claim.transfers.is_empty() && !f.success {
        wrong.push("moved value, but the transaction failed".into());
    }
    for x in &claim.fees {
        if f.from.as_deref().is_some_and(|s| s != x.payer.as_str()) {
            wrong.push(format!(
                "fee paid by {} (source: sent by {})",
                x.payer,
                f.from.as_deref().unwrap_or("?")
            ));
        }
        if f.fee.is_some_and(|fee| fee != x.amount) {
            wrong.push(format!(
                "fee {} (source: {})",
                x.amount,
                f.fee.unwrap_or_default()
            ));
        }
    }
    // Every claimed transfer of a kind the source sees must be one of its moves.
    let mut used = vec![false; f.moves.len()];
    let mut confirmed = vec![false; claim.transfers.len()];
    for (k, t) in claim.transfers.iter().enumerate() {
        if !f.sees.kind(&t.kind) {
            continue;
        }
        let token = t.asset.contract.as_ref().map(|c| c.as_str());
        let hit = f.moves.iter().enumerate().position(|(j, m)| {
            !used[j]
                && m.kind == t.kind
                && m.from == t.from.as_str()
                && m.to == t.to.as_str()
                && m.token.as_deref() == token
                && m.amount == t.amount.raw
        });
        match hit {
            Some(j) => {
                used[j] = true;
                confirmed[k] = true;
            }
            None => wrong.push(format!(
                "has no {}",
                describe(&t.kind, t.from.as_str(), t.to.as_str(), token, t.amount.raw)
            )),
        }
    }
    // A move touching a history the trace read, inside the blocks it read, must be in that
    // history itself.
    let mut need: BTreeMap<(usize, MoveKey), usize> = BTreeMap::new();
    for m in f.moves.iter().filter(|m| !m.optional && m.amount > 0) {
        for (k, h) in histories.iter().enumerate() {
            if (m.from == h.address || m.to == h.address)
                && h.holds(&m.kind, m.token.as_deref())
                && h.covers(f.block_height)
            {
                let key = (
                    hash.to_string(),
                    kind_name(&m.kind),
                    m.from.clone(),
                    m.to.clone(),
                    m.token.clone(),
                    m.amount,
                );
                *need.entry((k, key)).or_default() += 1;
            }
        }
    }
    for ((k, key), n) in need {
        let h = &histories[k];
        if h.items.get(&key).copied().unwrap_or(0) < n {
            wrong.push(format!(
                "the history of {} read by the trace lacks {}",
                h.address,
                describe(
                    match key.1 {
                        "native" => &TransferKind::Native,
                        "internal" => &TransferKind::Internal,
                        _ => &TransferKind::Token,
                    },
                    &key.2,
                    &key.3,
                    key.4.as_deref(),
                    key.5
                )
            ));
        }
    }
    // And the fee its sender paid, when the trace read the sender's native history.
    if let (Some(from), Some(fee)) = (&f.from, f.fee)
        && fee > 0
    {
        for h in histories {
            if &h.address == from
                && h.token.is_none()
                && h.covers(f.block_height)
                && !h.fees.contains(hash)
            {
                wrong.push(format!(
                    "the native history of {from} read by the trace lacks its fee of {fee}"
                ));
            }
        }
    }
    (wrong, confirmed)
}

/// Check everything a recorded account trace read against `sources` (each a second source,
/// independent of the one the trace used).
pub async fn verify_account_recording(
    rec: &AccountRecording,
    sources: &[&dyn FactSource],
    verified_at: u64,
    progress: &mut (dyn FnMut(Progress) + Send),
) -> Verification {
    let never = AtomicBool::new(false);
    verify_account_recording_stoppable(rec, sources, verified_at, progress, &never).await
}

/// [`verify_account_recording`] that ends early when `stop` is set: what was not checked
/// by then is a gap, so the result does not pass.
pub async fn verify_account_recording_stoppable(
    rec: &AccountRecording,
    sources: &[&dyn FactSource],
    verified_at: u64,
    progress: &mut (dyn FnMut(Progress) + Send),
    stop: &AtomicBool,
) -> Verification {
    let chain = rec.chain.unwrap_or(ct_core::Chain::Ethereum);
    let mut claims: BTreeMap<String, Claim<'_>> = BTreeMap::new();
    for t in rec.txs.values() {
        claims.entry(t.hash.clone()).or_default().tx = Some(t);
    }
    // Per transaction, the transfers already taken: (position, from, to, amount, kind).
    type Taken = BTreeSet<(u32, String, String, u128, String)>;
    let mut seen: HashMap<String, Taken> = HashMap::new();
    for page in rec.history.values() {
        for t in &page.transfers {
            // The same transfer can be in two histories (sender's and receiver's).
            let key = (
                t.index,
                t.from.to_string(),
                t.to.to_string(),
                t.amount.raw,
                format!("{:?}", t.kind),
            );
            if seen.entry(t.tx_hash.clone()).or_default().insert(key) {
                claims
                    .entry(t.tx_hash.clone())
                    .or_default()
                    .transfers
                    .push(t);
            }
        }
        for f in &page.fees {
            let c = claims.entry(f.tx_hash.clone()).or_default();
            if !c.fees.contains(&f) {
                c.fees.push(f);
            }
        }
    }
    // Transfers in a transaction the trace read whole, not already in a history.
    for t in rec.txs.values() {
        for x in &t.transfers {
            let key = (
                x.index,
                x.from.to_string(),
                x.to.to_string(),
                x.amount.raw,
                format!("{:?}", x.kind),
            );
            if seen.entry(t.hash.clone()).or_default().insert(key) {
                claims.entry(t.hash.clone()).or_default().transfers.push(x);
            }
        }
    }
    let histories = histories(rec);
    let total = claims.len() + rec.accounts.len();
    let mut done = 0;
    let mut out = Verification {
        chain,
        sources: sources.iter().map(|s| s.name().to_string()).collect(),
        verified_at,
        trace_tip: None,
        transactions: Tally::default(),
        spends: Tally::default(),
        addresses: Tally::default(),
        findings: Vec::new(),
        gaps: vec![
            "address activity counts (the busy-wallet check) are not cross-checked on account chains yet".into(),
            "transfers of a read history in transactions the trace never saw are not cross-checked yet".into(),
        ],
    };
    let note = |out: &mut Verification, severity, subject: &str, detail: String| {
        out.findings.push(Finding {
            severity,
            subject: subject.to_string(),
            detail,
        });
    };

    let mut stopped = false;
    for (hash, claim) in &claims {
        if stop.load(Ordering::Relaxed) {
            stopped = true;
            break;
        }
        let block = claim
            .transfers
            .first()
            .map(|t| t.block_height)
            .or_else(|| claim.fees.first().map(|f| f.block_height))
            .or_else(|| claim.tx.and_then(|t| t.block.as_ref().map(|b| b.height)));
        let mut agree: Vec<String> = Vec::new();
        let mut contra: Vec<(String, Vec<String>)> = Vec::new();
        let mut unavailable: Vec<String> = Vec::new();
        let mut confirmed = vec![false; claim.transfers.len()];
        for s in sources {
            match s.tx(hash, block).await {
                Ok(Some(f)) => {
                    let (wrong, ok) = compare(hash, claim, &f, &histories);
                    if wrong.is_empty() {
                        agree.push(s.name().to_string());
                        for (c, o) in confirmed.iter_mut().zip(ok) {
                            *c |= o;
                        }
                    } else {
                        contra.push((s.name().to_string(), wrong));
                    }
                }
                Ok(None) => contra.push((s.name().to_string(), vec!["no such transaction".into()])),
                Err(e) => unavailable.push(e.to_string()),
            }
        }
        out.transactions.checked += 1;
        let contra_text = || {
            contra
                .iter()
                .map(|(n, w)| format!("{n}: {}", w.join("; ")))
                .collect::<Vec<_>>()
                .join(" | ")
        };
        if !contra.is_empty() && agree.is_empty() {
            out.transactions.mismatched += 1;
            note(&mut out, Severity::Mismatch, hash, contra_text());
        } else if !contra.is_empty() {
            out.transactions.unverified += 1;
            note(
                &mut out,
                Severity::Unverified,
                hash,
                format!(
                    "the sources disagree: {} agree; {}",
                    agree.join(", "),
                    contra_text()
                ),
            );
        } else if agree.is_empty() {
            out.transactions.unverified += 1;
            note(
                &mut out,
                Severity::Unverified,
                hash,
                format!("no source could check it: {}", unavailable.join("; ")),
            );
        } else if let Some(k) = confirmed.iter().position(|c| !c) {
            let t = claim.transfers[k];
            out.transactions.unverified += 1;
            note(
                &mut out,
                Severity::Unverified,
                hash,
                format!(
                    "no source sees its {} transfers ({})",
                    match t.kind {
                        TransferKind::Native => "native",
                        TransferKind::Internal => "internal",
                        TransferKind::Token => "token",
                    },
                    describe(
                        &t.kind,
                        t.from.as_str(),
                        t.to.as_str(),
                        t.asset.contract.as_ref().map(|c| c.as_str()),
                        t.amount.raw
                    )
                ),
            );
        } else {
            out.transactions.agreed += 1;
        }
        done += 1;
        progress(Progress { done, total });
    }

    for (address, a) in &rec.accounts {
        if stopped || stop.load(Ordering::Relaxed) {
            stopped = true;
            break;
        }
        let mut agree = 0;
        let mut contra = Vec::new();
        let mut unavailable = Vec::new();
        for s in sources {
            match s.is_contract(address).await {
                Ok(c) if c == a.is_contract => agree += 1,
                Ok(c) => contra.push(format!("{}: contract {c}", s.name())),
                Err(ct_providers::ProviderError::Unsupported(_)) => {}
                Err(e) => unavailable.push(e.to_string()),
            }
        }
        out.addresses.checked += 1;
        let what = format!(
            "recorded as {}a contract",
            if a.is_contract { "" } else { "not " }
        );
        if !contra.is_empty() && agree == 0 {
            out.addresses.mismatched += 1;
            note(
                &mut out,
                Severity::Mismatch,
                address,
                format!("{what}; {}", contra.join("; ")),
            );
        } else if !contra.is_empty() {
            out.addresses.unverified += 1;
            note(
                &mut out,
                Severity::Unverified,
                address,
                format!("{what}; the sources disagree: {}", contra.join("; ")),
            );
        } else if agree == 0 {
            out.addresses.unverified += 1;
            note(
                &mut out,
                Severity::Unverified,
                address,
                format!("contract check: {}", unavailable.join("; ")),
            );
        } else {
            out.addresses.agreed += 1;
        }
        done += 1;
        progress(Progress { done, total });
    }
    out.findings.sort_by_key(|f| f.severity);
    if stopped {
        out.gaps.push(format!(
            "stopped by the user after {done} of {total} transactions and addresses"
        ));
    }
    out
}
