//! Checking a recorded Ethereum or Tron trace against second sources (ADR-0015).
//!
//! For every transaction the trace read (as a transaction, or as a transfer or fee in an
//! address's history): its block, time, position, success, sender and fee, and every transfer
//! the trace used must be what each second source says; and every transfer a source sees in
//! it that touches an address whose history the trace read, in the asset it read and within
//! the blocks it read, must be in that history (a history missing a transfer replays wrong).
//! A fact is agreed when at least one second source confirms it and none contradicts it;
//! a fact no source can see stays not verified. The native coin a history states moved
//! between its address and something that is not an address (a Tron Bancor exchange,
//! ADR-0039) is checked the same way: each such movement must be what a source reads in its
//! transaction, and each one a source reads must be in the history.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};

use ct_core::{AccountTx, FeePayment, Transfer, TransferKind, UnaddressedNative};
use ct_heuristics::account::{ACCOUNT_SERVICE_HIGH, ACCOUNT_SERVICE_MEDIUM, contract_wallet};
use ct_trace::account::testing::AccountRecording;

use super::facts::{
    Activity, DepositFact, FactSource, HistoryFacts, Move, Span, TxFacts, UnaddressedFact,
};
use crate::report::{Finding, Progress, Severity, Tally, Verification};

/// What the trace's data says about one transaction.
#[derive(Default)]
struct Claim<'a> {
    tx: Option<&'a AccountTx>,
    transfers: Vec<&'a Transfer>,
    fees: Vec<&'a FeePayment>,
    /// Native movements without an address on the other side (ADR-0039), with the address
    /// whose history states them.
    unaddressed: Vec<(&'a str, &'a UnaddressedNative)>,
}

fn unaddressed_fact(address: &str, u: &UnaddressedNative) -> UnaddressedFact {
    UnaddressedFact {
        owner: address.to_string(),
        inflow: u.inflow,
        amount: u.amount,
    }
}

fn describe_unaddressed(u: &UnaddressedFact) -> String {
    format!(
        "{} of the native coin {} {} through something that is not an address",
        u.amount,
        if u.inflow { "to" } else { "from" },
        u.owner
    )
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
/// Ether found by the balance between two blocks (both included), net: in, less out.
type Unlisted = (u64, u64, i128);
/// A native movement without an address on the other side (ADR-0039): transaction, into the
/// address, amount.
type Stated = (String, bool, u128);

struct History {
    address: String,
    token: Option<String>,
    first: u64,
    /// `None`: read to its end.
    last: Option<u64>,
    items: HashMap<MoveKey, usize>,
    /// Transactions whose fee the history holds (native histories).
    fees: HashSet<String>,
    /// The fees it holds, by transaction (native histories).
    fee_amounts: HashMap<String, u128>,
    /// Ether the reader found by the balance but no list showed (rollups, ADR-0026): the
    /// blocks it changed within, and the amount, net (in, less out).
    unlisted: Vec<Unlisted>,
    /// The block of each transaction it holds a movement or fee of.
    blocks: HashMap<String, u64>,
    /// Native movements without an address on the other side it states (ADR-0039).
    unaddressed: HashSet<Stated>,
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
    type PageSpan = (Option<u64>, Option<u64>, bool, bool);
    let mut by: BTreeMap<(String, String), PageSpan> = BTreeMap::new();
    let mut items: HashMap<(String, String), HashMap<MoveKey, usize>> = HashMap::new();
    let mut fees: HashMap<(String, String), HashSet<String>> = HashMap::new();
    let mut fee_amounts: HashMap<(String, String), HashMap<String, u128>> = HashMap::new();
    let mut unlisted: HashMap<(String, String), Vec<Unlisted>> = HashMap::new();
    let mut blocks: HashMap<(String, String), HashMap<String, u64>> = HashMap::new();
    let mut unaddressed: HashMap<(String, String), HashSet<Stated>> = HashMap::new();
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
        fee_amounts
            .entry(id.clone())
            .or_default()
            .extend(page.fees.iter().map(|f| (f.tx_hash.clone(), f.amount)));
        for u in &page.unlisted {
            let x = u.amount as i128;
            unlisted.entry(id.clone()).or_default().push((
                u.from_block,
                u.to_block,
                if u.inflow { x } else { -x },
            ));
        }
        unaddressed.entry(id.clone()).or_default().extend(
            page.unaddressed
                .iter()
                .map(|u| (u.tx_hash.clone(), u.inflow, u.amount)),
        );
        blocks.entry(id.clone()).or_default().extend(
            page.transfers
                .iter()
                .map(|t| (t.tx_hash.clone(), t.block_height))
                .chain(
                    page.fees
                        .iter()
                        .map(|f| (f.tx_hash.clone(), f.block_height)),
                ),
        );
        let e = by.entry(id).or_insert((None, None, false, false));
        if cursor.is_empty() {
            e.2 = true;
        }
        let heights = page
            .transfers
            .iter()
            .map(|t| t.block_height)
            .chain(page.fees.iter().map(|f| f.block_height))
            .chain(
                page.unlisted
                    .iter()
                    .flat_map(|u| [u.from_block, u.to_block]),
            )
            .chain(page.unaddressed.iter().map(|u| u.block_height));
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
                fee_amounts: fee_amounts.remove(&id).unwrap_or_default(),
                unlisted: unlisted.remove(&id).unwrap_or_default(),
                blocks: blocks.remove(&id).unwrap_or_default(),
                unaddressed: unaddressed.remove(&id).unwrap_or_default(),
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

/// A deposit the trace read, in the form a source gives it.
fn deposit_fact(d: &ct_core::BridgeDeposit) -> DepositFact {
    let lower = |a: &ct_core::Address| a.as_str().to_ascii_lowercase();
    DepositFact {
        index: d.index,
        contract: lower(&d.contract),
        relay: d.relay.as_ref().map(lower),
        depositor: d.depositor.as_ref().map(lower),
        recipient: d.recipient.to_ascii_lowercase(),
        token: d.token.as_ref().map(lower),
        remote_token: d.remote_token.as_ref().map(|t| t.to_ascii_lowercase()),
        amount: d.amount,
        fee: d.fee.stated,
        fee_unstated: d.fee.unstated,
        refund_to: d.fee.refund_to.as_ref().map(|r| r.to_ascii_lowercase()),
        withdrawal: d.withdrawal.as_ref().map(withdrawal_fact),
        chain_id: d.to_chain.as_ref().map(|c| c.id),
        chain_contract: d
            .to_chain
            .as_ref()
            .and_then(|c| c.contract.as_ref())
            .map(lower),
        asks_swap: d.protocol == ct_core::BridgeProtocol::SynapseAndSwap,
        swap: d.swap.as_ref().map(|s| super::facts::SwapFact {
            indexes: s.indexes,
            min_out: s.min_out.clone(),
            deadline: s.deadline.clone(),
        }),
        wormhole_numbering: d
            .to_chain
            .as_ref()
            .is_some_and(|c| c.numbering == ct_core::ChainNumbering::Wormhole),
        wormhole: d.wormhole.as_ref().map(|w| super::facts::WormholeFact {
            sequence: w.sequence,
            with_payload: d.protocol == ct_core::BridgeProtocol::WormholeWithPayload,
            amount: w.amount,
            fee: w.fee,
            decimals: w.decimals,
            origin: w
                .origin
                .as_ref()
                .map(|o| (o.chain, o.address.to_ascii_lowercase())),
            payload: w
                .payload
                .as_ref()
                .map(|p| (p.len, p.keccak.to_ascii_lowercase())),
            message_fee: w.message_fee,
        }),
    }
}

pub(crate) fn withdrawal_fact(w: &ct_core::WithdrawalRef) -> super::facts::WithdrawalFact {
    super::facts::WithdrawalFact {
        contract: w.contract.to_ascii_lowercase(),
        id: w.id.to_ascii_lowercase(),
        message: w.message.as_ref().map(|m| m.to_ascii_lowercase()),
    }
}

fn describe_deposit(d: &DepositFact) -> String {
    let what = match &d.withdrawal {
        Some(w) => format!(
            "a withdrawal (known on Ethereum to {} as {})",
            w.contract, w.id
        ),
        None => "a bridge deposit".into(),
    };
    let fee = match (d.fee, d.fee_unstated) {
        (Some(f), _) => format!(
            " (and a fee of {f}{})",
            d.refund_to
                .as_ref()
                .map(|r| format!(", unused refunded to {r}"))
                .unwrap_or_default()
        ),
        (None, true) => " (and a fee it does not state)".into(),
        (None, false) => String::new(),
    };
    let chain = match (d.chain_id, &d.chain_contract) {
        (Some(id), Some(c)) => format!(" into chain {id} (whose contract {c} names the recipient)"),
        (Some(id), None) => format!(" into chain {id}"),
        _ => String::new(),
    };
    let by = d
        .depositor
        .as_ref()
        .map(|a| format!(" by {a}"))
        .unwrap_or_else(|| " (no depositor named)".into());
    let chain = match &d.wormhole {
        Some(w) => format!(
            "{} in Wormhole's numbering; Wormhole message {}{}: {} and {} in its units at {} \
             decimals{}{}, the core's message fee {}",
            chain,
            w.sequence,
            if w.with_payload { " with payload" } else { "" },
            w.amount,
            w.fee,
            w.decimals,
            w.origin
                .as_ref()
                .map(|(c, a)| format!(", wrapped from chain {c} token {a}"))
                .unwrap_or_default(),
            w.payload
                .as_ref()
                .map(|(n, k)| format!(", payload of {n} bytes keccak {k}"))
                .unwrap_or_default(),
            w.message_fee
                .map(|f| f.to_string())
                .unwrap_or_else(|| "not read the same before and after the block".into())
        ),
        None if d.wormhole_numbering => format!("{chain} in Wormhole's numbering"),
        None => chain,
    };
    format!(
        "{what} (log {}, contract {}) of {}{}{fee}{by} for {}{chain}",
        d.index,
        d.contract,
        d.amount,
        d.token
            .as_ref()
            .map(|t| format!(" of {t}"))
            .unwrap_or_default(),
        d.recipient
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
        .chain(claim.unaddressed.iter().map(|(_, u)| u.block_height))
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
            .chain(claim.unaddressed.iter().map(|(_, u)| u.time))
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
    // The bridge deposits the trace read for the transaction (ADR-0025): exactly those the
    // source reads from the receipt, none missing (a deposit not seen would make another
    // look like the only one) and none extra.
    if let (Some(t), Some(source)) = (claim.tx, &f.deposits)
        && let Some(read) = &t.bridge_deposits
    {
        let ours: Vec<DepositFact> = read.iter().map(deposit_fact).collect();
        for d in &ours {
            if !source.contains(d) {
                wrong.push(format!(
                    "records {} (source: no such deposit)",
                    describe_deposit(d)
                ));
            }
        }
        for d in source {
            if !ours.contains(d) {
                wrong.push(format!(
                    "the trace's reading lacks {} that the receipt records",
                    describe_deposit(d)
                ));
            }
        }
        // As many times each: pairing counts records (ADR-0031, ADR-0033), so one read twice
        // is wrong too.
        let mut times: BTreeMap<&DepositFact, (usize, usize)> = BTreeMap::new();
        for d in &ours {
            times.entry(d).or_default().0 += 1;
        }
        for d in source {
            times.entry(d).or_default().1 += 1;
        }
        for (d, (n, m)) in times {
            if n > 0 && m > 0 && n != m {
                wrong.push(format!(
                    "records {} {n} times (source: {m})",
                    describe_deposit(d)
                ));
            }
        }
    }
    // Native movements without an address on the other side (ADR-0039): each stated one is
    // one the source reads, and each one the source reads touching a native history the trace
    // read, within its blocks, is stated there.
    if let Some(source) = &f.unaddressed {
        let mut left: Vec<&UnaddressedFact> = source.iter().collect();
        for (a, u) in &claim.unaddressed {
            let ours = unaddressed_fact(a, u);
            match left.iter().position(|x| **x == ours) {
                Some(i) => {
                    left.remove(i);
                }
                None => wrong.push(format!(
                    "states {} (source: no such movement)",
                    describe_unaddressed(&ours)
                )),
            }
        }
        for u in source {
            for h in histories {
                if h.address == u.owner
                    && h.token.is_none()
                    && h.covers(f.block_height)
                    && !h
                        .unaddressed
                        .contains(&(hash.to_string(), u.inflow, u.amount))
                {
                    wrong.push(format!(
                        "the native history of {} read by the trace lacks {}",
                        h.address,
                        describe_unaddressed(u)
                    ));
                }
            }
        }
    }
    // A failed transaction moves nothing, but an OP Stack deposit's mint (which the source
    // lists as a move of the transaction).
    let minted = |t: &Transfer| {
        t.kind == TransferKind::Internal
            && f.moves.iter().any(|m| {
                m.kind == TransferKind::Internal
                    && m.from == t.from.as_str()
                    && m.to == t.to.as_str()
                    && m.amount == t.amount.raw
            })
    };
    if !f.success && (claim.transfers.iter().any(|t| !minted(t)) || !claim.unaddressed.is_empty()) {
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
    let mut delivered = vec![false; f.delivered.len()];
    for (k, t) in claim.transfers.iter().enumerate() {
        if !f.sees.kind(&t.kind) {
            // Confirmed by the paying contract's own record, when the source has one.
            if let Some(j) = f.delivered.iter().enumerate().position(|(j, m)| {
                !delivered[j]
                    && m.kind == t.kind
                    && m.from == t.from.as_str()
                    && m.to == t.to.as_str()
                    && m.token.is_none()
                    && t.asset.contract.is_none()
                    && m.amount == t.amount.raw
            }) {
                delivered[j] = true;
                confirmed[k] = true;
            }
            continue;
        }
        let token = t.asset.contract.as_ref().map(|c| c.as_str());
        let same = |m: &Move, from: &str, to: &str| {
            m.kind == t.kind
                && m.from == from
                && m.to == to
                && m.token.as_deref() == token
                && m.amount == t.amount.raw
        };
        let hit = f
            .moves
            .iter()
            .enumerate()
            .position(|(j, m)| !used[j] && same(m, t.from.as_str(), t.to.as_str()))
            .or_else(|| {
                // A WETH wrap or unwrap that an older reader listed as a mint or burn (from or
                // to the zero address; recordings read from Blockscout before ADR-0018).
                let (from, to) = wrap_as_minted(token, t.from.as_str(), t.to.as_str())?;
                f.moves
                    .iter()
                    .enumerate()
                    .position(|(j, m)| !used[j] && same(m, &from, &to))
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
    for m in f.moves.iter().filter(|m| m.amount > 0) {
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
    // A transaction's transfers, from every sighting of it: each history the trace read (the
    // same transfer is in the sender's and the receiver's) and the transaction read whole.
    // Sources number transfers within a transaction differently (the reader's token lists
    // carry the log's place in the block, not in the transaction), so a transfer is known by what it moves, not its position: each
    // is claimed as many times as the one sighting showing it most often shows it.
    type Moved = (String, String, u128, String, Option<String>);
    let moved = |t: &Transfer| -> Moved {
        (
            t.from.to_string(),
            t.to.to_string(),
            t.amount.raw,
            format!("{:?}", t.kind),
            t.asset.contract.as_ref().map(|c| c.to_string()),
        )
    };
    let mut sightings: BTreeMap<(String, String), Vec<&Transfer>> = BTreeMap::new();
    for t in rec.txs.values() {
        for x in &t.transfers {
            sightings
                .entry((t.hash.clone(), String::new()))
                .or_default()
                .push(x);
        }
    }
    for (key, page) in &rec.history {
        // One history: the key without its page cursor.
        let history = key.rsplit_once('|').map_or(key.as_str(), |(h, _)| h);
        for t in &page.transfers {
            sightings
                .entry((t.tx_hash.clone(), format!("|{history}")))
                .or_default()
                .push(t);
        }
        for f in &page.fees {
            let c = claims.entry(f.tx_hash.clone()).or_default();
            if !c.fees.contains(&f) {
                c.fees.push(f);
            }
        }
        // Native histories only: the address is the key's first part.
        let address = history.split('|').next().unwrap_or_default();
        for u in &page.unaddressed {
            let c = claims.entry(u.tx_hash.clone()).or_default();
            if !c.unaddressed.iter().any(|(a, x)| *a == address && *x == u) {
                c.unaddressed.push((address, u));
            }
        }
    }
    // Per transaction and transfer, the sighting that shows it most (the transaction read
    // whole first: it carries the source's own positions).
    let mut most: BTreeMap<String, BTreeMap<Moved, Vec<&Transfer>>> = BTreeMap::new();
    for ((hash, _), seen) in &sightings {
        let mut by: BTreeMap<Moved, Vec<&Transfer>> = BTreeMap::new();
        for t in seen {
            by.entry(moved(t)).or_default().push(*t);
        }
        let best = most.entry(hash.clone()).or_default();
        for (k, v) in by {
            if best.get(&k).is_none_or(|b| v.len() > b.len()) {
                best.insert(k, v);
            }
        }
    }
    for (hash, by) in most {
        let c = claims.entry(hash).or_default();
        for v in by.into_values() {
            c.transfers.extend(v);
        }
    }
    let histories = histories(rec);
    let total = claims.len() + rec.accounts.len() + histories.len() + rec.balances.len();
    let mut done = 0;
    let mut out = Verification {
        chain,
        // Sources that can check something here: not the one the trace read everything from.
        sources: sources
            .iter()
            .map(|s| s.name().to_string())
            .filter(|n| !(*n == tx_source(rec) && *n == history_source(rec)))
            .collect(),
        verified_at,
        trace_tip: None,
        transactions: Tally::default(),
        spends: Tally::default(),
        addresses: Tally::default(),
        findings: Vec::new(),
        histories: Tally::default(),
        gaps: Vec::new(),
    };
    // The tip the trace ended at: histories read to their end, and activity counts, are
    // checked up to it. Without one (older recordings), up to the highest block the
    // recording holds, and the rest is a gap.
    let floor = highest_block(rec);
    let tip = rec.tip_height.unwrap_or(floor);
    if rec.tip_height.is_none() {
        out.gaps.push(format!(
            "this recording has no chain tip: whole histories and activity counts were checked up to block {floor}, the highest it holds, not to the tip the trace ended at"
        ));
    }
    let times = block_times(rec);
    let note = |out: &mut Verification, severity, subject: &str, detail: String| {
        out.findings.push(Finding {
            severity,
            subject: subject.to_string(),
            detail,
        });
    };

    // Transactions, contract flags and counts are checked against sources other than the
    // one the trace read them from (that would only compare a source with itself).
    let tx_from = tx_source(rec);
    let all_sources = sources;
    let fact_sources: Vec<&dyn FactSource> = sources
        .iter()
        .copied()
        .filter(|s| s.name() != tx_from)
        .collect();
    let sources = fact_sources.as_slice();
    let mut stopped = false;
    let block_of = |claim: &Claim<'_>| {
        claim
            .transfers
            .first()
            .map(|t| t.block_height)
            .or_else(|| claim.fees.first().map(|f| f.block_height))
            .or_else(|| claim.unaddressed.first().map(|(_, u)| u.block_height))
            .or_else(|| claim.tx.and_then(|t| t.block.as_ref().map(|b| b.height)))
    };
    // Each source's answer for a few transactions at once: an index can take most of a minute
    // to answer one old transaction (Blockscout, before ADR-0019, computed internal transfers on
    // demand), so one at a time a trace of 100 transactions took hours. Judged in order below, as before.
    let claim_list: Vec<(&String, &Claim<'_>)> = claims.iter().collect();
    let mut answers: Vec<Vec<ct_providers::Result<Option<TxFacts>>>> = Vec::new();
    for (i, (hash, claim)) in claim_list.iter().enumerate() {
        if stop.load(Ordering::Relaxed) {
            stopped = true;
            break;
        }
        if i % TX_CHECKS_AT_ONCE == 0 {
            let batch = claim_list[i..]
                .iter()
                .take(TX_CHECKS_AT_ONCE)
                .map(|(h, c)| {
                    let block = block_of(c);
                    async move {
                        let mut r = Vec::with_capacity(sources.len());
                        for s in sources {
                            r.push(s.tx(h, block).await);
                        }
                        r
                    }
                });
            answers = futures_util::future::join_all(batch).await;
            answers.reverse();
        }
        let (hash, claim) = (*hash, *claim);
        let answer = answers.pop().unwrap_or_default();
        let mut agree: Vec<String> = Vec::new();
        let mut contra: Vec<(String, Vec<String>)> = Vec::new();
        let mut unavailable: Vec<String> = Vec::new();
        let mut confirmed = vec![false; claim.transfers.len()];
        // Whether an agreeing source read its native movements without an address on the
        // other side (ADR-0039).
        let mut unaddressed_read = claim.unaddressed.is_empty();
        for (s, a) in sources.iter().zip(answer) {
            match a {
                Ok(Some(f)) => {
                    let (wrong, ok) = compare(hash, claim, &f, &histories);
                    if wrong.is_empty() {
                        unaddressed_read |= f.unaddressed.is_some();
                        agree.push(s.name().to_string());
                        for (c, o) in confirmed.iter_mut().zip(ok) {
                            *c |= o;
                        }
                    } else {
                        contra.push((s.name().to_string(), wrong));
                    }
                }
                Ok(None) => {
                    contra.push((s.name().to_string(), vec!["no such transaction".into()]));
                }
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
        // Internal transfers no source lists (Infura has no traces): by balance.
        let mut balance_why = Vec::new();
        if contra.is_empty() && !agree.is_empty() {
            balance_why = balance_confirm(rec, &histories, claim, &mut confirmed, sources).await;
        }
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
        } else if !unaddressed_read {
            out.transactions.unverified += 1;
            note(
                &mut out,
                Severity::Unverified,
                hash,
                format!(
                    "no source reads what it moved through something that is not an address ({})",
                    claim
                        .unaddressed
                        .iter()
                        .map(|(a, u)| describe_unaddressed(&unaddressed_fact(a, u)))
                        .collect::<Vec<_>>()
                        .join("; ")
                ),
            );
        } else if let Some(k) = confirmed
            .iter()
            .enumerate()
            .position(|(k, c)| !c && !to_itself(claim.transfers[k]))
        {
            let t = claim.transfers[k];
            out.transactions.unverified += 1;
            note(
                &mut out,
                Severity::Unverified,
                hash,
                format!(
                    "no source sees its {} transfers ({}){}",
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
                    ),
                    if balance_why.is_empty() {
                        String::new()
                    } else {
                        format!("; balance check: {}", balance_why.join("; "))
                    }
                ),
            );
        } else {
            out.transactions.agreed += 1;
        }
        // An internal transfer from a contract to itself: no source lists it (no traces) and
        // no balance shows it, and nothing rests on it (the trace and the bridge pairing skip
        // such transfers: they move nothing).
        if contra.is_empty() && !agree.is_empty() {
            for (k, t) in claim.transfers.iter().enumerate() {
                if !confirmed[k] && to_itself(t) {
                    note(
                        &mut out,
                        Severity::Note,
                        hash,
                        format!(
                            "{}: from an address to itself, it moves nothing; no source sees it, and nothing the trace reports rests on it",
                            describe(&t.kind, t.from.as_str(), t.to.as_str(), None, t.amount.raw)
                        ),
                    );
                }
            }
        }
        done += 1;
        progress(Progress { done, total });
    }

    let mut counted_any = false;
    let mut counts_needed = false;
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
                Ok(c) => {
                    contra.push(format!("{}: contract {c}", s.name()));
                }
                Err(ct_providers::ProviderError::Unsupported(_)) => {}
                Err(e) => unavailable.push(e.to_string()),
            }
        }
        out.addresses.checked += 1;
        let what = format!(
            "recorded as {}a contract",
            if a.is_contract { "" } else { "not " }
        );
        // The busy-wallet band the trace's counts put it in, as every counting source sees it.
        let bands = activity_bands(address, a, sources, tip).await;
        if bands.counted {
            counted_any = true;
        }
        if !bands.moot {
            counts_needed = true;
        }
        // Its code hash and the name in its verified source (ADR-0024).
        let code = code_checks(address, a, sources).await;
        for n in bands.notes.iter().chain(&code.notes) {
            note(&mut out, Severity::Note, address, n.clone());
        }
        let mut wrong = code.wrong;
        let mut why = Vec::new();
        if !contra.is_empty() && agree == 0 {
            wrong.insert(0, format!("{what}; {}", contra.join("; ")));
        } else if !contra.is_empty() {
            why.push(format!(
                "{what}; the sources disagree: {}",
                contra.join("; ")
            ));
        } else if agree == 0 {
            why.push(format!("contract check: {}", unavailable.join("; ")));
        }
        why.extend(bands.problems);
        why.extend(code.problems);
        if !wrong.is_empty() {
            out.addresses.mismatched += 1;
            wrong.extend(why);
            note(&mut out, Severity::Mismatch, address, wrong.join("; "));
        } else if !why.is_empty() {
            out.addresses.unverified += 1;
            note(&mut out, Severity::Unverified, address, why.join("; "));
        } else {
            out.addresses.agreed += 1;
        }
        done += 1;
        progress(Progress { done, total });
    }
    if counts_needed && !counted_any && !stopped {
        out.gaps.push(no_source_gap(
            rec,
            "activity counts (the busy-wallet check)",
        ));
    }

    // Balances the trace read at blocks to place ether its source does not list (ADR-0026):
    // each read again from a source other than the one the trace used. Address facts.
    let mut balance_checked = false;
    for (key, read) in &rec.balances {
        if stopped || stop.load(Ordering::Relaxed) {
            stopped = true;
            break;
        }
        done += 1;
        progress(Progress { done, total });
        let Some((address, block)) = key
            .rsplit_once('|')
            .and_then(|(a, b)| Some((a, b.parse::<u64>().ok()?)))
        else {
            out.addresses.checked += 1;
            out.addresses.mismatched += 1;
            note(
                &mut out,
                Severity::Mismatch,
                key,
                "not a balance key (address|block)".into(),
            );
            continue;
        };
        let Ok(read) = read.parse::<u128>() else {
            out.addresses.checked += 1;
            out.addresses.mismatched += 1;
            note(
                &mut out,
                Severity::Mismatch,
                address,
                format!("balance {read:?} is not a number"),
            );
            continue;
        };
        let mut seen = None;
        let mut why = Vec::new();
        for s in sources {
            match s.balance_at(address, block).await {
                Ok(b) => {
                    seen = Some((s.name(), b));
                    break;
                }
                Err(ct_providers::ProviderError::Unsupported(_)) => {}
                Err(e) => why.push(format!("{}: {e}", s.name())),
            }
        }
        if seen.is_none() && why.is_empty() {
            continue;
        }
        balance_checked = true;
        out.addresses.checked += 1;
        match seen {
            Some((_, b)) if b == read => out.addresses.agreed += 1,
            Some((name, b)) => {
                out.addresses.mismatched += 1;
                note(
                    &mut out,
                    Severity::Mismatch,
                    address,
                    format!("balance after block {block}: the trace read {read}, {name} says {b}"),
                );
            }
            None => {
                out.addresses.unverified += 1;
                note(
                    &mut out,
                    Severity::Unverified,
                    address,
                    format!(
                        "balance after block {block} not checked: {}",
                        why.join("; ")
                    ),
                );
            }
        }
    }
    if !rec.balances.is_empty() && !balance_checked && !stopped {
        out.gaps.push(no_source_gap(
            rec,
            "balances at blocks (where unlisted ether was placed)",
        ));
    }

    // Every history the trace read, whole, against another source's list of it: never the
    // source it was read from (that would only compare an index with itself).
    let read_from = history_source(rec);
    let others: Vec<&dyn FactSource> = all_sources
        .iter()
        .copied()
        .filter(|s| s.name() != read_from)
        .collect();
    let mut listed_any = false;
    let mut unlisted: Vec<String> = Vec::new();
    for h in &histories {
        if stopped || stop.load(Ordering::Relaxed) {
            stopped = true;
            break;
        }
        let r = check_history(h, &others, tip, &times).await;
        if r.listed {
            listed_any = true;
            out.histories.checked += 1;
            match &r.outcome {
                Some((Severity::Mismatch, d)) => {
                    out.histories.mismatched += 1;
                    note(&mut out, Severity::Mismatch, &h.address, d.clone());
                }
                Some((Severity::Note, d)) => {
                    out.histories.agreed += 1;
                    note(&mut out, Severity::Note, &h.address, d.clone());
                }
                Some((s, d)) => {
                    out.histories.unverified += 1;
                    note(&mut out, *s, &h.address, d.clone());
                }
                None => out.histories.agreed += 1,
            }
        } else {
            unlisted.push(format!(
                "{} ({})",
                h.address,
                h.token.as_deref().unwrap_or("native")
            ));
        }
        done += 1;
        progress(Progress { done, total });
    }
    if !histories.is_empty() && !listed_any && !stopped {
        out.gaps.push(no_source_gap(
            rec,
            "whole histories (transfers in transactions the trace never saw)",
        ));
    } else if !unlisted.is_empty() {
        // Some listed, these not: never left out silently.
        out.gaps.push(format!(
            "{} of {} whole histories not checked (no other source could list them): {}",
            unlisted.len(),
            histories.len(),
            unlisted.join(", ")
        ));
    }
    out.findings.sort_by_key(|f| f.severity);
    if stopped {
        out.gaps.push(format!(
            "stopped by the user after {done} of {total} transactions, addresses and histories"
        ));
    }
    out
}

/// Where the recording's histories were read from (before recordings kept it, the only
/// history source of each chain).
fn history_source(rec: &AccountRecording) -> String {
    match (&rec.history_source, rec.chain) {
        (Some(s), _) => s.clone(),
        (None, Some(ct_core::Chain::Tron)) => "api.trongrid.io".into(),
        (None, _) => "eth.blockscout.com".into(),
    }
}

/// Where the recording's transactions and address facts were read from (before recordings
/// kept it, the only source of each chain).
fn tx_source(rec: &AccountRecording) -> String {
    match (&rec.tx_source, rec.chain) {
        (Some(s), _) => s.clone(),
        (None, Some(ct_core::Chain::Tron)) => "api.trongrid.io".into(),
        (None, _) => "eth.blockscout.com".into(),
    }
}

/// A gap for a kind of fact no source here can check, saying what would.
fn no_source_gap(rec: &AccountRecording, what: &str) -> String {
    match rec.chain {
        // Read by an earlier reader (before ADR-0023): Alchemy, with a key, lists and counts.
        Some(ct_core::Chain::Ethereum) if tx_source(rec) != "eth-mainnet.g.alchemy.com" => format!(
            "{what}: not checked (needs an Alchemy key: the free public node cannot list or count them)"
        ),
        Some(ct_core::Chain::Ethereum) => format!(
            "{what}: not checked (no source other than the one the trace read could list or count them)"
        ),
        _ => format!("{what}: not checked (no source here can list or count them)"),
    }
}

/// The highest block the recording holds (a lower bound of the tip the trace ended at).
fn highest_block(rec: &AccountRecording) -> u64 {
    rec.history
        .values()
        .flat_map(|p| {
            p.transfers
                .iter()
                .map(|t| t.block_height)
                .chain(p.fees.iter().map(|f| f.block_height))
        })
        .chain(
            rec.txs
                .values()
                .filter_map(|t| t.block.as_ref().map(|b| b.height)),
        )
        .max()
        .unwrap_or(0)
}

/// Block times the recording knows (for sources that filter by time).
fn block_times(rec: &AccountRecording) -> HashMap<u64, u64> {
    let mut m = HashMap::new();
    for p in rec.history.values() {
        for t in &p.transfers {
            m.insert(t.block_height, t.time);
        }
        for f in &p.fees {
            m.insert(f.block_height, f.time);
        }
    }
    for t in rec.txs.values() {
        if let Some(b) = &t.block {
            m.insert(b.height, b.time);
        }
    }
    m
}

/// The busy-wallet band of a count: 0 below Medium, 1 Medium, 2 High
/// (`ct_heuristics::account::service_from_account`).
fn band(activity: u64) -> u8 {
    if activity >= ACCOUNT_SERVICE_HIGH {
        2
    } else if activity >= ACCOUNT_SERVICE_MEDIUM {
        1
    } else {
        0
    }
}

fn band_name(b: u8) -> &'static str {
    match b {
        0 => "under 1,000 movements (not a busy wallet)",
        1 => "1,000 to 9,999 movements (busy wallet, Medium)",
        _ => "10,000 movements or more (busy wallet, High)",
    }
}

struct Bands {
    /// At least one source could count.
    counted: bool,
    /// No inference rests on the counts (a contract that is not a wallet).
    moot: bool,
    /// Why the band is not confirmed (empty: confirmed by every counting source).
    problems: Vec<String>,
    /// What a lower bound confirmed only in part (no inference rests on the rest).
    notes: Vec<String>,
}

/// The band a source puts an address in, up to block `tip`.
async fn source_band(s: &dyn FactSource, address: &str, tip: u64) -> ct_providers::Result<u8> {
    let at_least = |kind, n| s.activity_at_least(address, kind, n, tip);
    let tx_m = at_least(Activity::Transactions, ACCOUNT_SERVICE_MEDIUM).await?;
    let tok_m = at_least(Activity::TokenTransfers, ACCOUNT_SERVICE_MEDIUM).await?;
    if !tx_m && !tok_m {
        return Ok(0);
    }
    let tx_h = tx_m && at_least(Activity::Transactions, ACCOUNT_SERVICE_HIGH).await?;
    let tok_h = tok_m && at_least(Activity::TokenTransfers, ACCOUNT_SERVICE_HIGH).await?;
    Ok(if tx_h || tok_h { 2 } else { 1 })
}

async fn activity_bands(
    address: &str,
    a: &ct_core::AccountSummary,
    sources: &[&dyn FactSource],
    tip: u64,
) -> Bands {
    let recorded = band(a.tx_count.max(a.token_transfer_count));
    let recorded_text = || {
        format!(
            "recorded {}{} transactions and {}{} token transfers ({})",
            if a.tx_count_at_least { "at least " } else { "" },
            a.tx_count,
            if a.token_transfer_count_at_least {
                "at least "
            } else {
                ""
            },
            a.token_transfer_count,
            band_name(recorded),
        )
    };
    let mut out = Bands {
        counted: false,
        moot: false,
        problems: Vec::new(),
        notes: Vec::new(),
    };
    for s in sources {
        match source_band(*s, address, tip).await {
            Ok(b) if b == recorded => out.counted = true,
            Ok(b) => {
                out.counted = true;
                out.problems.push(format!(
                    "activity: {}; {} counts {} up to block {tip}",
                    recorded_text(),
                    s.name(),
                    band_name(b)
                ));
            }
            Err(ct_providers::ProviderError::Unsupported(_)) => {}
            Err(e) => {
                out.counted = true;
                out.problems
                    .push(format!("activity could not be counted: {e}"));
            }
        }
    }
    if out.counted {
        return out;
    }
    // No source counts: the transactions it had sent (its nonce) are a lower bound of its
    // activity (ADR-0024). A contract's nonce counts the contracts it created instead.
    if a.is_contract {
        // A contract that is not a contract wallet ends the trace whatever its activity
        // (TRACING.md §4, "Endpoints"): no inference rests on its counts. Whether it is one
        // rests on its code hash, read again below (`code_checks`): a contract recorded
        // without one (before ADR-0024, or on Tron) is a wallet or not by a name nothing
        // checks, so its counts stay needed.
        out.moot = a.code_hash.is_some() && !contract_wallet(a);
        if recorded == 0 {
            return out;
        }
        if out.moot {
            out.notes.push(format!(
                "activity: {}; not checked (no source counts a contract's activity), and \
                 nothing rests on it: a contract that is not a wallet ends the trace whatever \
                 its activity",
                recorded_text()
            ));
            return out;
        }
        // Only where a nonce could have been the lower bound (else the trace's gap on
        // activity counts as a whole says it already).
        for s in sources {
            if !matches!(
                s.nonce_at(address, tip).await,
                Err(ct_providers::ProviderError::Unsupported(_))
            ) {
                out.problems.push(format!(
                    "activity: {}; not checked: no source counts a contract's activity (its nonce counts only the contracts it created)",
                    recorded_text()
                ));
                break;
            }
        }
        return out;
    }
    for s in sources {
        let sent = match s.nonce_at(address, tip).await {
            Ok(n) => n,
            Err(ct_providers::ProviderError::Unsupported(_)) => continue,
            Err(e) => {
                out.problems
                    .push(format!("activity could not be counted: {e}"));
                return out;
            }
        };
        out.counted = true;
        let lower = band(sent);
        let by = format!("{} counts {sent} sent by block {tip}", s.name());
        if lower > recorded {
            out.problems
                .push(format!("activity: {}; {by}", recorded_text()));
        } else if lower < recorded {
            out.problems.push(format!(
                "activity: {}; {by}, and nothing counts the transactions and token transfers it received",
                recorded_text()
            ));
        } else if recorded < 2 {
            // The band's lower end is confirmed by what it sent; that it stayed below the
            // next band is not (received ones are not counted). No inference rests on the
            // part not confirmed: it could only have missed a stronger one.
            out.notes.push(format!(
                "activity: {}; {by}; what it received is not counted",
                recorded_text()
            ));
        }
        return out;
    }
    out
}

/// What the code hash and verified name checks found for one address.
#[derive(Default)]
struct CodeCheck {
    wrong: Vec<String>,
    problems: Vec<String>,
    notes: Vec<String>,
}

/// The recorded code hash against a node's, and a name from verified source (ADR-0024)
/// against the name source's own answer and the code it was matched to.
async fn code_checks(
    address: &str,
    a: &ct_core::AccountSummary,
    sources: &[&dyn FactSource],
) -> CodeCheck {
    let mut out = CodeCheck::default();
    let sourcify_name = a
        .contract_name
        .as_ref()
        .filter(|_| a.contract_name_source.as_deref() == Some("sourcify.dev"));
    if a.code_hash.is_none() && sourcify_name.is_none() {
        return out;
    }
    // The code now, from the first node that reads it.
    let mut node: Option<(String, Option<String>)> = None;
    let mut unreadable = Vec::new();
    for s in sources {
        match s.code_hash(address).await {
            Ok(h) => {
                node = Some((s.name().to_string(), h));
                break;
            }
            Err(ct_providers::ProviderError::Unsupported(_)) => {}
            Err(e) => unreadable.push(e.to_string()),
        }
    }
    if let Some(h) = &a.code_hash {
        match &node {
            Some((_, Some(x))) if x == h => {}
            Some((n, x)) => out.problems.push(format!(
                "code: recorded hash {h}; {n} reads {} now (it may have changed since)",
                x.as_deref().unwrap_or("no contract code")
            )),
            None => out.problems.push(format!(
                "code hash not checked: {}",
                if unreadable.is_empty() {
                    "no source reads contract code".to_string()
                } else {
                    unreadable.join("; ")
                }
            )),
        }
    }
    let Some(name) = sourcify_name else {
        return out;
    };
    let mut answer = None;
    let mut failed = Vec::new();
    for s in sources {
        match s.verified_name(address).await {
            Ok(v) => {
                answer = Some(v);
                break;
            }
            Err(ct_providers::ProviderError::Unsupported(_)) => {}
            Err(e) => failed.push(e.to_string()),
        }
    }
    match answer {
        Some(Some(v)) if &v.name != name => out.wrong.push(format!(
            "contract name: recorded {name}; {} names its verified source {}",
            v.source, v.name
        )),
        Some(Some(v)) => match &node {
            Some((n, Some(x))) if *x == v.code_hash => out.notes.push(format!(
                "contract name {name}: from its verified source on {} (the name has this one source); the code {} matched is the code {n} holds",
                v.source, v.source
            )),
            Some((n, _)) => out.problems.push(format!(
                "contract name {name}: the code {} matched is not the code {n} holds now",
                v.source
            )),
            None => out.problems.push(format!(
                "contract name {name}: its code could not be read to compare with {}",
                v.source
            )),
        },
        Some(None) => out.problems.push(format!(
            "contract name {name}: sourcify.dev has no verified source for it now"
        )),
        None => out.problems.push(format!(
            "contract name {name} not checked: {}",
            if failed.is_empty() {
                "no source looks names up".to_string()
            } else {
                failed.join("; ")
            }
        )),
    }
    out
}

struct HistoryCheck {
    /// At least one source could list it.
    listed: bool,
    /// `None`: agreed; else the severity and what is wrong or not verified.
    outcome: Option<(Severity, String)>,
}

/// Missing movements confirmed one by one in their transaction; past this, the rest are
/// counted (the history is wrong already).
const CONFIRM_AT_MOST: usize = 20;
/// Transactions whose sources are asked at the same time (each source still paced per host).
const TX_CHECKS_AT_ONCE: usize = 4;

fn move_matches(
    m: &Move,
    kind: &TransferKind,
    from: &str,
    to: &str,
    token: Option<&str>,
    amount: u128,
) -> bool {
    m.kind == *kind
        && m.from == from
        && m.to == to
        && m.token.as_deref() == token
        && m.amount == amount
}

/// A history the trace read, against each source that lists it: every movement and fee a
/// source lists in the span must be in the history (each history is replayed on its own).
/// A movement the history lacks is wrong when a source confirms it in its transaction, not
/// verified when none can.
async fn check_history(
    h: &History,
    sources: &[&dyn FactSource],
    tip: u64,
    times: &HashMap<u64, u64>,
) -> HistoryCheck {
    let to_block = h.last.unwrap_or(tip);
    let asset = h.token.clone().unwrap_or_else(|| "the native coin".into());
    if to_block < h.first {
        return HistoryCheck {
            listed: true,
            outcome: None,
        };
    }
    let span = Span {
        from_block: h.first,
        to_block,
        from_time: if h.first == 0 {
            Some(0)
        } else {
            times.get(&h.first).copied()
        },
        to_time: times.get(&to_block).copied(),
    };
    let mut listed = false;
    let mut unavailable = Vec::new();
    let mut balance_gaps = Vec::new();
    let mut balance_notes = Vec::new();
    for s in sources {
        let facts: HistoryFacts = match s.history(&h.address, h.token.as_deref(), span).await {
            Ok(f) => f,
            // A history this source does not list: its sum (and, native, its sent count)
            // against the balance (and nonce) at the window's ends (ADR-0023).
            Err(ct_providers::ProviderError::Unsupported(_)) => {
                match balance_check_history(h, *s, to_block).await {
                    Ok(None) => {
                        listed = true;
                        if h.token.is_some() {
                            balance_notes.push(format!(
                                "its history of {asset} (blocks {} to {to_block}) checked by its token balance at both ends ({}), not transfer by transfer: the window is too wide to search",
                                h.first,
                                s.name()
                            ));
                        }
                    }
                    Ok(Some(gap)) => {
                        listed = true;
                        balance_gaps.push(gap);
                    }
                    Err(ct_providers::ProviderError::Unsupported(_)) => {}
                    Err(e) => {
                        listed = true;
                        unavailable.push(e.to_string());
                    }
                }
                continue;
            }
            Err(e) => {
                listed = true;
                unavailable.push(e.to_string());
                continue;
            }
        };
        listed = true;
        // What the source lists that the history lacks.
        let mut need: BTreeMap<MoveKey, (usize, u64)> = BTreeMap::new();
        for l in facts.moves.iter().filter(|l| l.m.amount > 0) {
            if !facts.sees.kind(&l.m.kind) {
                continue;
            }
            let key = (
                l.tx_hash.clone(),
                kind_name(&l.m.kind),
                l.m.from.clone(),
                l.m.to.clone(),
                l.m.token.clone(),
                l.m.amount,
            );
            let e = need.entry(key).or_insert((0, l.block));
            e.0 += 1;
        }
        let missing: Vec<(MoveKey, u64)> = need
            .into_iter()
            .filter(|(k, (n, _))| h.items.get(k).copied().unwrap_or(0) < *n)
            .map(|(k, (_, b))| (k, b))
            .collect();
        let missing_fees: Vec<_> = if facts.sees_fees && h.token.is_none() {
            facts
                .fees
                .iter()
                .filter(|f| f.amount > 0 && !h.fees.contains(&f.tx_hash))
                .collect()
        } else {
            Vec::new()
        };
        let missing_unaddressed: Vec<_> = facts
            .unaddressed
            .iter()
            .filter(|(tx, _, u)| {
                h.token.is_none()
                    && u.owner == h.address
                    && !h.unaddressed.contains(&(tx.clone(), u.inflow, u.amount))
            })
            .collect();
        if missing.is_empty() && missing_fees.is_empty() && missing_unaddressed.is_empty() {
            continue;
        }
        // Confirm each in its transaction, with every source.
        let mut confirmed = Vec::new();
        let mut unconfirmed = Vec::new();
        for (k, block) in missing.iter().take(CONFIRM_AT_MOST) {
            let kind = match k.1 {
                "native" => TransferKind::Native,
                "internal" => TransferKind::Internal,
                _ => TransferKind::Token,
            };
            let text = format!(
                "{} in {} (block {block})",
                describe(&kind, &k.2, &k.3, k.4.as_deref(), k.5),
                k.0
            );
            let mut seen_by = None;
            for t in sources {
                if let Ok(Some(f)) = t.tx(&k.0, Some(*block)).await
                    && f.moves
                        .iter()
                        .any(|m| move_matches(m, &kind, &k.2, &k.3, k.4.as_deref(), k.5))
                {
                    seen_by = Some(t.name().to_string());
                    break;
                }
            }
            match seen_by {
                Some(by) => confirmed.push(format!("{text}, confirmed in the transaction by {by}")),
                None => unconfirmed.push(text),
            }
        }
        for f in missing_fees.iter().take(CONFIRM_AT_MOST) {
            let text = format!(
                "its fee of {} in {} (block {})",
                f.amount, f.tx_hash, f.block
            );
            let mut seen_by = None;
            for t in sources {
                if let Ok(Some(x)) = t.tx(&f.tx_hash, Some(f.block)).await
                    && x.from.as_deref() == Some(h.address.as_str())
                    && x.fee == Some(f.amount)
                {
                    seen_by = Some(t.name().to_string());
                    break;
                }
            }
            match seen_by {
                Some(by) => confirmed.push(format!("{text}, confirmed in the transaction by {by}")),
                None => unconfirmed.push(text),
            }
        }
        for (tx, block, u) in missing_unaddressed.iter().take(CONFIRM_AT_MOST) {
            let text = format!("{} in {tx} (block {block})", describe_unaddressed(u));
            let mut seen_by = None;
            for t in sources {
                if let Ok(Some(x)) = t.tx(tx, Some(*block)).await
                    && x.unaddressed.as_ref().is_some_and(|l| l.contains(u))
                {
                    seen_by = Some(t.name().to_string());
                    break;
                }
            }
            match seen_by {
                Some(by) => confirmed.push(format!("{text}, confirmed in the transaction by {by}")),
                None => unconfirmed.push(text),
            }
        }
        let more = (missing.len() + missing_fees.len() + missing_unaddressed.len())
            .saturating_sub(confirmed.len() + unconfirmed.len());
        let tail = if more > 0 {
            format!("; and {more} more listed by {}", s.name())
        } else {
            String::new()
        };
        return HistoryCheck {
            listed,
            outcome: Some(if !confirmed.is_empty() {
                (
                    Severity::Mismatch,
                    format!(
                        "its history of {asset} read by the trace (blocks {} to {to_block}) lacks: {}{}{tail}",
                        h.first,
                        confirmed.join("; "),
                        if unconfirmed.is_empty() {
                            String::new()
                        } else {
                            format!(
                                "; also listed by {} but not confirmed: {}",
                                s.name(),
                                unconfirmed.join("; ")
                            )
                        }
                    ),
                )
            } else {
                (
                    Severity::Unverified,
                    format!(
                        "{} lists movements its history of {asset} read by the trace lacks, which no source confirms in their transactions: {}{tail}",
                        s.name(),
                        unconfirmed.join("; ")
                    ),
                )
            }),
        };
    }
    HistoryCheck {
        listed,
        outcome: if !balance_gaps.is_empty() {
            Some((Severity::Unverified, balance_gaps.join("; ")))
        } else if !balance_notes.is_empty() && unavailable.is_empty() {
            Some((Severity::Note, balance_notes.join("; ")))
        } else if !unavailable.is_empty() && listed {
            Some((
                Severity::Unverified,
                format!(
                    "its history of {asset} could not be listed: {}",
                    unavailable.join("; ")
                ),
            ))
        } else {
            None
        },
    }
}

/// A history the trace read against one source's balances at the window's ends: the balance
/// must have changed by what the history moved in, less what it moved out (and, native, its
/// fees); a native history's nonce by the transactions it sent (each paid a fee). `Ok(None)`:
/// they agree; `Ok(Some(gap))`: they do not, which balance changes in no list (mining
/// rewards, staking withdrawals, a self-destruct's refund, a token that rebases or charges on
/// transfer) or a contract's own nonce can explain, so it is a stated gap, never "wrong".
async fn balance_check_history(
    h: &History,
    s: &dyn FactSource,
    to_block: u64,
) -> ct_providers::Result<Option<String>> {
    let a = h.address.as_str();
    let token = h.token.as_deref();
    // A history not read to its end is checked up to the block before its last (that block
    // may continue on the next page): what it holds of later blocks is left out.
    let within = |tx: &str| h.blocks.get(tx).is_none_or(|b| *b <= to_block);
    let (mut moved_in, mut moved_out) = (0i128, 0i128);
    for (k, n) in h.items.iter().filter(|(k, _)| within(&k.0)) {
        let same_asset = match token {
            Some(t) => k.1 == "token" && k.4.as_deref() == Some(t),
            None => k.1 != "token" && k.4.is_none(),
        };
        if !same_asset {
            continue;
        }
        let x = k.5 as i128 * *n as i128;
        if k.3 == a {
            moved_in += x;
        }
        if k.2 == a {
            moved_out += x;
        }
    }
    let balance = |b: u64| async move {
        match token {
            Some(t) => s.token_balance_at(a, t, b).await,
            None => s.balance_at(a, b).await,
        }
    };
    let before = match h.first.checked_sub(1) {
        Some(b) => balance(b).await?,
        None => 0,
    };
    let after = balance(to_block).await?;
    let changed = after as i128 - before as i128;
    if token.is_some() {
        let listed = moved_in - moved_out;
        if changed == listed {
            return Ok(None);
        }
        return Ok(Some(format!(
            "its history of {} (blocks {} to {to_block}) is not confirmed by {}: the token balance changed by {changed}, the history moved {listed} (in {moved_in}, out {moved_out}); the window is too wide to search transfer by transfer (a token that rebases or charges on transfer can explain a difference)",
            token.unwrap_or_default(),
            h.first,
            s.name()
        )));
    }
    let fees: i128 = h
        .fee_amounts
        .iter()
        .filter(|(tx, _)| within(tx))
        .map(|(_, f)| *f as i128)
        .sum();
    // Transactions it sent: those that paid a fee, its own transfers, and OP Stack deposits
    // it sent (they raise its nonce but pay no fee here; each mints to its sender, ADR-0026).
    const ZERO: &str = "0x0000000000000000000000000000000000000000";
    let mut sent_txs: HashSet<&str> = h
        .fee_amounts
        .keys()
        .map(String::as_str)
        .filter(|tx| within(tx))
        .collect();
    sent_txs.extend(
        h.items
            .keys()
            .filter(|k| {
                (k.1 == "native" && k.2 == a) || (k.1 == "internal" && k.2 == ZERO && k.3 == a)
            })
            .map(|k| k.0.as_str())
            .filter(|tx| within(tx)),
    );
    let sent = sent_txs.len() as u64;
    let nonce_before = match h.first.checked_sub(1) {
        Some(b) => s.nonce_at(a, b).await?,
        None => 0,
    };
    let nonce_after = s.nonce_at(a, to_block).await?;
    // Ether the reader reported unlisted (found by the balance, ADR-0026) counts as moved: it
    // was recorded as such, never as a listed transfer.
    // (A change found between two blocks that straddle the end counts: it cannot be split.)
    let unlisted_net: i128 = h
        .unlisted
        .iter()
        .filter(|(from, _, _)| *from <= to_block)
        .map(|(_, _, x)| *x)
        .sum();
    let listed = moved_in - moved_out - fees + unlisted_net;
    let rose = nonce_after.saturating_sub(nonce_before);
    if changed == listed && rose == sent {
        return Ok(None);
    }
    let unlisted = if unlisted_net == 0 {
        String::new()
    } else {
        format!(", unlisted {unlisted_net}")
    };
    Ok(Some(format!(
        "its native history (blocks {} to {to_block}) is not confirmed by {}: the balance changed by {changed} and the nonce rose by {rose}; the history moved {listed} (in {moved_in}, out {moved_out}, fees {fees}{unlisted}) in {sent} sent transactions (balance changes in no list, such as mining rewards or staking withdrawals, or a contract's own nonce, can explain this)",
        h.first,
        s.name()
    )))
}

/// The native moves of `address` in block `block` the trace knows, net: its native history
/// there when the trace read one covering the block (everything it did in the block), else
/// this transaction's moves and fee.
fn known_net_in_block(
    rec: &AccountRecording,
    histories: &[History],
    claim: &Claim<'_>,
    address: &str,
    block: u64,
) -> i128 {
    let native = |k: &TransferKind| *k != TransferKind::Token;
    let net = |t: &Transfer| {
        let mut x = 0i128;
        if t.to.as_str() == address {
            x += t.amount.raw as i128;
        }
        if t.from.as_str() == address {
            x -= t.amount.raw as i128;
        }
        x
    };
    if histories
        .iter()
        .any(|h| h.address == address && h.token.is_none() && h.covers(block))
    {
        let prefix = format!("{address}||");
        let mut sum = 0i128;
        for (key, page) in &rec.history {
            if !key.starts_with(&prefix) {
                continue;
            }
            sum += page
                .transfers
                .iter()
                .filter(|t| t.block_height == block && native(&t.kind))
                .map(net)
                .sum::<i128>();
            sum -= page
                .fees
                .iter()
                .filter(|f| f.block_height == block && f.payer.as_str() == address)
                .map(|f| f.amount as i128)
                .sum::<i128>();
        }
        return sum;
    }
    match claim.tx {
        Some(t) => {
            let moved: i128 = t
                .transfers
                .iter()
                .filter(|x| native(&x.kind))
                .map(net)
                .sum();
            moved
                - if t.from.as_str() == address {
                    t.fee as i128
                } else {
                    0
                }
        }
        None => {
            let moved: i128 = claim
                .transfers
                .iter()
                .filter(|x| native(&x.kind))
                .map(|x| net(x))
                .sum();
            moved
                - claim
                    .fees
                    .iter()
                    .filter(|f| f.payer.as_str() == address)
                    .map(|f| f.amount as i128)
                    .sum::<i128>()
        }
    }
}

/// An internal transfer from an address to itself: it changes no balance, so no balance can
/// confirm it, and the trace skips it (it moves nothing).
fn to_itself(t: &Transfer) -> bool {
    t.kind == TransferKind::Internal && t.from == t.to
}

/// Internal transfers no source lists, checked by balance (ADR-0023). An address's balance
/// at the end of the block, less at the end of the one before, must equal what the trace
/// knows it moved in the block: one equation, so it confirms a transfer only when that is the
/// only unconfirmed internal transfer touching the address (else two wrong amounts could
/// cancel out, as through a contract that passes ether on); a transfer to itself, which
/// changes no balance, is not an unknown of it. Each confirmation can free the
/// next (the receiver confirms the last hop, the hop before is then the only unknown of the
/// contract it passed through), so it repeats until nothing more is confirmed. Returns why
/// the rest are not.
async fn balance_confirm(
    rec: &AccountRecording,
    histories: &[History],
    claim: &Claim<'_>,
    confirmed: &mut [bool],
    sources: &[&dyn FactSource],
) -> Vec<String> {
    let open = |confirmed: &[bool]| -> Vec<usize> {
        claim
            .transfers
            .iter()
            .enumerate()
            .filter(|(k, t)| !confirmed[*k] && t.kind == TransferKind::Internal && !to_itself(t))
            .map(|(k, _)| k)
            .collect()
    };
    if open(confirmed).is_empty() {
        return Vec::new();
    }
    // A transfer read twice (in a history and in its transaction) is one unknown.
    let same =
        |a: usize, b: usize| transfer_key(claim.transfers[a]) == transfer_key(claim.transfers[b]);
    let mut deltas: HashMap<String, Result<(i128, String), String>> = HashMap::new();
    loop {
        let todo = open(confirmed);
        let mut progressed = false;
        for &k in &todo {
            let t = claim.transfers[k];
            for address in [t.to.as_str(), t.from.as_str()] {
                let others = todo.iter().any(|&j| {
                    !same(j, k) && {
                        let u = claim.transfers[j];
                        u.to.as_str() == address || u.from.as_str() == address
                    }
                });
                if others {
                    continue;
                }
                if !deltas.contains_key(address) {
                    let d = balance_delta(address, t.block_height, sources).await;
                    deltas.insert(address.to_string(), d);
                }
                let known = known_net_in_block(rec, histories, claim, address, t.block_height);
                if let Some(Ok((delta, _))) = deltas.get(address)
                    && *delta == known
                {
                    for (j, c) in confirmed.iter_mut().enumerate() {
                        if same(j, k) {
                            *c = true;
                        }
                    }
                    progressed = true;
                    break;
                }
            }
        }
        if !progressed {
            break;
        }
    }
    let mut why = Vec::new();
    for k in open(confirmed) {
        let t = claim.transfers[k];
        let mut parts = Vec::new();
        for address in [t.to.as_str(), t.from.as_str()] {
            let known = known_net_in_block(rec, histories, claim, address, t.block_height);
            match deltas.get(address) {
                Some(Ok((delta, by))) => parts.push(format!(
                    "{by}: the balance of {address} changed by {delta} in block {}, the trace knows {known}",
                    t.block_height
                )),
                Some(Err(e)) => parts.push(e.clone()),
                None => parts.push(format!(
                    "{address} moved other unconfirmed internal transfers in it"
                )),
            }
        }
        why.push(format!(
            "{}: {}",
            describe(&t.kind, t.from.as_str(), t.to.as_str(), None, t.amount.raw),
            parts.join("; ")
        ));
    }
    why.dedup();
    why
}

/// How the balance of `address` changed in block `block`, from the first source that reads
/// past balances (and its name).
async fn balance_delta(
    address: &str,
    block: u64,
    sources: &[&dyn FactSource],
) -> Result<(i128, String), String> {
    let Some(prev) = block.checked_sub(1) else {
        return Err("no block before it".into());
    };
    let mut why = Vec::new();
    for s in sources {
        match (
            s.balance_at(address, block).await,
            s.balance_at(address, prev).await,
        ) {
            (Ok(after), Ok(before)) => {
                return Ok((after as i128 - before as i128, s.name().to_string()));
            }
            (Err(ct_providers::ProviderError::Unsupported(_)), _)
            | (_, Err(ct_providers::ProviderError::Unsupported(_))) => {}
            (Err(e), _) | (_, Err(e)) => why.push(e.to_string()),
        }
    }
    Err(if why.is_empty() {
        "no source reads past balances".into()
    } else {
        why.join("; ")
    })
}

/// A claimed WETH move from or to the zero address, as the WETH contract's own move: wrapping
/// is WETH from the contract, unwrapping WETH to it (`eth::WETH`); `None` for anything else.
fn wrap_as_minted(token: Option<&str>, from: &str, to: &str) -> Option<(String, String)> {
    const ZERO: &str = "0x0000000000000000000000000000000000000000";
    let weth = super::eth::WETH;
    if token != Some(weth) {
        return None;
    }
    match (from == ZERO, to == ZERO) {
        (true, false) => Some((weth.to_string(), to.to_string())),
        (false, true) => Some((from.to_string(), weth.to_string())),
        _ => None,
    }
}
