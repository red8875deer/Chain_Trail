//! Checking a recorded Bitcoin trace's data against the chain (ADR-0015).
//!
//! - **Transactions** are proved: the raw transaction hashes to its txid, so its content is
//!   the chain's; each input's previous output is read from its own hash-checked transaction;
//!   the Merkle proof leads to the root of a block header whose hash meets its proof-of-work
//!   target; and every source names that block at that height.
//! - **Spends** are proved where the spending transaction was read (its input names the
//!   output), and otherwise confirmed by every source agreeing. "Unspent" can only be agreed:
//!   an output spent since the trace's tip is a note, one spent before it a mismatch.
//! - **Address counts** only grow: recorded counts above what every source reports now are a
//!   mismatch.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use ct_core::{BlockRef, OutputSpend, ScriptType, UtxoTx};
use ct_trace::testing::Recording;

use super::header::{self, Header};
use super::raw::{self, RawTx};
use super::script::{self, Kind};
use super::source::{ProofSource, Spend};
use crate::report::{Finding, Progress, Severity, Tally, Verification};

/// A spend in a block this close to the trace's tip may have happened while the trace ran
/// (it records the tip when it finishes): neither confirmed nor contradicted.
pub const TIP_MARGIN_BLOCKS: u64 = 3;

/// What is known of the chain tip the trace ended at.
#[derive(Clone, Copy)]
struct Tips {
    /// Recorded by the trace.
    exact: Option<u64>,
    /// The highest block its data reads: the tip was at least this.
    floor: Option<u64>,
}

enum Outcome {
    Proved,
    Agreed,
    Wrong(String),
    Unchecked(String),
}

struct Verifier<'a> {
    sources: &'a [&'a dyn ProofSource],
    raw: HashMap<String, Arc<RawTx>>,
    headers: HashMap<String, Header>,
    at_height: HashMap<u64, Result<String, String>>,
    findings: Vec<Finding>,
}

impl Verifier<'_> {
    fn note(&mut self, severity: Severity, subject: impl Into<String>, detail: impl Into<String>) {
        self.findings.push(Finding {
            severity,
            subject: subject.into(),
            detail: detail.into(),
        });
    }

    /// A transaction's bytes, from the first source whose bytes hash to its txid.
    async fn raw(&mut self, txid: &str) -> Result<Arc<RawTx>, String> {
        if let Some(t) = self.raw.get(txid) {
            return Ok(t.clone());
        }
        let mut why = Vec::new();
        for s in self.sources {
            match s.raw_tx(txid).await {
                Ok(bytes) => match raw::parse(&bytes) {
                    Ok(t) if t.txid == txid => {
                        let t = Arc::new(t);
                        self.raw.insert(txid.to_string(), t.clone());
                        return Ok(t);
                    }
                    Ok(t) => why.push(format!(
                        "{} served a transaction that hashes to {}",
                        s.name(),
                        t.txid
                    )),
                    Err(e) => why.push(format!("{}: {e}", s.name())),
                },
                Err(e) => why.push(e.to_string()),
            }
        }
        Err(why.join("; "))
    }

    /// A block header that meets its proof-of-work target and hashes to `hash`.
    async fn header(&mut self, hash: &str) -> Result<Header, String> {
        if let Some(h) = self.headers.get(hash) {
            return Ok(h.clone());
        }
        let mut why = Vec::new();
        for s in self.sources {
            match s.block_header(hash).await {
                Ok(bytes) => match header::parse(&bytes) {
                    Ok(h) if h.hash == hash => {
                        self.headers.insert(hash.to_string(), h.clone());
                        return Ok(h);
                    }
                    Ok(h) => why.push(format!("{} served header {}", s.name(), h.hash)),
                    Err(e) => why.push(format!("{}: {e}", s.name())),
                },
                Err(e) => why.push(e.to_string()),
            }
        }
        Err(why.join("; "))
    }

    /// The block at `height` that every source names.
    async fn block_at(&mut self, height: u64) -> Result<String, String> {
        if let Some(r) = self.at_height.get(&height) {
            return r.clone();
        }
        let mut answers: Vec<(String, String)> = Vec::new();
        let mut result = Ok(String::new());
        for s in self.sources {
            match s.block_hash_at(height).await {
                Ok(h) => answers.push((s.name().to_string(), h)),
                Err(e) => {
                    result = Err(format!("block at height {height}: {e}"));
                    break;
                }
            }
        }
        if result.is_ok() {
            result = if answers.windows(2).all(|w| w[0].1 == w[1].1) && !answers.is_empty() {
                Ok(answers[0].1.clone())
            } else {
                Err(format!(
                    "the sources name different blocks at height {height}: {}",
                    answers
                        .iter()
                        .map(|(n, h)| format!("{n} {h}"))
                        .collect::<Vec<_>>()
                        .join(", ")
                ))
            };
        }
        self.at_height.insert(height, result.clone());
        result
    }

    /// Prove that `txid` is in block `b` of the best chain.
    async fn in_block(&mut self, txid: &str, b: &BlockRef) -> Outcome {
        let hdr = match self.header(&b.hash).await {
            Ok(h) => h,
            Err(e) => return Outcome::Unchecked(format!("block header {}: {e}", b.hash)),
        };
        if hdr.time as u64 != b.time {
            return Outcome::Wrong(format!(
                "block {} has time {} in its header, {} in the trace's data",
                b.hash, hdr.time, b.time
            ));
        }
        let mut why = Vec::new();
        let mut proved = false;
        for s in self.sources {
            match s.merkle_proof(txid).await {
                Ok(p) if p.block_height != b.height => why.push(format!(
                    "{}'s Merkle proof is for height {}",
                    s.name(),
                    p.block_height
                )),
                Ok(p) => match header::merkle_root(txid, &p.merkle, p.pos) {
                    Ok(root) if root == hdr.merkle_root => {
                        proved = true;
                        break;
                    }
                    Ok(_) => why.push(format!(
                        "{}'s Merkle proof does not lead to the root of block {}",
                        s.name(),
                        b.hash
                    )),
                    Err(e) => why.push(format!("{}: {e}", s.name())),
                },
                Err(e) => why.push(e.to_string()),
            }
        }
        if !proved {
            // Where the sources place it now: elsewhere on every source is a mismatch.
            let mut places = Vec::new();
            for s in self.sources {
                if let Ok(at) = s.tx_block(txid).await {
                    places.push((s.name().to_string(), at));
                }
            }
            if places.len() == self.sources.len()
                && places.iter().all(|(_, at)| {
                    at.as_ref()
                        .is_none_or(|(h, hash)| *h != b.height || *hash != b.hash)
                })
            {
                return Outcome::Wrong(format!(
                    "not in block {} (height {}): {}",
                    b.hash,
                    b.height,
                    places
                        .iter()
                        .map(|(n, at)| match at {
                            Some((h, hash)) =>
                                format!("{n} places it in block {hash} (height {h})"),
                            None => format!("{n} has it unconfirmed"),
                        })
                        .collect::<Vec<_>>()
                        .join("; ")
                ));
            }
            return Outcome::Unchecked(why.join("; "));
        }
        match self.block_at(b.height).await {
            Ok(h) if h == b.hash => Outcome::Proved,
            Ok(h) => Outcome::Wrong(format!(
                "block {} is not in the best chain: height {} is block {h} on every source",
                b.hash, b.height
            )),
            Err(e) => Outcome::Unchecked(e),
        }
    }

    /// Compare a transaction as the trace used it with its proved bytes.
    async fn compare(&mut self, t: &UtxoTx, r: &RawTx) -> (Vec<String>, Vec<String>) {
        let mut wrong = Vec::new();
        let mut unchecked = Vec::new();
        if t.version != r.version {
            wrong.push(format!("version {} (chain: {})", t.version, r.version));
        }
        if t.locktime != r.locktime {
            wrong.push(format!("locktime {} (chain: {})", t.locktime, r.locktime));
        }
        if u64::from(t.vsize) != r.vsize() {
            wrong.push(format!("size {} vB (chain: {} vB)", t.vsize, r.vsize()));
        }
        if t.outputs.len() != r.outputs.len() {
            wrong.push(format!(
                "{} outputs (chain: {})",
                t.outputs.len(),
                r.outputs.len()
            ));
        }
        for (k, (o, ro)) in t.outputs.iter().zip(&r.outputs).enumerate() {
            if o.index as usize != k {
                wrong.push(format!("output {k} is numbered {}", o.index));
            }
            if o.value != ro.value {
                wrong.push(format!(
                    "output {k}: {} sats (chain: {})",
                    o.value, ro.value
                ));
            }
            if !o
                .script_pubkey
                .eq_ignore_ascii_case(&hex::encode(&ro.script))
            {
                wrong.push(format!("output {k}: a different script"));
            }
            check_script(
                &format!("output {k}"),
                Some(&o.script_type),
                o.address.as_ref().map(|a| a.as_str()),
                &ro.script,
                &mut wrong,
                &mut unchecked,
            );
        }
        if t.inputs.len() != r.inputs.len() {
            wrong.push(format!(
                "{} inputs (chain: {})",
                t.inputs.len(),
                r.inputs.len()
            ));
        }
        let mut total_in: Option<u64> = Some(0);
        for (k, (i, ri)) in t.inputs.iter().zip(&r.inputs).enumerate() {
            if i.is_coinbase != ri.is_coinbase() {
                wrong.push(format!(
                    "input {k}: coinbase {} (chain: {})",
                    i.is_coinbase,
                    ri.is_coinbase()
                ));
                continue;
            }
            if i.sequence != ri.sequence {
                wrong.push(format!(
                    "input {k}: sequence {} (chain: {})",
                    i.sequence, ri.sequence
                ));
            }
            if ri.is_coinbase() {
                if i.prev_txid.is_some() || i.value != 0 {
                    wrong.push(format!(
                        "input {k}: a coinbase input with a previous output"
                    ));
                }
                continue;
            }
            if i.prev_txid.as_deref() != Some(ri.prev_txid.as_str()) || i.prev_vout != ri.prev_vout
            {
                wrong.push(format!(
                    "input {k} spends {}:{} (chain: {}:{})",
                    i.prev_txid.as_deref().unwrap_or("-"),
                    i.prev_vout,
                    ri.prev_txid,
                    ri.prev_vout
                ));
                total_in = None;
                continue;
            }
            // The previous output, from its own hash-checked transaction.
            let prev = match self.raw(&ri.prev_txid).await {
                Ok(p) => p,
                Err(e) => {
                    unchecked.push(format!("input {k}: its previous transaction: {e}"));
                    total_in = None;
                    continue;
                }
            };
            let Some(po) = prev.outputs.get(ri.prev_vout as usize) else {
                wrong.push(format!(
                    "input {k}: {}:{} does not exist",
                    ri.prev_txid, ri.prev_vout
                ));
                total_in = None;
                continue;
            };
            if i.value != po.value {
                wrong.push(format!("input {k}: {} sats (chain: {})", i.value, po.value));
            }
            total_in = total_in.map(|s| s + po.value);
            check_script(
                &format!("input {k}"),
                i.script_type.as_ref(),
                i.address.as_ref().map(|a| a.as_str()),
                &po.script,
                &mut wrong,
                &mut unchecked,
            );
            if let Some(asm) = &i.witness_script {
                match witness_script(&po.script, &ri.witness).map(script::asm) {
                    Some(Ok(chain)) if chain == *asm => {}
                    Some(Ok(_)) => wrong.push(format!("input {k}: a different witness script")),
                    Some(Err(e)) => unchecked.push(format!("input {k}: witness script: {e}")),
                    None => wrong.push(format!("input {k}: no witness script on chain")),
                }
            }
        }
        let total_out: u64 = r.outputs.iter().map(|o| o.value).sum();
        if r.is_coinbase() {
            if t.fee != 0 {
                wrong.push(format!("fee {} on a coinbase transaction", t.fee));
            }
        } else if let Some(total_in) = total_in {
            match total_in.checked_sub(total_out) {
                Some(fee) if fee == t.fee => {}
                Some(fee) => wrong.push(format!("fee {} sats (chain: {fee})", t.fee)),
                None => wrong.push("pays out more than its inputs".into()),
            }
        }
        (wrong, unchecked)
    }

    async fn check_tx(&mut self, t: &UtxoTx, trace_tip: Option<u64>) -> Outcome {
        let r = match self.raw(&t.txid).await {
            Ok(r) => r,
            Err(e) => return Outcome::Unchecked(format!("transaction not available: {e}")),
        };
        let (wrong, unchecked) = self.compare(t, &r).await;
        if !wrong.is_empty() {
            return Outcome::Wrong(wrong.join("; "));
        }
        if !unchecked.is_empty() {
            return Outcome::Unchecked(unchecked.join("; "));
        }
        match &t.block {
            Some(b) => self.in_block(&t.txid, b).await,
            None => {
                // Unconfirmed when the trace read it: still so, or confirmed after its tip.
                let mut now = None;
                for s in self.sources {
                    if let Ok(at) = s.tx_block(&t.txid).await {
                        now = Some(at);
                        break;
                    }
                }
                match (now, trace_tip) {
                    (Some(Some((h, _))), Some(tip)) if h + TIP_MARGIN_BLOCKS <= tip => {
                        Outcome::Wrong(format!(
                            "unconfirmed in the trace's data, but confirmed in block {h} before its tip {tip}"
                        ))
                    }
                    (Some(Some((h, _))), _) => {
                        self.note(
                            Severity::Note,
                            &t.txid,
                            format!("unconfirmed when traced; confirmed since in block {h}"),
                        );
                        Outcome::Agreed
                    }
                    (Some(None), _) => Outcome::Agreed,
                    (None, _) => Outcome::Unchecked("its status could not be read".into()),
                }
            }
        }
    }

    async fn check_spend(
        &mut self,
        txid: &str,
        vout: usize,
        claimed: &OutputSpend,
        now: &Spend,
        recorded: &BTreeMap<String, UtxoTx>,
        tips: Tips,
    ) -> Outcome {
        let (trace_tip, floor) = (tips.exact, tips.floor);
        match (claimed.spent, now.spent) {
            (true, true) => {
                if claimed.spending_txid != now.txid || claimed.spending_vin != now.vin {
                    let what = format!(
                        "spent by {}:{} in the trace's data, by {}:{} on chain",
                        claimed.spending_txid.as_deref().unwrap_or("?"),
                        claimed.spending_vin.map_or("?".into(), |v| v.to_string()),
                        now.txid.as_deref().unwrap_or("?"),
                        now.vin.map_or("?".into(), |v| v.to_string())
                    );
                    return if claimed.block.is_none() {
                        self.note(Severity::Note, format!("{txid}:{vout}"), format!("an unconfirmed spend was replaced: {what}"));
                        Outcome::Agreed
                    } else {
                        Outcome::Wrong(what)
                    };
                }
                if let Some(b) = &claimed.block
                    && now.block_height != Some(b.height)
                {
                    return Outcome::Wrong(format!(
                        "spent in block {} per the trace's data, {} on chain",
                        b.height,
                        now.block_height.map_or("unconfirmed".into(), |h| h.to_string())
                    ));
                }
                // Proved when the spending transaction was read: its input names this output.
                let spender = claimed.spending_txid.clone().unwrap_or_default();
                if recorded.contains_key(&spender)
                    && let (Ok(s), Some(vin)) = (self.raw(&spender).await, claimed.spending_vin)
                {
                    return match s.inputs.get(vin as usize) {
                        Some(i) if i.prev_txid == txid && i.prev_vout as usize == vout => Outcome::Proved,
                        _ => Outcome::Wrong(format!("{spender} input {vin} does not spend {txid}:{vout}")),
                    };
                }
                Outcome::Agreed
            }
            (true, false) if claimed.block.is_none() => {
                self.note(
                    Severity::Note,
                    format!("{txid}:{vout}"),
                    "an unconfirmed spend in the trace's data has since been dropped",
                );
                Outcome::Agreed
            }
            (true, false) => Outcome::Wrong("spent in the trace's data, unspent on chain".into()),
            (false, true) => match (trace_tip, now.block_height) {
                (Some(tip), Some(h)) if h + TIP_MARGIN_BLOCKS <= tip => Outcome::Wrong(format!(
                    "unspent in the trace's data, but spent in block {h}, before its tip {tip}"
                )),
                (Some(tip), Some(h)) if h <= tip => Outcome::Unchecked(format!(
                    "spent in block {h}, within {TIP_MARGIN_BLOCKS} blocks of the trace's tip {tip}: it may have happened while the trace ran"
                )),
                (Some(_), h) => {
                    self.note(
                        Severity::Note,
                        format!("{txid}:{vout}"),
                        match h {
                            Some(h) => format!("unspent when traced; spent since, in block {h}"),
                            None => "unspent when traced; spent since (not yet confirmed)".into(),
                        },
                    );
                    Outcome::Agreed
                }
                // No tip recorded: the highest block in the recording is a lower bound of it.
                (None, Some(h)) if floor.is_some_and(|f| h + TIP_MARGIN_BLOCKS <= f) => {
                    Outcome::Wrong(format!(
                        "unspent in the trace's data, but spent in block {h}, before blocks the same trace read (up to {})",
                        floor.unwrap_or_default()
                    ))
                }
                (None, _) => Outcome::Unchecked(
                    "spent now, and the trace did not record its tip: whether it was spent then cannot be told".into(),
                ),
            },
            (false, false) => Outcome::Agreed,
        }
    }
}

/// Whether the script type and address the trace used are those of the script.
/// The script an input's witness runs: a P2WSH (or P2SH-wrapped) spend's last item; a taproot
/// script-path spend's tapscript, the item before the control block (BIP 341: an annex, a
/// last item starting 0x50 when there are two or more, comes off first). A taproot key-path
/// spend has none.
fn witness_script<'a>(prev_script: &[u8], witness: &'a [Vec<u8>]) -> Option<&'a [u8]> {
    if script::classify(prev_script) != Kind::P2tr {
        return witness.last().map(Vec::as_slice);
    }
    let items = match witness {
        [rest @ .., annex] if !rest.is_empty() && annex.first() == Some(&0x50) => rest,
        all => all,
    };
    match items {
        [.., tapscript, _control] => Some(tapscript),
        _ => None,
    }
}

fn check_script(
    what: &str,
    claimed_type: Option<&ScriptType>,
    claimed_address: Option<&str>,
    s: &[u8],
    wrong: &mut Vec<String>,
    unchecked: &mut Vec<String>,
) {
    let kind = script::classify(s);
    if let Some(t) = claimed_type {
        let same = matches!(
            (t, &kind),
            (ScriptType::P2pk, Kind::P2pk)
                | (ScriptType::P2pkh, Kind::P2pkh(_))
                | (ScriptType::P2sh, Kind::P2sh(_))
                | (ScriptType::P2wpkh, Kind::P2wpkh)
                | (ScriptType::P2wsh, Kind::P2wsh)
                | (ScriptType::P2tr, Kind::P2tr)
                | (ScriptType::Multisig, Kind::Multisig)
                | (ScriptType::OpReturn, Kind::OpReturn)
                | (ScriptType::Other(_), Kind::WitnessOther | Kind::Other)
        );
        if !same {
            wrong.push(format!("{what}: script type {t:?} (chain: {kind:?})"));
        }
    }
    match (claimed_address, script::address(s)) {
        (Some(a), Some(c)) if a == c => {}
        (None, None) => {}
        (None, Some(c)) if kind == Kind::WitnessOther => unchecked.push(format!(
            "{what}: pays {c}, an address type the app does not read"
        )),
        (a, c) => wrong.push(format!(
            "{what}: address {} (chain: {})",
            a.unwrap_or("none"),
            c.as_deref().unwrap_or("none")
        )),
    }
}

fn record(tally: &mut Tally, v: &mut Verifier<'_>, subject: String, outcome: Outcome) {
    tally.checked += 1;
    match outcome {
        Outcome::Proved => tally.proved += 1,
        Outcome::Agreed => tally.agreed += 1,
        Outcome::Wrong(d) => {
            tally.mismatched += 1;
            v.note(Severity::Mismatch, subject, d);
        }
        Outcome::Unchecked(d) => {
            tally.unverified += 1;
            v.note(Severity::Unverified, subject, d);
        }
    }
}

/// Check everything a recorded trace read: its transactions, the spends it followed or saw
/// unspent, and the address counts its service checks used. `trace_tip` is the chain tip
/// the trace recorded. Every source is asked where agreement is the check, so give at least
/// two independent ones.
pub async fn verify_recording(
    rec: &Recording,
    trace_tip: Option<u64>,
    sources: &[&dyn ProofSource],
    verified_at: u64,
    progress: &mut (dyn FnMut(Progress) + Send),
) -> Verification {
    let never = AtomicBool::new(false);
    verify_recording_stoppable(rec, trace_tip, sources, verified_at, progress, &never).await
}

/// [`verify_recording`] that ends early when `stop` is set: what was not checked by then is
/// a gap, so the result does not pass.
pub async fn verify_recording_stoppable(
    rec: &Recording,
    trace_tip: Option<u64>,
    sources: &[&dyn ProofSource],
    verified_at: u64,
    progress: &mut (dyn FnMut(Progress) + Send),
    stop: &AtomicBool,
) -> Verification {
    let mut v = Verifier {
        sources,
        raw: HashMap::new(),
        headers: HashMap::new(),
        at_height: HashMap::new(),
        findings: Vec::new(),
    };
    let total = rec.txs.len() + rec.outspends.len() + rec.summaries.len();
    // The highest block the recording read: the trace's tip was at least this.
    let floor = rec
        .txs
        .values()
        .filter_map(|t| t.block.as_ref().map(|b| b.height))
        .chain(
            rec.outspends
                .values()
                .flatten()
                .filter_map(|s| s.block.as_ref().map(|b| b.height)),
        )
        .max();
    let tips = Tips {
        exact: trace_tip,
        floor,
    };
    let mut done = 0;
    let mut out = Verification {
        chain: ct_core::Chain::Bitcoin,
        sources: sources.iter().map(|s| s.name().to_string()).collect(),
        verified_at,
        trace_tip,
        transactions: Tally::default(),
        spends: Tally::default(),
        addresses: Tally::default(),
        histories: Tally::default(),
        findings: Vec::new(),
        gaps: Vec::new(),
    };

    // The trace's tip cannot be past the chain's.
    if let Some(tip) = trace_tip {
        let mut tips = Vec::new();
        for s in sources {
            if let Ok(t) = s.tip_height().await {
                tips.push(t);
            }
        }
        if !tips.is_empty() && tips.iter().all(|t| *t < tip) {
            v.note(
                Severity::Mismatch,
                "chain tip",
                format!("the trace recorded tip {tip}, above every source's ({tips:?})"),
            );
        }
    }

    let mut stopped = false;
    for (txid, t) in &rec.txs {
        if stop.load(Ordering::Relaxed) {
            stopped = true;
            break;
        }
        let o = if *txid != t.txid {
            Outcome::Wrong(format!(
                "recorded under {txid} but its data is for {}",
                t.txid
            ))
        } else {
            v.check_tx(t, trace_tip).await
        };
        record(&mut out.transactions, &mut v, txid.clone(), o);
        done += 1;
        progress(Progress { done, total });
    }

    for (txid, claimed) in &rec.outspends {
        if stopped || stop.load(Ordering::Relaxed) {
            stopped = true;
            break;
        }
        let mut now: Vec<Vec<Spend>> = Vec::new();
        let mut failed = None;
        for s in sources {
            match s.outspends(txid).await {
                Ok(x) if x.len() == claimed.len() => now.push(x),
                Ok(x) => {
                    failed = Some(format!(
                        "{} lists {} outputs, the trace's data {}",
                        s.name(),
                        x.len(),
                        claimed.len()
                    ))
                }
                Err(e) => failed = Some(e.to_string()),
            }
        }
        for (vout, c) in claimed.iter().enumerate() {
            let subject = format!("{txid}:{vout}");
            let outcome = if let Some(e) = &failed {
                Outcome::Unchecked(format!("spend status: {e}"))
            } else {
                let views: Vec<&Spend> = now.iter().map(|x| &x[vout]).collect();
                if views.windows(2).any(|w| {
                    (w[0].spent, &w[0].txid, w[0].vin) != (w[1].spent, &w[1].txid, w[1].vin)
                }) {
                    Outcome::Unchecked("the sources disagree on where it went".into())
                } else {
                    let n = views[0].clone();
                    v.check_spend(txid, vout, c, &n, &rec.txs, tips).await
                }
            };
            record(&mut out.spends, &mut v, subject, outcome);
        }
        done += 1;
        progress(Progress { done, total });
    }

    for (address, s) in &rec.summaries {
        if stopped || stop.load(Ordering::Relaxed) {
            stopped = true;
            break;
        }
        let mut now = Vec::new();
        let mut failed = None;
        for src in sources {
            match src.address_counts(address).await {
                Ok(c) => now.push((src.name().to_string(), c)),
                Err(e) => failed = Some(e.to_string()),
            }
        }
        let above = |c: &super::source::Counts| {
            s.tx_count > c.tx_count
                || s.received_outputs > c.funded_txo_count
                || s.spent_outputs > c.spent_txo_count
        };
        let outcome = match failed {
            Some(e) => Outcome::Unchecked(format!("activity counts: {e}")),
            None if now.iter().all(|(_, c)| above(c)) => Outcome::Wrong(format!(
                "recorded {} transactions, {} outputs received, {} spent: more than the chain has now ({})",
                s.tx_count,
                s.received_outputs,
                s.spent_outputs,
                now.iter()
                    .map(|(n, c)| format!(
                        "{n}: {}, {}, {}",
                        c.tx_count, c.funded_txo_count, c.spent_txo_count
                    ))
                    .collect::<Vec<_>>()
                    .join("; ")
            )),
            None if now.iter().any(|(_, c)| above(c)) => {
                Outcome::Unchecked("the sources disagree on its activity counts".into())
            }
            None => Outcome::Agreed,
        };
        record(&mut out.addresses, &mut v, address.clone(), outcome);
        done += 1;
        progress(Progress { done, total });
    }

    out.findings = v.findings;
    out.findings.sort_by_key(|f| f.severity);
    if stopped {
        out.gaps.push(format!(
            "stopped by the user after {done} of {total} transactions, spend lists and addresses"
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn h(s: &str) -> Vec<u8> {
        hex::decode(s).unwrap()
    }

    /// Input 0 of 00dd2ec84d80db26df41a6b58979966fa03f6797fa890f6a543981fdf7ac9bc3 (block
    /// 927,495), a taproot script-path spend (an inscription's reveal): signature, tapscript,
    /// control block.
    const P2TR: &str = "512007b012b81da0eed50eae26f03f2c11a0bfd2a1a93fd52e28f3c93c9e189637d7";
    const SIG: &str = "cf3800aec8862f4cffbac6a56c57a499eff813b9e96e17de3de9719515c308507e85dda48a53584158705a220bea81c0a9063d06957706e60ec5c1bc660329fc";
    const TAPSCRIPT: &str = "20117f692257b2331233b5705ce9c682be8719ff1b2b64cbca290bd6faeb54423eac064a38e7168801750063036f7264010118746578742f706c61696e3b636861727365743d7574662d3800357b2270223a226272632d3230222c226f70223a226d696e74222c227469636b223a2262666679222c22616d74223a2231303030227d68";
    const CONTROL: &str = "c1117f692257b2331233b5705ce9c682be8719ff1b2b64cbca290bd6faeb54423e";

    #[test]
    fn a_taproot_script_path_runs_the_item_before_its_control_block() {
        let w = vec![h(SIG), h(TAPSCRIPT), h(CONTROL)];
        let s = witness_script(&h(P2TR), &w).unwrap();
        assert_eq!(s, h(TAPSCRIPT).as_slice());
        // As Esplora gives it (`inner_witnessscript_asm`).
        assert!(
            script::asm(s)
                .unwrap()
                .starts_with("OP_PUSHBYTES_32 117f692257b2331233b5705ce9c682be8719ff1b2b64cbca290bd6faeb54423e OP_CHECKSIG")
        );
        // With an annex last, the same.
        let mut annexed = w.clone();
        annexed.push(vec![0x50, 1, 2]);
        assert_eq!(witness_script(&h(P2TR), &annexed), Some(s));
        // A key-path spend (a signature, perhaps an annex) runs no script.
        assert_eq!(witness_script(&h(P2TR), &[h(SIG)]), None);
        assert_eq!(witness_script(&h(P2TR), &[h(SIG), vec![0x50]]), None);
        // P2WSH: the last item.
        let p2wsh = h("0020701a8d401c84fb13e6baf169d59684e17abd9fa216c8cc5b9fc63d622ff8c58d");
        assert_eq!(witness_script(&p2wsh, &w), Some(h(CONTROL).as_slice()));
    }
}
