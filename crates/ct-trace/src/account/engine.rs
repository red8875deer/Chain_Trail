//! The account-chain trace engine (ADR-0012, TRACING.md §4–5).
//!
//! Forward: traced funds reach an address (a *colour* marks each traced inflow); its history
//! of the asset is replayed under the allocation rule, and the traced part of every
//! outgoing transfer is followed to its recipient. When more traced funds reach an address
//! that was already replayed, it is replayed again and only the increase on each outflow is
//! followed. Backward: every inflow of an address is its own colour; the replay tells which
//! inflows funded the traced outflow, and each is followed back to its sender.

use std::collections::{BTreeMap, HashMap, HashSet};

use ct_core::{
    AccountSummary, AccountTx, Address, Asset, ChainPosition, Claim, Confidence, EntityCategory,
    Label, UnaddressedNative, UnlistedNative,
};
use ct_heuristics::account::{Move, contract_wallet, deposit_pattern, service_from_account};
use ct_providers::{AccountProvider, ProviderError};

use super::allocate::{
    AllocationRule, Bound, Event, allocate, apportion, lower_bounds, mul_div, split,
};
use super::bridge;
use super::report::{
    AccountFlow, AccountFlowRole, AccountLead, AccountSeed, AccountSmallBranch, AccountTraceConfig,
    AccountTraceReport, AccountTraceStats, BridgeExit, BridgeOutcome, SwapVia,
};
use super::unlisted;
use crate::btc::{label_evidence, label_title, sanctioned_individual};
use crate::labels::LabelLookup;
use crate::report::{Direction, LabelSeen, LeadKind, Progress, StopReason};

/// An address and an asset (`None`: the native coin; else the token contract).
type Key = (Address, Option<Address>);

/// One movement of a key known across work steps: its position, transaction and the address
/// on its other side (none for a fee). Two transfers of one transaction can share a position
/// when different histories numbered them (Tron), never also their other side.
type Spot = (ChainPosition, String, Option<Address>);

/// Address lookups allowed per address history of the budget.
pub const ACCOUNT_CHECKS_PER_ADDRESS: u32 = 4;
/// Replays of addresses allowed per address of the budget (traced funds can come back to an
/// address several times; past this, what is left is "not followed: budget").
pub const REPLAYS_PER_ADDRESS: u32 = 8;

/// Addresses that issue or burn tokens (mint from / burn to): Ethereum's zero address and
/// Tron's "black hole".
/// Kinds of service that give each customer deposit addresses and sweep them.
fn collects_deposits(c: EntityCategory) -> bool {
    matches!(
        c,
        EntityCategory::Exchange
            | EntityCategory::TokenIssuer
            | EntityCategory::SwapService
            | EntityCategory::PaymentProcessor
            | EntityCategory::WalletService
            | EntityCategory::Gambling
            | EntityCategory::Darknet
            | EntityCategory::Sanctioned
            | EntityCategory::UnknownService
    )
}

/// Sum that stops at `u128::MAX` (TRACING.md §5.1): amounts of spam tokens near 2^128 never
/// overflow a total of the trace.
fn sat_sum(v: impl IntoIterator<Item = u128>) -> u128 {
    v.into_iter().fold(0, u128::saturating_add)
}

/// "block a" or "blocks a to b".
fn blocks_text(from: u64, to: u64) -> String {
    if from == to {
        format!("block {from}")
    } else {
        format!("blocks {from} to {to}")
    }
}

fn is_mint(a: &Address) -> bool {
    a.as_str() == "0x0000000000000000000000000000000000000000"
        || a.as_str() == "T9yD14Nj9j7xAB4dbGeiX9h8unkKHxuWwb"
}

/// One traced inflow of a key: where it arrived and what it carries.
#[derive(Debug, Clone)]
struct Colour {
    pos: ChainPosition,
    tx_hash: String,
    from: Option<Address>,
    time: Option<u64>,
    /// Traced amount (base units of the key's asset).
    amount: u128,
    /// Seed-asset equivalent.
    equiv: u128,
    /// Part of `amount` that is traced funds whatever the allocation rule (the
    /// rule-independent lower bound, TRACING.md §5).
    certain: u128,
    hop: u32,
    path: Vec<String>,
    mixed_at: Option<String>,
    /// The transfer's own amount: a traced inflow or outflow never carries more.
    transfer: u128,
    /// Numbered by the transaction lookup (a seed transfer, or a swap's), not by a history.
    lookup: bool,
}

impl Colour {
    /// Whether `other` is a sighting of the same transfer (TRACING.md §4.5, "same transfer").
    fn same_transfer(&self, other: &Colour) -> bool {
        same_transfer(
            (&self.pos, &self.tx_hash, self.from.as_ref()),
            (&other.pos, &other.tx_hash, other.from.as_ref()),
        )
    }

    /// Whether `other` is this transfer numbered by another source: one sighting from the
    /// transaction lookup, the other from a history, with the same transaction, block, other
    /// side and transfer amount (Tron lookups number a transaction's event logs, TronGrid's
    /// TRC-20 lists each address's own transfers in it).
    fn renumbered(&self, other: &Colour) -> bool {
        self.lookup != other.lookup
            && self.tx_hash == other.tx_hash
            && self.pos.block_height == other.pos.block_height
            && self.from == other.from
            && self.transfer == other.transfer
    }

    /// Another sighting of the same transfer joins this one: amounts and `certain` parts add
    /// up to at most the transfer, seed equivalents in full; the route with fewer hops and the
    /// first mixing point are kept.
    fn join(&mut self, c: Colour) {
        self.amount = self.amount.saturating_add(c.amount).min(self.transfer);
        self.equiv = self.equiv.saturating_add(c.equiv);
        self.certain = self.certain.saturating_add(c.certain).min(self.amount);
        if c.hop < self.hop {
            self.hop = c.hop;
            self.path = c.path;
        }
        if self.mixed_at.is_none() {
            self.mixed_at = c.mixed_at;
        }
    }
}

/// Whether two sightings (position, transaction, other side) are the same transfer. A
/// transaction lookup and an address history can disagree on `tx_index` (token transfer lists
/// do not say where a transaction sits in its block), so a transfer is known by its
/// transaction, block and index within it, and by the address on its other side: TronGrid's
/// TRC-20 lists number each address's own transfers in a transaction, so two senders' payments
/// to one address can both be index 0 in their senders' histories.
fn same_transfer(
    (a, a_hash, a_side): (&ChainPosition, &str, Option<&Address>),
    (b, b_hash, b_side): (&ChainPosition, &str, Option<&Address>),
) -> bool {
    a_hash == b_hash && a.block_height == b.block_height && a.index == b.index && a_side == b_side
}

/// The history event that is the transfer seen elsewhere as (`tx_hash`, `pos`) with
/// `counterparty` (the sender of an inflow, the recipient of an outflow): the same position
/// if the history has it, else the first event of the same transaction with the same
/// counterparty and at least `amount` not in `taken`. Sources do not always number a
/// transaction's transfers alike (TronGrid's TRC-20 lists count an address's own transfers,
/// its transaction lookup counts event logs; Tronscan lists them in its own order).
fn find_event(
    history: &[HEvent],
    inflow: bool,
    tx_hash: &str,
    pos: &ChainPosition,
    counterparty: Option<&Address>,
    amount: u128,
    taken: &[bool],
) -> Option<usize> {
    fn side(e: &HEvent, inflow: bool) -> Option<&Address> {
        match &e.kind {
            HKind::In(from) if inflow => Some(from),
            HKind::Out(to) if !inflow => Some(to),
            _ => None,
        }
    }
    history
        .iter()
        .position(|e| {
            side(e, inflow).is_some()
                && same_transfer(
                    (&e.pos, &e.tx_hash, side(e, inflow)),
                    (pos, tx_hash, counterparty),
                )
        })
        .or_else(|| {
            history.iter().enumerate().position(|(i, e)| {
                e.tx_hash == tx_hash
                    && !taken.get(i).copied().unwrap_or(false)
                    && e.amount >= amount
                    && side(e, inflow).is_some_and(|c| Some(c) == counterparty)
            })
        })
}

/// Whether the traced inflow `c`'s transfer is in the history: an incoming transfer of its
/// transaction from its sender, of the transfer's amount (TRACING.md §4.5 rule 27, "missing").
fn in_history(history: &[HEvent], c: &Colour) -> bool {
    history.iter().any(|e| {
        matches!(&e.kind, HKind::In(from) if Some(from) == c.from.as_ref())
            && e.tx_hash == c.tx_hash
            && e.amount == c.transfer
    })
}

/// A movement's effect on a balance, as `i128` (amounts past 2^127 − 1 stop there: §5.1).
fn signed(amount: u128) -> i128 {
    i128::try_from(amount).unwrap_or(i128::MAX)
}

#[derive(Debug, Clone)]
enum HKind {
    In(Address),
    Out(Address),
    Fee,
}

/// Order of a movement's kind within a Tron block: incoming, fees, outgoing.
fn rank(k: &HKind) -> u8 {
    match k {
        HKind::In(_) => 0,
        HKind::Fee => 1,
        HKind::Out(_) => 2,
    }
}

/// The key that puts an address's movements in chain order. Ethereum: exact position, then
/// hash. Tron sources do not say where a transaction sits in its block (`tx_index` 0), so
/// within a block incoming transfers are taken to come first (an address cannot spend what
/// it has not received), then fees, then outgoing transfers, each by transaction and
/// position. Used for the history and for every replay of it, so both agree.
fn chain_order<'k>(
    tron: bool,
    pos: &ChainPosition,
    rank: u8,
    tx_hash: &'k str,
) -> (u64, u8, &'k str, ChainPosition, &'k str) {
    if tron {
        (pos.block_height, rank, tx_hash, *pos, "")
    } else {
        (pos.block_height, 0, "", *pos, tx_hash)
    }
}

/// An address's history of one asset as the replay needs it.
struct History {
    events: Vec<HEvent>,
    unlisted: Vec<UnlistedNative>,
    unaddressed: Vec<UnaddressedNative>,
}

#[derive(Debug, Clone)]
struct HEvent {
    pos: ChainPosition,
    tx_hash: String,
    time: u64,
    kind: HKind,
    amount: u128,
}

/// What became of a key that is not followed: its lead holds every traced inflow (forward)
/// or traced outflow (backward) not sent on before it ended.
#[derive(Debug, Clone)]
struct Terminal {
    lead: usize,
}

#[derive(Default)]
struct KeyState {
    asset: Option<Asset>,
    colours: Vec<Colour>,
    /// Seed-equivalent received since the key was last processed (queue priority).
    pending: u128,
    decided: bool,
    terminal: Option<Terminal>,
    history: Option<Vec<HEvent>>,
    /// Ether the address's balance shows moving that its history does not list (ADR-0026),
    /// in pieces as narrow as placing it needed.
    unlisted: Vec<UnlistedNative>,
    /// Unlisted ether placed by balance that is none of the traced inflows (forward:
    /// untraced inflows; backward: sources that cannot be followed), each arrived between
    /// two of the address's listed movements.
    other_unlisted: Vec<UnlistedNative>,
    /// Native movements whose other side is not an address (ADR-0039): the history cannot
    /// be replayed with them.
    unaddressed: Vec<UnaddressedNative>,
    /// The address's native balance after each block read so far.
    balances: HashMap<u64, u128>,
    balance_reads: u32,
    /// Traced (amount, equivalent) already sent on per outflow (forward) or already traced
    /// back per target (backward), by position, transaction and other side (Tron histories
    /// give every transfer of a block the same position).
    emitted: HashMap<Spot, (u128, u128)>,
    /// The lower bound already sent on per outflow (forward) or traced back per target
    /// (backward).
    emitted_certain: HashMap<Spot, u128>,
    rest_lead: Option<usize>,
    /// Forward: the seed equivalent this key sent on beyond what its traced inflows now
    /// carry (its part of `over_allocated`, TRACING.md §4.5 rule 7).
    over: u128,
    parked_lead: Option<(usize, u128, u128)>,
    /// Backward: the outflows of this address whose funding is traced back, with the traced
    /// amount and equivalent, ordered by the position each was first reached with, then
    /// transaction, then recipient (TRACING.md §4.5, "target order"; so the first route, and
    /// the order they are traced back in, never depend on a hash map's order). One entry per
    /// transfer.
    targets: BTreeMap<Spot, Colour>,
    /// Backward: a contract (not a contract wallet) that ended as an endpoint: every step
    /// tests its traced payments not yet handled for a swap output, traced back through what
    /// the recipients gave for them (so the result never depends on which payment reached it
    /// first).
    swap: bool,
}

/// A transfer into a bridge that carried traced funds: transaction, sender, the transfer's
/// index and whether the transaction lookup numbered it (else a history did), the transfer's
/// amount and its traced share.
type IntoBridge = (String, Address, u32, bool, u128, u128);

pub struct AccountTracer<'a> {
    provider: &'a dyn AccountProvider,
    labels: &'a dyn LabelLookup,
    config: AccountTraceConfig,
    min_amount: u128,
    start: Option<Address>,
    /// Forward: the seed's transfers into the start address and the traced share of each
    /// (tx, sender, transfer amount, share), and their token: a start address that is a bridge
    /// reads its record of them (they are not flows of the trace).
    seed_into: (Option<Address>, Vec<IntoBridge>),
    keys: HashMap<Key, KeyState>,
    order: Vec<Key>,
    summaries: HashMap<Address, Result<AccountSummary, String>>,
    /// Facts read only to place unlisted ether (TRACING.md §4.5 rule 13 e): kept apart from
    /// `summaries`, so they never decide an address check (with checks off, or past the
    /// check budget, an address has no facts for the checks whatever placing read).
    placement_facts: HashMap<Address, Result<AccountSummary, String>>,
    txs: HashMap<String, AccountTx>,
    leads: Vec<AccountLead>,
    flows: Vec<AccountFlow>,
    /// For each flow (same order): the index of its transfer and whether the transaction
    /// lookup numbered it (else a history did), so bridge exits know each transfer.
    flow_spots: Vec<(u32, bool)>,
    labels_seen: Vec<LabelSeen>,
    small: Vec<AccountSmallBranch>,
    stats: AccountTraceStats,
    replays: u32,
    /// Swaps counted in `stats.swaps`: (transaction, address that swapped, contract). Funds
    /// that come back and are replayed through the same swap are not a second swap.
    swapped: HashSet<(String, Address, Address)>,
    /// Addresses whose unlisted ether was placed by balance (`stats.unlisted_placed`).
    placed: HashSet<Address>,
}

/// Trace an account-chain transfer forward or backward.
pub async fn trace_account(
    provider: &dyn AccountProvider,
    labels: &dyn LabelLookup,
    seed: AccountSeed,
    config: AccountTraceConfig,
    progress: &mut (dyn FnMut(Progress) + Send),
) -> Result<AccountTraceReport, ProviderError> {
    let chain = provider.chain();
    let tx = provider.tx(&seed.tx_hash).await?;
    // §4.5 rule 1: a transaction in no block has moved nothing yet (sources report it as not
    // succeeded) and can still be replaced or dropped; its transfers have no position or time.
    let Some(block) = &tx.block else {
        return Err(ProviderError::InvalidInput(match config.as_of_height {
            Some(h) => format!(
                "transaction {} is not confirmed: it is not in the chain as of block {h}",
                seed.tx_hash
            ),
            None => format!(
                "transaction {} is not confirmed: it is in no block yet, so it has moved nothing and can still be replaced or dropped",
                seed.tx_hash
            ),
        }));
    };
    if !tx.success {
        return Err(ProviderError::InvalidInput(format!(
            "transaction {} failed: it moved no value",
            seed.tx_hash
        )));
    }
    if let Some(h) = config.as_of_height
        && block.height > h
    {
        return Err(ProviderError::InvalidInput(format!(
            "transaction {} is in block {}, after block {h}: it did not exist yet",
            seed.tx_hash, block.height
        )));
    }
    let seed_transfers: Vec<_> = tx
        .transfers
        .iter()
        .filter(|t| t.to == seed.to && t.asset.contract == seed.token && t.from != t.to)
        .cloned()
        .collect();
    let Some(first) = seed_transfers.first() else {
        return Err(ProviderError::InvalidInput(format!(
            "transaction {} paid {} nothing in {}",
            seed.tx_hash,
            seed.to,
            seed.token
                .as_ref()
                .map(|t| format!("token {t}"))
                .unwrap_or_else(|| chain.native_symbol().into())
        )));
    };
    let seed_asset = first.asset.clone();
    let seed_from = first.from.clone();
    let total: u128 = seed_transfers
        .iter()
        .try_fold(0u128, |acc, t| acc.checked_add(t.amount.raw))
        .ok_or_else(|| {
            ProviderError::InvalidInput(format!(
                "the transfers of {} are too large to add up (typical of spam tokens)",
                seed.tx_hash
            ))
        })?;
    let seed_amount = match config.seed_share {
        Some(s) if s > total => {
            return Err(ProviderError::InvalidInput(format!(
                "the share to follow ({s}) is more than the transfer ({total})"
            )));
        }
        // Never read as "all of it": a continuation of nothing has nothing to follow.
        Some(0) => {
            return Err(ProviderError::InvalidInput(
                "the share to follow is 0: there is nothing to trace".into(),
            ));
        }
        Some(s) => s,
        None => total,
    };
    let min_amount = match config.min_amount {
        Some(m) if m > seed_amount => {
            return Err(ProviderError::InvalidInput(format!(
                "the minimum branch ({m}) is more than the traced amount ({seed_amount})"
            )));
        }
        Some(m) => m.max(1),
        None => (seed_amount / 1_000).max(1),
    };
    let mut t = AccountTracer {
        provider,
        labels,
        min_amount,
        start: (config.direction == Direction::Forward).then(|| seed.to.clone()),
        seed_into: (seed.token.clone(), Vec::new()),
        config,
        keys: HashMap::new(),
        order: Vec::new(),
        summaries: HashMap::new(),
        placement_facts: HashMap::new(),
        txs: HashMap::new(),
        leads: Vec::new(),
        flows: Vec::new(),
        flow_spots: Vec::new(),
        labels_seen: Vec::new(),
        small: Vec::new(),
        swapped: HashSet::new(),
        placed: HashSet::new(),
        stats: AccountTraceStats::default(),
        replays: 0,
    };
    t.txs.insert(tx.hash.clone(), tx.clone());
    t.stats.requests += 1;
    let time = tx.block.as_ref().map(|b| b.time);
    let weights: Vec<u128> = seed_transfers.iter().map(|t| t.amount.raw).collect();
    let shares = apportion(seed_amount, &weights);
    for (tr, share) in seed_transfers.iter().zip(shares) {
        if share == 0 {
            continue;
        }
        if t.config.direction == Direction::Forward {
            t.seed_into.1.push((
                tr.tx_hash.clone(),
                tr.from.clone(),
                tr.position().index,
                true,
                tr.amount.raw,
                share,
            ));
        }
        let colour = Colour {
            pos: tr.position(),
            tx_hash: tr.tx_hash.clone(),
            // The address next to it on the path: forward the sender, backward the recipient
            // (whose funding the sender's outflow is).
            from: Some(match t.config.direction {
                Direction::Forward => tr.from.clone(),
                Direction::Backward => tr.to.clone(),
            }),
            time,
            amount: share,
            equiv: share,
            // A continuation of funds already mixed starts as an allocation.
            certain: if t.config.mixed_in.is_some() {
                0
            } else {
                share
            },
            hop: 0,
            path: vec![tr.tx_hash.clone()],
            mixed_at: t.config.mixed_in.clone(),
            transfer: tr.amount.raw,
            lookup: true,
        };
        match t.config.direction {
            // Forward: the recipient holds the traced funds.
            Direction::Forward => {
                t.add_colour((seed.to.clone(), seed.token.clone()), &seed_asset, colour)
            }
            // Backward: the sender's outflow is what is traced back.
            Direction::Backward => {
                t.add_target((tr.from.clone(), seed.token.clone()), &seed_asset, colour)
            }
        }
    }
    t.run(progress).await;
    t.finish();
    if t.config.direction == Direction::Forward {
        t.bridge_exits().await;
    }
    let seed_text = format!("{} → {} ({})", seed.tx_hash, seed.to, seed_asset.symbol);
    Ok(AccountTraceReport {
        chain,
        direction: t.config.direction,
        seed: seed_text,
        seed_asset,
        seed_amount,
        seed_tx: tx.hash.clone(),
        seed_from: seed_from.clone(),
        seed_to: seed.to.clone(),
        seed_time: tx.block.as_ref().map(|b| b.time),
        seed_transfer_amount: total,
        min_amount,
        allocation: t.config.rule.as_str().to_string(),
        config: t.config,
        leads: t.leads,
        flows: t.flows,
        labels_seen: t.labels_seen,
        stats: t.stats,
        small_branches: t.small,
    })
}

impl<'a> AccountTracer<'a> {
    fn state(&mut self, key: &Key, asset: &Asset) -> &mut KeyState {
        if !self.keys.contains_key(key) {
            self.order.push(key.clone());
        }
        let st = self.keys.entry(key.clone()).or_default();
        if st.asset.is_none() {
            st.asset = Some(asset.clone());
        }
        st
    }

    /// Traced funds arrive at a key (forward). The same transfer reached again joins the
    /// traced inflow it already is, also when another source numbered it (TRACING.md §4.5).
    fn add_colour(&mut self, key: Key, asset: &Asset, mut c: Colour) {
        let st = self.state(&key, asset);
        st.pending += c.equiv.max(1);
        c.amount = c.amount.min(c.transfer);
        c.certain = c.certain.min(c.amount);
        let found = st
            .colours
            .iter()
            .position(|x| x.same_transfer(&c))
            .or_else(|| st.colours.iter().position(|x| x.renumbered(&c)));
        match found {
            Some(i) => st.colours[i].join(c),
            None => st.colours.push(c),
        }
    }

    /// An outflow whose funding is traced back (backward). The same transfer reached again is
    /// the same target, also under another position (a transaction lookup gives the
    /// transaction's place in its block, token histories do not) or another index (Tron): it
    /// keeps the position it was first reached with.
    fn add_target(&mut self, key: Key, asset: &Asset, mut c: Colour) {
        let st = self.state(&key, asset);
        st.pending += c.equiv.max(1);
        c.amount = c.amount.min(c.transfer);
        c.certain = c.certain.min(c.amount);
        let spot = st
            .targets
            .iter()
            .find(|(_, x)| x.same_transfer(&c))
            .or_else(|| st.targets.iter().find(|(_, x)| x.renumbered(&c)))
            .map(|(k, _)| k.clone());
        match spot {
            Some(k) => st.targets.get_mut(&k).expect("found").join(c),
            None => {
                st.targets
                    .insert((c.pos, c.tx_hash.clone(), c.from.clone()), c);
            }
        }
    }

    async fn run(&mut self, progress: &mut (dyn FnMut(Progress) + Send)) {
        let replay_budget = self
            .config
            .max_addresses
            .saturating_mul(REPLAYS_PER_ADDRESS);
        loop {
            // Largest pending traced value first, so a limited budget goes to the biggest flows.
            let next = self
                .order
                .iter()
                .filter(|k| self.keys[*k].pending > 0)
                .max_by_key(|k| self.keys[*k].pending)
                .cloned();
            let Some(key) = next else { break };
            progress(Progress {
                txs_examined: self.stats.histories,
                pending: self
                    .order
                    .iter()
                    .filter(|k| self.keys[*k].pending > 0)
                    .count(),
                leads: self.leads.len(),
            });
            self.keys.get_mut(&key).expect("known").pending = 0;
            if self.replays >= replay_budget {
                self.stats.budget_exhausted = true;
                self.terminate(&key, Terminate::Unexplored(StopReason::Budget));
                continue;
            }
            self.replays += 1;
            match self.config.direction {
                Direction::Forward => self.forward(&key).await,
                Direction::Backward => self.backward(&key).await,
            }
        }
    }

    // ---- lookups --------------------------------------------------------------------------

    fn check_budget(&self) -> u32 {
        self.config
            .max_addresses
            .saturating_mul(ACCOUNT_CHECKS_PER_ADDRESS)
            .max(20)
    }

    /// The address's summary, cached. `Ok(None)` when checks are off or their budget is spent.
    async fn summary(&mut self, a: &Address) -> Result<Option<AccountSummary>, String> {
        if let Some(r) = self.summaries.get(a) {
            return r.clone().map(Some);
        }
        if !self.config.check_addresses || self.stats.addresses_checked >= self.check_budget() {
            return Ok(None);
        }
        self.stats.addresses_checked += 1;
        let r = self.provider.account(a).await.map_err(|e| e.to_string());
        self.summaries.insert(a.clone(), r.clone());
        r.map(Some)
    }

    async fn tx(&mut self, hash: &str) -> Result<AccountTx, ProviderError> {
        if let Some(t) = self.txs.get(hash) {
            return Ok(t.clone());
        }
        self.stats.requests += 1;
        let t = self.provider.tx(hash).await?;
        self.txs.insert(hash.to_string(), t.clone());
        Ok(t)
    }

    /// The address's full history of the asset, oldest first. `Err(None)`: longer than the
    /// limit; `Err(Some(e))`: a data error.
    async fn history(&mut self, key: &Key) -> Result<History, Option<String>> {
        let (address, token) = key;
        let mut events = Vec::new();
        let mut unlisted = Vec::new();
        let mut unaddressed = Vec::new();
        let mut cursor: Option<String> = None;
        // Cursors already used: a source that hands one out twice would page forever.
        let mut seen = std::collections::HashSet::new();
        self.stats.histories += 1;
        loop {
            self.stats.requests += 1;
            let page = self
                .provider
                .history(address, token.as_ref(), cursor.as_deref())
                .await
                .map_err(|e| Some(e.to_string()))?;
            // As of a block: later movements had not happened. Pages run oldest first, so
            // once one reaches past it, no later page is needed.
            let as_of = self.config.as_of_height;
            let past = |h: u64| as_of.is_some_and(|a| h > a);
            let reached_end = page.transfers.iter().any(|t| past(t.block_height))
                || page.fees.iter().any(|f| past(f.block_height));
            // Unlisted ether wholly after the as-of block had not moved yet.
            unlisted.extend(page.unlisted.into_iter().filter(|u| !past(u.from_block)));
            unaddressed.extend(
                page.unaddressed
                    .into_iter()
                    .filter(|u| !past(u.block_height)),
            );
            for t in page.transfers {
                if past(t.block_height) {
                    continue;
                }
                if t.from == t.to {
                    continue; // a transfer to oneself moves nothing
                }
                let kind = if &t.to == address {
                    HKind::In(t.from.clone())
                } else if &t.from == address {
                    HKind::Out(t.to.clone())
                } else {
                    continue;
                };
                events.push(HEvent {
                    pos: t.position(),
                    tx_hash: t.tx_hash,
                    time: t.time,
                    kind,
                    amount: t.amount.raw,
                });
            }
            for f in page.fees {
                if f.amount > 0 && !past(f.block_height) {
                    events.push(HEvent {
                        pos: f.position(),
                        tx_hash: f.tx_hash,
                        time: f.time,
                        kind: HKind::Fee,
                        amount: f.amount,
                    });
                }
            }
            if events.len() as u32 > self.config.max_history {
                return Err(None);
            }
            if reached_end {
                break;
            }
            match page.next {
                Some(n) if seen.insert(n.clone()) => cursor = Some(n),
                Some(n) => {
                    return Err(Some(format!(
                        "the data source repeated a page of the history ({n})"
                    )));
                }
                None => break,
            }
        }
        let tron = self.provider.chain() == ct_core::Chain::Tron;
        events.sort_by(|a, b| {
            chain_order(tron, &a.pos, rank(&a.kind), &a.tx_hash).cmp(&chain_order(
                tron,
                &b.pos,
                rank(&b.kind),
                &b.tx_hash,
            ))
        });
        Ok(History {
            events,
            unlisted,
            unaddressed,
        })
    }

    /// Why the key's history cannot be replayed, if it cannot: the native coin moved between
    /// the address and something that is not an address (a Tron Bancor exchange's pool,
    /// ADR-0039), which no trace can follow; what the address held after it is unknown to
    /// the replay. Stated, never guessed: the trace stops here.
    fn unaddressed_stop(&self, key: &Key) -> Option<String> {
        if key.1.is_some() {
            return None;
        }
        let state = &self.keys[key];
        let first = state.unaddressed.first()?;
        let symbol = self.key_asset(key).symbol;
        let amount = ct_core::Amount::new(first.amount, self.key_asset(key).decimals);
        let more = state.unaddressed.len() - 1;
        Some(format!(
            "{amount} {symbol} {} {} in transaction {} (block {}){}: its other side is not an address, so the trace cannot follow it or replay this address's {symbol} after it",
            if first.inflow {
                "reached this address from"
            } else {
                "left this address into"
            },
            first.via,
            first.tx_hash,
            first.block_height,
            match more {
                0 => String::new(),
                1 => ", and once more by such an exchange".to_string(),
                n => format!(", and {n} more times by such exchanges"),
            },
        ))
    }

    /// Whether the address is a contract, from its facts (`None`: unknown).
    /// Uses the checks' facts when they were read; else reads its own, kept apart
    /// (`placement_facts`), never used by an address check.
    async fn is_contract(&mut self, a: &Address) -> Option<bool> {
        if let Some(r) = self
            .summaries
            .get(a)
            .or_else(|| self.placement_facts.get(a))
        {
            return r.as_ref().ok().map(|s| s.is_contract);
        }
        self.stats.requests += 1;
        let r = self.provider.account(a).await.map_err(|e| e.to_string());
        self.placement_facts.insert(a.clone(), r.clone());
        r.ok().map(|s| s.is_contract)
    }

    /// Place the key's unlisted ether by its balance (ADR-0026, `unlisted.rs`), so the
    /// replay can count it where it arrived: forward, what is none of the traced funds as
    /// untraced inflows; backward, each piece as a source of its own that cannot be followed
    /// (who paid it is not listed). Why the history cannot be replayed, if it cannot. Only
    /// for an address that is not a contract: its ether leaves only by its own (listed)
    /// transactions, so all its unlisted ether arrived; a contract's could also have left
    /// unlisted, and is not placed ([`Self::unlisted_stop`]).
    async fn place_unlisted(&mut self, key: &Key) -> Option<String> {
        if self.keys[key].unlisted.is_empty() || key.1.is_some() {
            return None;
        }
        // Backward there are no traced inflows; each inflow is a source of its own, so where
        // unlisted ether arrived among them matters too unless the rule only looks at what
        // the address held at each payment (pro rata, poison).
        // Forward, the traced inflows the replay counts: those below the hop limit. A traced
        // inflow at the limit counts as other funds in the replay (rule 5), so its ether is
        // placed like any other untraced inflow.
        let backward = self.config.direction == Direction::Backward;
        let max_hops = self.config.max_hops;
        let colours: Vec<Colour> = if backward {
            Vec::new()
        } else {
            self.keys[key]
                .colours
                .iter()
                .filter(|c| c.hop < max_hops)
                .cloned()
                .collect()
        };
        let inflows_order = backward
            && !matches!(
                self.config.rule,
                AllocationRule::ProRata | AllocationRule::Poison
            );
        if self.is_contract(&key.0).await != Some(false) {
            return self.unlisted_stop(key, &colours);
        }
        let history = self.keys[key].history.clone().unwrap_or_default();
        let listed: Vec<unlisted::Listed> = history
            .iter()
            .map(|e| match e.kind {
                HKind::In(_) => unlisted::Listed {
                    block: e.pos.block_height,
                    net: signed(e.amount),
                    marker: inflows_order,
                },
                HKind::Out(_) | HKind::Fee => unlisted::Listed {
                    block: e.pos.block_height,
                    net: -signed(e.amount),
                    marker: true,
                },
            })
            .collect();
        let arrivals: Vec<unlisted::Arrival> = colours
            .iter()
            .map(|c| unlisted::Arrival {
                block: c.pos.block_height,
                // The transfer itself arrived unlisted, whatever share of it is traced.
                unlisted: if in_history(&history, c) {
                    0
                } else {
                    c.transfer
                },
            })
            .collect();
        let state = self.keys.get_mut(key).expect("known");
        let pieces = state.unlisted.clone();
        let mut balances = std::mem::take(&mut state.balances);
        let before = state.balance_reads;
        let mut reads = before;
        let placed = unlisted::Placer {
            provider: self.provider,
            address: &key.0,
            balances: &mut balances,
            reads: &mut reads,
        }
        .place(&pieces, &listed, &arrivals, self.config.as_of_height)
        .await;
        self.stats.requests += reads - before;
        let state = self.keys.get_mut(key).expect("known");
        state.balances = balances;
        state.balance_reads = reads;
        match placed {
            Ok(p) => {
                if !p.other.is_empty() && self.placed.insert(key.0.clone()) {
                    self.stats.unlisted_placed += 1;
                }
                let state = self.keys.get_mut(key).expect("known");
                state.unlisted = p.pieces;
                state.other_unlisted = p.other;
                None
            }
            Err((u, why)) => {
                let then = match why {
                    unlisted::Why::SameBlock => {
                        ", in a block where the address also moved ether or traced funds reached it: their order within the block is unknown".to_string()
                    }
                    unlisted::Why::Left => ", so when it moved is unknown".to_string(),
                    unlisted::Why::Unread(e, a, b) => format!(
                        ", and its balance could not be read to place it in {} ({e})",
                        blocks_text(a, b)
                    ),
                    unlisted::Why::TooMany(a, b) => format!(
                        ", and placing it in {} would take more than {} balance reads",
                        blocks_text(a, b),
                        unlisted::MAX_BALANCE_READS
                    ),
                };
                Some(self.unlisted_text(key, &u) + &then)
            }
        }
    }

    /// "x ETH more reached this address in blocks a to b than …" for unlisted ether `u`.
    fn unlisted_text(&self, key: &Key, u: &UnlistedNative) -> String {
        let asset = self.key_asset(key);
        let blocks = blocks_text(u.from_block, u.to_block);
        format!(
            "{} {} {} this address in {blocks} than its listed transfers show (its balance says so); {} does not list ether moved by contracts",
            ct_core::Amount::new(u.amount, asset.decimals),
            asset.symbol,
            if u.inflow {
                "more reached"
            } else {
                "more left"
            },
            self.provider.name(),
        )
    }

    /// Why the key's history cannot be replayed (forward: `colours` are its traced inflows),
    /// if it cannot: ether moved that its source does not list (ADR-0026). A traced inflow the
    /// history lacks (a bridge arrival paid by a contract) accounts for unlisted ether arriving
    /// in its blocks when the amounts are equal; anything else stops the trace there, since
    /// what moved when is unknown.
    fn unlisted_stop(&self, key: &Key, colours: &[Colour]) -> Option<String> {
        let state = &self.keys[key];
        let history = state.history.as_deref().unwrap_or_default();
        for u in &state.unlisted {
            let added = sat_sum(
                colours
                    .iter()
                    .filter(|c| (u.from_block..=u.to_block).contains(&c.pos.block_height))
                    .filter(|c| !in_history(history, c))
                    .map(|c| c.transfer),
            );
            if u.inflow && added == u.amount {
                continue;
            }
            return Some(self.unlisted_text(key, u) + ", so when it moved is unknown");
        }
        None
    }

    fn stops_at(&self, label: &Label) -> bool {
        label.category.is_endpoint()
            && !sanctioned_individual(label)
            && label.claim.confidence() >= self.config.stop_confidence
    }

    /// A perpetrator's or a person's wallet: followed through, whatever its activity.
    fn followed_through(&self, label: &Label) -> bool {
        (!label.category.is_endpoint() || sanctioned_individual(label))
            && label.claim.confidence() >= self.config.stop_confidence
    }

    /// Whether the key's address is labelled as a perpetrator's or a person's wallet.
    fn labelled_followed(&self, key: &Key) -> bool {
        self.labels
            .lookup(&key.0)
            .is_some_and(|l| self.followed_through(&l))
    }

    fn saw_label(&mut self, label: Label) {
        if !self.labels_seen.iter().any(|l| l.address == label.address) {
            self.labels_seen.push(LabelSeen {
                address: label.address,
                entity: label.entity,
                category: label.category,
                claim: label.claim,
            });
        }
    }

    // ---- leads ----------------------------------------------------------------------------

    fn push_flow(&mut self, flow: AccountFlow, index: u32, lookup: bool) {
        self.flows.push(flow);
        self.flow_spots.push((index, lookup));
    }

    fn key_asset(&self, key: &Key) -> Asset {
        self.keys[key].asset.clone().expect("asset known")
    }

    /// Ends a key: every traced inflow (forward) or traced outflow (backward) goes into one lead.
    fn terminate(&mut self, key: &Key, how: Terminate) {
        let asset = self.key_asset(key);
        let st = &self.keys[key];
        let items: Vec<Colour> = match self.config.direction {
            Direction::Forward => st.colours.clone(),
            Direction::Backward => st.targets.values().cloned().collect(),
        };
        let mixed_in = items.iter().find_map(|c| c.mixed_at.clone());
        // Earlier replays (or swaps traced back) may already have sent part of these funds
        // on, and part may still be held: only the rest ends here.
        let sent: (u128, u128) = st.emitted.values().fold((0u128, 0u128), |acc, v| {
            (acc.0.saturating_add(v.0), acc.1.saturating_add(v.1))
        });
        let rest = st
            .rest_lead
            .map(|i| (self.leads[i].amount, self.leads[i].seed_equivalent))
            .unwrap_or_default();
        let amount = items
            .iter()
            .map(|c| c.amount)
            .fold(0u128, u128::saturating_add)
            .saturating_sub(sent.0.saturating_add(rest.0));
        let equiv = items
            .iter()
            .map(|c| c.equiv)
            .fold(0u128, u128::saturating_add)
            .saturating_sub(sent.1.saturating_add(rest.1));
        // Sure funds that arrived, less everything that may have left or is still held.
        let certain = items
            .iter()
            .map(|c| c.certain)
            .fold(0u128, u128::saturating_add)
            .saturating_sub(sent.0.saturating_add(rest.0))
            .min(amount);
        // Sent on or held beyond what reached it: the key's part of `over_allocated`.
        let surplus = sent
            .1
            .saturating_add(rest.1)
            .saturating_sub(sat_sum(items.iter().map(|c| c.equiv)));
        let terminal = st.terminal.clone();
        // The lead's time: the earliest of every traced amount that reached the key (the
        // route's own time may be later).
        let first_time = items.iter().filter_map(|c| c.time).min();
        self.set_over(key, surplus);
        if let Some(term) = terminal {
            // More funds reached a key that already ended: its lead takes them. Its route
            // stays; its time is again the earliest, which funds reaching it now can move back.
            let lead = &mut self.leads[term.lead];
            lead.amount = amount;
            lead.seed_equivalent = equiv;
            lead.certain = certain;
            lead.first_time = first_time;
            self.note_mixing(term.lead, mixed_in);
            return;
        }
        // Funds parked here at the hop limit end here too (they are at this address).
        if let Some((i, _, _)) = self.keys[key].parked_lead {
            self.leads[i].amount = 0;
            self.leads[i].seed_equivalent = 0;
            self.keys.get_mut(key).expect("known").parked_lead = None;
        }
        let main = items
            .iter()
            .min_by_key(|c| c.hop)
            .cloned()
            .expect("a key has traced funds before it ends");
        let (kind, title, category, claim) = match how {
            Terminate::Unexplored(stop) => {
                let title = match &stop {
                    StopReason::HopLimit => "Not followed: hop limit reached".to_string(),
                    StopReason::Budget => "Not followed: budget used up".to_string(),
                    StopReason::Error(e) => format!("Not followed: data error ({e})"),
                    StopReason::Stopped => "Not followed: trace stopped by you".to_string(),
                    StopReason::Unlisted(e) => format!("Not followed: {e}"),
                };
                (
                    LeadKind::Unexplored { stop },
                    title,
                    None,
                    amount_claim(&mixed_in, self.config.rule),
                )
            }
            Terminate::Endpoint {
                title,
                category,
                claim,
            } => (LeadKind::Endpoint, title, Some(category), claim),
            Terminate::Origin { title, claim } => (LeadKind::Mined, title, None, claim),
            Terminate::Burned { title } => (LeadKind::Burned, title, None, Claim::Fact),
            // Only reached with a lead in place (handled above).
            Terminate::Absorb => return,
        };
        let confidence = claim.confidence();
        self.leads.push(AccountLead {
            kind,
            title,
            category,
            address: Some(key.0.clone()),
            via: main.from.clone(),
            tx_hash: Some(main.tx_hash.clone()),
            asset,
            amount,
            seed_equivalent: equiv,
            certain,
            first_time,
            hops: main.hop,
            confidence,
            claim,
            path: main.path.clone(),
            mixed_in,
            bridge_exits: Vec::new(),
        });
        let lead = self.leads.len() - 1;
        let st = self.keys.get_mut(key).expect("known");
        st.decided = true;
        st.terminal = Some(Terminal { lead });
    }

    /// A lead that takes more funds after it was made: once any of them were mixed with other
    /// funds, its amount is an allocation (and a lead whose claim was only about the amount,
    /// funds at rest or not followed, becomes an inference about it).
    fn note_mixing(&mut self, lead: usize, mixed_in: Option<String>) {
        let rule = self.config.rule;
        let l = &mut self.leads[lead];
        let Some(m) = mixed_in else { return };
        if l.mixed_in.is_some() {
            return;
        }
        l.mixed_in = Some(m.clone());
        if l.claim == Claim::Fact
            && matches!(l.kind, LeadKind::AtRest | LeadKind::Unexplored { .. })
        {
            l.claim = match l.kind {
                LeadKind::AtRest => rest_claim(&Some(m), rule),
                _ => amount_claim(&Some(m), rule),
            };
            l.confidence = l.claim.confidence();
        }
    }

    /// Endpoint, origin or stop decided from labels and the address's summary (no history).
    async fn classify(&mut self, key: &Key, exempt: bool) -> Option<Terminate> {
        let address = key.0.clone();
        // Before labels: some packs name the zero address, which would hide every mint/burn.
        if is_mint(&address) {
            let symbol = self.key_asset(key).symbol;
            return Some(match self.config.direction {
                // On OP Stack chains ether "from the zero address" is a deposit's mint: ether
                // the portal took on Ethereum (ADR-0026).
                Direction::Backward if key.1.is_none() && self.provider.chain().is_op_stack() => {
                    Terminate::Origin {
                        title: format!(
                            "Brought from Ethereum: {symbol} credited by a deposit through the {} portal",
                            self.provider.chain().display_name()
                        ),
                        claim: Claim::Fact,
                    }
                }
                Direction::Backward => Terminate::Origin {
                    title: format!("Newly issued {symbol}"),
                    claim: Claim::Fact,
                },
                Direction::Forward => Terminate::Burned {
                    title: format!("Destroyed: {symbol} sent to the zero address (burned)"),
                },
            });
        }
        let label = self.labels.lookup(&address);
        let mut followed = false;
        // The start address is followed whatever its label (the investigator chose it), unless
        // it holds contract code: then, as anywhere else, its label is the endpoint (a bridge's
        // deposit records are read for it), not "sent to a contract".
        let mut start_label = None;
        if let Some(l) = label.clone() {
            if self.stops_at(&l) {
                let end = Terminate::Endpoint {
                    title: label_title(&l),
                    category: l.category,
                    claim: l.claim.clone(),
                };
                if !exempt {
                    self.saw_label(l);
                    return Some(end);
                }
                start_label = Some(end);
            }
            followed = self.followed_through(&l);
            self.saw_label(l);
        }
        match self.summary(&address).await {
            Err(e) => {
                return Some(Terminate::Unexplored(StopReason::Error(format!(
                    "could not check {address}: {e}"
                ))));
            }
            Ok(Some(s)) => {
                // A smart-contract wallet (Safe) holds its owners' funds like a plain address:
                // followed, not an endpoint.
                if s.is_contract && !contract_wallet(&s) {
                    return Some(start_label.unwrap_or_else(|| contract_endpoint(&s)));
                }
                if !exempt
                    && !followed
                    && let Some(hint) = service_from_account(&s)
                    && hint.confidence >= self.config.stop_confidence
                {
                    return Some(Terminate::Endpoint {
                        title: "Likely service (busy wallet)".into(),
                        category: EntityCategory::UnknownService,
                        claim: Claim::Inference {
                            heuristic: "service.busy_wallet".into(),
                            confidence: hint.confidence,
                            evidence: hint.evidence,
                        },
                    });
                }
            }
            Ok(None) => {}
        }
        if followed {
            return None;
        }
        None
    }

    /// Loads the key's history once; ends the key if it cannot be loaded or is too long. A
    /// history past the limit is a likely service's (busy wallet), except at an `exempt`
    /// address (the start, or a wallet labelled as a perpetrator's or a person's): there it is
    /// reported as not followed, never as a service.
    async fn ensure_history(&mut self, key: &Key, exempt: bool) -> bool {
        if self.keys[key].history.is_some() {
            return true;
        }
        if self.stats.histories >= self.config.max_addresses {
            self.stats.budget_exhausted = true;
            self.terminate(key, Terminate::Unexplored(StopReason::Budget));
            return false;
        }
        match self.history(key).await {
            Ok(h) => {
                let state = self.keys.get_mut(key).expect("known");
                state.history = Some(h.events);
                state.unlisted = h.unlisted;
                state.unaddressed = h.unaddressed;
                true
            }
            Err(Some(e)) => {
                self.terminate(key, Terminate::Unexplored(StopReason::Error(e)));
                false
            }
            Err(None) if exempt => {
                self.terminate(
                    key,
                    Terminate::Unexplored(StopReason::Error(format!(
                        "the address has more than {} movements of {}; raise the history limit",
                        self.config.max_history,
                        self.key_asset(key).symbol
                    ))),
                );
                false
            }
            Err(None) => {
                let symbol = self.key_asset(key).symbol;
                self.terminate(
                    key,
                    Terminate::Endpoint {
                        title: "Likely service (busy wallet)".into(),
                        category: EntityCategory::UnknownService,
                        claim: Claim::Inference {
                            heuristic: "service.busy_wallet".into(),
                            confidence: Confidence::Medium,
                            evidence: vec![format!(
                                "the address has more than {} movements of {symbol} (busy wallet)",
                                self.config.max_history
                            )],
                        },
                    },
                );
                false
            }
        }
    }

    // ---- forward --------------------------------------------------------------------------

    async fn forward(&mut self, key: &Key) {
        if self.keys[key].terminal.is_some() {
            self.terminate(key, Terminate::Absorb);
            return;
        }
        let exempt = self.start.as_ref() == Some(&key.0);
        if !self.keys[key].decided {
            self.keys.get_mut(key).expect("known").decided = true;
            if let Some(end) = self.classify(key, exempt).await {
                self.terminate(key, end);
                return;
            }
        }
        // Funds at the hop limit are not followed (they are reported at the end unless a
        // shorter route reached the same inflow).
        let max_hops = self.config.max_hops;
        if self.keys[key].colours.iter().all(|c| c.hop >= max_hops) {
            self.park(key);
            return;
        }
        let named = exempt || self.labelled_followed(key);
        if !self.ensure_history(key, named).await {
            return;
        }
        if !exempt && let Some(end) = self.deposit_check(key).await {
            self.terminate(key, end);
            return;
        }
        if let Some(why) = self.unaddressed_stop(key) {
            self.terminate(key, Terminate::Unexplored(StopReason::Unlisted(why)));
            return;
        }
        if let Some(why) = self.place_unlisted(key).await {
            self.terminate(key, Terminate::Unexplored(StopReason::Unlisted(why)));
            return;
        }
        self.replay_forward(key).await;
        self.park(key);
    }

    /// Reports traced inflows at the hop limit as "not followed".
    fn park(&mut self, key: &Key) {
        let max_hops = self.config.max_hops;
        let parked: Vec<Colour> = self.keys[key]
            .colours
            .iter()
            .filter(|c| c.hop >= max_hops)
            .cloned()
            .collect();
        let amount = sat_sum(parked.iter().map(|c| c.amount));
        let equiv = sat_sum(parked.iter().map(|c| c.equiv));
        let certain = sat_sum(parked.iter().map(|c| c.certain));
        match self.keys[key].parked_lead {
            // Always what is parked now: an inflow first reached by a long route and later
            // by a shorter one is followed, and leaves this lead. So does its route: the lead
            // never names a transfer whose funds were followed.
            Some((i, _, _)) => {
                let lead = &mut self.leads[i];
                lead.amount = amount;
                lead.seed_equivalent = equiv;
                lead.certain = certain;
                if let Some(main) = parked.iter().min_by_key(|c| c.hop) {
                    lead.via = main.from.clone();
                    lead.tx_hash = Some(main.tx_hash.clone());
                    lead.first_time = main.time;
                    lead.hops = main.hop;
                    lead.path = main.path.clone();
                }
                self.keys.get_mut(key).expect("known").parked_lead = Some((i, amount, equiv));
                self.note_mixing(i, parked.iter().find_map(|c| c.mixed_at.clone()));
            }
            None if parked.is_empty() => {}
            None => {
                let main = parked
                    .iter()
                    .min_by_key(|c| c.hop)
                    .expect("non-empty")
                    .clone();
                let mixed_in = parked.iter().find_map(|c| c.mixed_at.clone());
                self.leads.push(AccountLead {
                    kind: LeadKind::Unexplored {
                        stop: StopReason::HopLimit,
                    },
                    title: "Not followed: hop limit reached".into(),
                    category: None,
                    address: Some(key.0.clone()),
                    via: main.from.clone(),
                    tx_hash: Some(main.tx_hash.clone()),
                    asset: self.key_asset(key),
                    amount,
                    seed_equivalent: equiv,
                    certain,
                    first_time: main.time,
                    hops: main.hop,
                    confidence: amount_claim(&mixed_in, self.config.rule).confidence(),
                    claim: amount_claim(&mixed_in, self.config.rule),
                    path: main.path,
                    mixed_in,
                    bridge_exits: Vec::new(),
                });
                let i = self.leads.len() - 1;
                self.keys.get_mut(key).expect("known").parked_lead = Some((i, amount, equiv));
            }
        }
    }

    /// The deposit-address pattern: everything forwarded to one busy or labelled wallet.
    async fn deposit_check(&mut self, key: &Key) -> Option<Terminate> {
        let history = self.keys[key].history.clone()?;
        let mut dest: Option<Address> = None;
        for e in &history {
            if let HKind::Out(to) = &e.kind {
                match &dest {
                    None => dest = Some(to.clone()),
                    Some(d) if d == to => {}
                    Some(_) => return None,
                }
            }
        }
        let dest = dest?;
        let label = self.labels.lookup(&dest);
        // Only custodial services collect deposits: a wallet that always pays the same DEX
        // pool, bridge or protocol is swapping or bridging (decoded when replayed), not a
        // deposit address of it.
        if label
            .as_ref()
            .is_some_and(|l| self.stops_at(l) && !collects_deposits(l.category))
        {
            return None;
        }
        let labelled = label.as_ref().is_some_and(|l| self.stops_at(l));
        let busy = if labelled {
            true
        } else {
            match self.summary(&dest).await {
                Ok(Some(s)) => !s.is_contract && service_from_account(&s).is_some(),
                _ => false,
            }
        };
        let moves: Vec<Move<'_>> = history
            .iter()
            .filter_map(|e| match &e.kind {
                HKind::In(from) => Some(Move::In {
                    from,
                    amount: e.amount,
                }),
                HKind::Out(to) => Some(Move::Out {
                    to,
                    amount: e.amount,
                }),
                HKind::Fee => None,
            })
            .collect();
        let mut p = deposit_pattern(&moves, |d| *d == dest && busy)?;
        // Gas funding: a token deposit address gets its first native coin (to pay the sweep's
        // fee) from the service; from the collecting wallet itself, the link is strong.
        if key.1.is_some()
            && let Some(funder) = self.first_native_funder(&key.0).await
        {
            if funder == dest {
                p.evidence.push(format!(
                    "its first {} (for fees) came from {dest} too",
                    self.native_symbol()
                ));
                p.confidence = Confidence::High;
            } else {
                p.evidence.push(format!(
                    "its first {} (for fees) came from {funder}",
                    self.native_symbol()
                ));
            }
        }
        let mut evidence = p.evidence.clone();
        let (title, category, confidence) = match label.filter(|_| labelled) {
            Some(l) => {
                evidence.push(label_evidence(&l));
                let t = format!("Likely {}: deposit address", label_title(&l));
                let c = l.category;
                let conf = p.confidence.min(l.claim.confidence());
                self.saw_label(l);
                (t, c, conf)
            }
            None => (
                "Likely service: deposit address".to_string(),
                EntityCategory::UnknownService,
                p.confidence,
            ),
        };
        Some(Terminate::Endpoint {
            title,
            category,
            claim: Claim::Inference {
                heuristic: "account.deposit_address".into(),
                confidence,
                evidence,
            },
        })
    }

    fn native_symbol(&self) -> &'static str {
        self.provider.chain().native_symbol()
    }

    /// Who first sent the address native coin (one page of its native history).
    async fn first_native_funder(&mut self, address: &Address) -> Option<Address> {
        self.stats.requests += 1;
        let page = self.provider.history(address, None, None).await.ok()?;
        let as_of = self.config.as_of_height;
        page.transfers
            .into_iter()
            .filter(|t| as_of.is_none_or(|h| t.block_height <= h))
            .filter(|t| &t.to == address && &t.from != address && t.amount.raw > 0)
            .min_by_key(|t| t.position())
            .map(|t| t.from)
    }

    async fn replay_forward(&mut self, key: &Key) {
        let asset = self.key_asset(key);
        let history = self.keys[key].history.clone().unwrap_or_default();
        let max_hops = self.config.max_hops;
        let colours: Vec<Colour> = self.keys[key]
            .colours
            .iter()
            .filter(|c| c.hop < max_hops)
            .cloned()
            .collect();
        // The replayed timeline: history events, traced inflows coloured. An inflow the
        // history does not show (it should) is added where it happened.
        let mut timeline: Vec<(ChainPosition, Event, Option<usize>)> = Vec::new();
        // The transaction of each inflow entry (empty for outflows: they name their event).
        let mut inflow_tx: Vec<String> = Vec::new();
        let mut placed = vec![false; colours.len()];
        // Which history event each traced inflow is.
        let mut taken = vec![false; history.len()];
        let mut event_of: Vec<Option<usize>> = vec![None; colours.len()];
        for exact in [true, false] {
            for (ci, c) in colours.iter().enumerate() {
                if event_of[ci].is_some() {
                    continue;
                }
                let found = if exact {
                    history.iter().enumerate().position(|(i, e)| {
                        let HKind::In(from) = &e.kind else {
                            return false;
                        };
                        !taken[i]
                            && same_transfer(
                                (&c.pos, &c.tx_hash, c.from.as_ref()),
                                (&e.pos, &e.tx_hash, Some(from)),
                            )
                    })
                } else {
                    find_event(
                        &history,
                        true,
                        &c.tx_hash,
                        &c.pos,
                        c.from.as_ref(),
                        c.amount,
                        &taken,
                    )
                };
                if let Some(i) = found {
                    event_of[ci] = Some(i);
                    taken[i] = true;
                }
            }
        }
        for (hi, e) in history.iter().enumerate() {
            match &e.kind {
                HKind::In(_) => {
                    let mut left = e.amount;
                    for (ci, c) in colours.iter().enumerate() {
                        if !placed[ci] && event_of[ci] == Some(hi) {
                            // No more than the transfer carries (traced funds can come back
                            // through the seed transfer on Tron, where a block's inflows come
                            // first). The inflow's whole equivalent is still shared over its
                            // parts, so nothing is over-allocated.
                            let a = c.amount.min(left);
                            left -= a;
                            placed[ci] = true;
                            timeline.push((
                                e.pos,
                                Event::In {
                                    amount: a,
                                    colour: Some(ci),
                                },
                                None,
                            ));
                            inflow_tx.push(e.tx_hash.clone());
                        }
                    }
                    if left > 0 {
                        timeline.push((
                            e.pos,
                            Event::In {
                                amount: left,
                                colour: None,
                            },
                            None,
                        ));
                        inflow_tx.push(e.tx_hash.clone());
                    }
                }
                HKind::Out(_) | HKind::Fee => {
                    timeline.push((e.pos, Event::Out { amount: e.amount }, Some(hi)));
                    inflow_tx.push(String::new());
                }
            }
        }
        // Unlisted ether placed by balance that is none of the traced inflows: untraced,
        // after everything in the last block it arrived by (nothing it could be confused
        // with is in its blocks).
        for u in self.keys[key].other_unlisted.clone() {
            timeline.push((
                ChainPosition {
                    block_height: u.to_block,
                    tx_index: u32::MAX,
                    index: u32::MAX,
                },
                Event::In {
                    amount: u.amount,
                    colour: None,
                },
                None,
            ));
            inflow_tx.push(String::new());
        }
        // A key whose source lists unlisted ether: a traced inflow missing from the history
        // is a whole transfer that arrived unlisted (placing counted all of it, rule 27), so
        // the rest of it, beyond the traced part, is other funds where it arrived.
        let unlisted_key = !self.keys[key].unlisted.is_empty();
        for (ci, c) in colours.iter().enumerate() {
            if !placed[ci] {
                timeline.push((
                    c.pos,
                    Event::In {
                        amount: c.amount,
                        colour: Some(ci),
                    },
                    None,
                ));
                inflow_tx.push(c.tx_hash.clone());
                let rest = c.transfer.saturating_sub(c.amount);
                if unlisted_key && rest > 0 && !in_history(&history, c) {
                    timeline.push((
                        c.pos,
                        Event::In {
                            amount: rest,
                            colour: None,
                        },
                        None,
                    ));
                    inflow_tx.push(c.tx_hash.clone());
                }
            }
        }
        // Route order: a traced inflow reached this address after every transaction its route
        // went through before the one it arrived by, so it comes after this address's own
        // movements in them (the last of them in the history). On Ethereum it always does;
        // on Tron a block's inflows otherwise come first, and traced funds could pay for a
        // transaction they already went through (TRACING.md §4.5, "Route order").
        let after: Vec<Option<usize>> = colours
            .iter()
            .map(|c| {
                history
                    .iter()
                    .rposition(|e| e.tx_hash != c.tx_hash && c.path.contains(&e.tx_hash))
            })
            .collect();
        // In the history's chain order (stable: within one position history order is kept;
        // added inflows come after). Each entry's transaction and kind: from its history
        // event, or for an added inflow, from its colour; a traced inflow that must come
        // after a movement of its route comes right after it.
        let tron = self.provider.chain() == ct_core::Chain::Tron;
        let mut order: Vec<usize> = (0..timeline.len()).collect();
        {
            let at = |hi: usize| {
                let e = &history[hi];
                chain_order(tron, &e.pos, rank(&e.kind), &e.tx_hash)
            };
            let key_of = |i: usize| {
                let (pos, e, hist) = &timeline[i];
                let own = match (hist, e) {
                    (Some(hi), _) => (at(*hi), 0u8),
                    (None, _) => (chain_order(tron, pos, 0, inflow_tx[i].as_str()), 0u8),
                };
                match e {
                    Event::In {
                        colour: Some(ci), ..
                    } => match after[*ci] {
                        Some(hi) => own.max((at(hi), 1)),
                        None => own,
                    },
                    _ => own,
                }
            };
            order.sort_by(|a, b| key_of(*a).cmp(&key_of(*b)));
        }
        let timeline: Vec<(ChainPosition, Event, Option<usize>)> =
            order.into_iter().map(|i| timeline[i]).collect();
        let events: Vec<Event> = timeline.iter().map(|(_, e, _)| *e).collect();
        let alloc = allocate(&events, colours.len(), self.config.rule);
        // What each outflow (and the end) carries of sure traced funds, whatever the rule.
        let bounds = lower_bounds(
            &events
                .iter()
                .map(|e| match *e {
                    Event::In {
                        amount,
                        colour: Some(ci),
                    } => {
                        let sure = colours[ci].certain.min(amount);
                        Bound::In {
                            sure,
                            other: amount - sure,
                        }
                    }
                    Event::In {
                        amount,
                        colour: None,
                    } => Bound::In {
                        sure: 0,
                        other: amount,
                    },
                    Event::Out { amount } => Bound::Out { amount },
                })
                .collect::<Vec<_>>(),
        );
        if alloc.shortfall > 0 {
            self.stats.shortfalls += 1;
        }
        // Seed equivalents follow each colour's amounts.
        let mut equiv_parts: Vec<Vec<u128>> = Vec::new();
        let mut where_parts: Vec<Vec<usize>> = Vec::new();
        for (ci, c) in colours.iter().enumerate() {
            let mut weights = Vec::new();
            let mut at = Vec::new();
            for (i, p) in alloc.parts.iter().enumerate() {
                if let Some((_, a)) = p.iter().find(|(k, _)| *k == ci) {
                    weights.push(*a);
                    at.push(i);
                }
            }
            weights.push(
                alloc
                    .end
                    .iter()
                    .find(|(k, _)| *k == ci)
                    .map_or(0, |(_, a)| *a),
            );
            at.push(usize::MAX);
            equiv_parts.push(apportion(c.equiv, &weights));
            where_parts.push(at);
        }
        let equiv_of = |ci: usize, event: usize| -> u128 {
            where_parts[ci]
                .iter()
                .position(|e| *e == event)
                .map_or(0, |j| equiv_parts[ci][j])
        };
        // The seed equivalent each outflow carries in this replay (none: 0).
        let mut carried: HashMap<Spot, u128> = HashMap::new();
        for (i, (pos, _, hist)) in timeline.iter().enumerate() {
            let Some(hi) = hist else { continue };
            if alloc.parts[i].is_empty() {
                continue;
            }
            let amount = sat_sum(alloc.parts[i].iter().map(|(_, a)| *a));
            let equiv = sat_sum(alloc.parts[i].iter().map(|(c, _)| equiv_of(*c, i)));
            let side = match &history[*hi].kind {
                HKind::Out(to) => Some(to.clone()),
                _ => None,
            };
            let spot = (*pos, history[*hi].tx_hash.clone(), side);
            let (sent_a, sent_e) = self.keys[key]
                .emitted
                .get(&spot)
                .copied()
                .unwrap_or_default();
            carried.insert(spot.clone(), equiv);
            let (da, de) = (amount.saturating_sub(sent_a), equiv.saturating_sub(sent_e));
            if da == 0 && de == 0 {
                continue;
            }
            let sure = bounds[i].min(amount);
            let sent_c = self.keys[key]
                .emitted_certain
                .get(&spot)
                .copied()
                .unwrap_or_default();
            let dc = sure.saturating_sub(sent_c).min(da);
            let st = self.keys.get_mut(key).expect("known");
            st.emitted
                .insert(spot.clone(), (sent_a.max(amount), sent_e.max(equiv)));
            st.emitted_certain.insert(spot, sent_c + dc);
            let main_ci = alloc.parts[i]
                .iter()
                .max_by_key(|(_, a)| *a)
                .map(|(c, _)| *c)
                .expect("non-empty");
            let main = colours[main_ci].clone();
            let event = history[*hi].clone();
            let mixed_at = colours
                .iter()
                .enumerate()
                .filter(|(ci, _)| alloc.parts[i].iter().any(|(k, _)| k == ci))
                .find_map(|(_, c)| c.mixed_at.clone())
                // Mixed under the rule, or more of it traced than every rule carries: either
                // way the amount is the rule's allocation, not a fact (TRACING.md §5).
                .or_else(|| (alloc.mixed[i] || sure < amount).then(|| event.tx_hash.clone()));
            match &event.kind {
                HKind::Fee => self.stats.fees += de,
                HKind::Out(to) => {
                    self.emit_out(key, &asset, &event, to, (da, de, dc), &main, mixed_at)
                        .await
                }
                HKind::In(_) => {}
            }
        }
        // Sent on beyond what the outflows now carry: a correction that cannot be taken back.
        let over = sat_sum(self.keys[key].emitted.iter().map(|(spot, (_, sent_e))| {
            sent_e.saturating_sub(carried.get(spot).copied().unwrap_or(0))
        }));
        self.set_over(key, over);
        // What is still held.
        let rest_amount = sat_sum(alloc.end.iter().map(|(_, a)| *a));
        let rest_equiv = sat_sum((0..colours.len()).map(|ci| equiv_of(ci, usize::MAX)));
        let rest_certain = bounds.last().copied().unwrap_or(0).min(rest_amount);
        self.set_rest(
            key,
            &asset,
            (rest_amount, rest_equiv, rest_certain),
            &colours,
            &alloc,
        );
    }

    /// The key's part of `over_allocated` is now `over`.
    fn set_over(&mut self, key: &Key, over: u128) {
        let old = std::mem::replace(&mut self.keys.get_mut(key).expect("known").over, over);
        self.stats.over_allocated = self.stats.over_allocated - old + over;
    }

    fn set_rest(
        &mut self,
        key: &Key,
        asset: &Asset,
        (amount, equiv, certain): (u128, u128, u128),
        colours: &[Colour],
        alloc: &super::allocate::Allocation,
    ) {
        let held: Vec<&Colour> = colours
            .iter()
            .enumerate()
            .filter(|(ci, _)| alloc.end.iter().any(|(k, _)| k == ci))
            .map(|(_, c)| c)
            .collect();
        let main = held
            .iter()
            .min_by_key(|c| c.hop)
            .map(|c| (*c).clone())
            .or_else(|| colours.first().cloned())
            .expect("traced funds");
        // Still held, but the address also held other funds since they arrived (or an
        // inflow was already an allocation): the amount is an allocation. `certain < amount`
        // is a guard only: a held inflow with less than its amount certain already carries a
        // mixing point, and sure funds held next to other funds make every rule mix (no case
        // is known where it decides).
        let mixed_in = held.iter().find_map(|c| c.mixed_at.clone()).or_else(|| {
            (alloc.end_mixed || alloc.mixed.iter().any(|m| *m) || certain < amount)
                .then(|| main.tx_hash.clone())
        });
        if let Some(i) = self.keys[key].rest_lead {
            self.leads[i].amount = amount;
            self.leads[i].seed_equivalent = equiv;
            self.leads[i].certain = certain;
            self.note_mixing(i, mixed_in);
            return;
        }
        if amount == 0 && equiv == 0 {
            return;
        }
        let claim = rest_claim(&mixed_in, self.config.rule);
        self.leads.push(AccountLead {
            kind: LeadKind::AtRest,
            title: match self.config.as_of_height {
                Some(h) => format!("Funds at rest (still held as of block {h})"),
                None => "Funds at rest (still held)".into(),
            },
            category: None,
            address: Some(key.0.clone()),
            via: main.from.clone(),
            tx_hash: Some(main.tx_hash.clone()),
            asset: asset.clone(),
            amount,
            seed_equivalent: equiv,
            certain,
            first_time: main.time,
            hops: main.hop,
            confidence: claim.confidence(),
            claim,
            path: main.path.clone(),
            mixed_in,
            bridge_exits: Vec::new(),
        });
        let i = self.leads.len() - 1;
        self.keys.get_mut(key).expect("known").rest_lead = Some(i);
    }

    /// Follows the traced part of one outgoing transfer: to its recipient, or through a swap.
    #[allow(clippy::too_many_arguments)]
    async fn emit_out(
        &mut self,
        key: &Key,
        asset: &Asset,
        event: &HEvent,
        to: &Address,
        (amount, equiv, certain): (u128, u128, u128),
        main: &Colour,
        mixed_at: Option<String>,
    ) {
        let hop = main.hop + 1;
        let mut path = main.path.clone();
        if path.last() != Some(&event.tx_hash) {
            path.push(event.tx_hash.clone());
        }
        if equiv < self.min_amount {
            self.stats.below_threshold += equiv;
            self.small.push(AccountSmallBranch {
                tx_hash: event.tx_hash.clone(),
                from: key.0.clone(),
                to: to.clone(),
                asset: asset.clone(),
                amount,
                seed_equivalent: equiv,
                hop,
                mixed_in: mixed_at.clone(),
            });
            return;
        }
        // A swap: sent to a contract that paid this address another asset in the same tx.
        if let Some(s) = self.swap_contract(to).await
            && let Ok(tx) = self.tx(&event.tx_hash).await
        {
            let address = &key.0;
            let sent: u128 = tx
                .transfers
                .iter()
                .filter(|t| &t.from == address && t.asset.contract == asset.contract)
                // Saturating: spam-token amounts near 2^128 stop at u128::MAX, which only
                // lowers the share applied to what came back (never above it).
                .fold(0u128, |acc, t| acc.saturating_add(t.amount.raw))
                .max(event.amount);
            let received: Vec<_> = tx
                .transfers
                .iter()
                .filter(|t| {
                    &t.to == address && t.asset.contract != asset.contract && t.amount.raw > 0
                })
                .cloned()
                .collect();
            if !received.is_empty() {
                self.count_swap(&event.tx_hash, &key.0, to);
                let via = self
                    .labels
                    .lookup(to)
                    .map(|l| label_title(&l))
                    .or_else(|| s.contract_name.clone())
                    .unwrap_or_else(|| format!("contract {to}"));
                let mixed = mixed_at.or_else(|| Some(event.tx_hash.clone()));
                let swap_via = SwapVia {
                    contract: to.clone(),
                    name: self
                        .labels
                        .lookup(to)
                        .map(|l| label_title(&l))
                        .or_else(|| s.contract_name.clone()),
                };
                self.push_flow(
                    AccountFlow {
                        tx_hash: event.tx_hash.clone(),
                        hop,
                        time: Some(event.time),
                        from: address.clone(),
                        to: to.clone(),
                        asset: asset.clone(),
                        amount,
                        transfer_amount: event.amount,
                        seed_equivalent: equiv,
                        certain,
                        role: AccountFlowRole::Payment,
                        note: Some(format!("swapped via {via}")),
                        mixed_in: mixed.clone(),
                        swap: Some(swap_via.clone()),
                    },
                    event.pos.index,
                    false,
                );
                let shares = apportion(equiv, &vec![1; received.len()]);
                for (r, share) in received.iter().zip(shares) {
                    let got = mul_div(r.amount.raw, amount, sent);
                    self.push_flow(
                        AccountFlow {
                        tx_hash: event.tx_hash.clone(),
                        hop,
                        time: Some(event.time),
                        from: r.from.clone(),
                        to: address.clone(),
                        asset: r.asset.clone(),
                        amount: got,
                        transfer_amount: r.amount.raw,
                        seed_equivalent: share,
                        // What came back is an allocation (ADR-0012).
                        certain: 0,
                        role: AccountFlowRole::Swap,
                        note: Some(format!(
                            "{} {} swapped for {} via {via}: the traced share of what was sent, applied to what came back",
                            asset.symbol, "funds", r.asset.symbol
                        )),
                        mixed_in: mixed.clone(),
                        swap: Some(swap_via.clone()),
                    },
                        r.position().index, true,
                    );
                    self.add_colour(
                        (address.clone(), r.asset.contract.clone()),
                        &r.asset,
                        Colour {
                            pos: r.position(),
                            tx_hash: r.tx_hash.clone(),
                            from: Some(r.from.clone()),
                            time: Some(r.time),
                            amount: got,
                            equiv: share,
                            certain: 0,
                            hop,
                            path: path.clone(),
                            mixed_at: mixed.clone(),
                            transfer: r.amount.raw,
                            lookup: true,
                        },
                    );
                }
                return;
            }
        }
        self.push_flow(
            AccountFlow {
                tx_hash: event.tx_hash.clone(),
                hop,
                time: Some(event.time),
                from: key.0.clone(),
                to: to.clone(),
                asset: asset.clone(),
                amount,
                transfer_amount: event.amount,
                seed_equivalent: equiv,
                certain,
                role: AccountFlowRole::Payment,
                note: None,
                mixed_in: mixed_at.clone(),
                swap: None,
            },
            event.pos.index,
            false,
        );
        self.add_colour(
            (to.clone(), key.1.clone()),
            asset,
            Colour {
                pos: event.pos,
                tx_hash: event.tx_hash.clone(),
                from: Some(key.0.clone()),
                time: Some(event.time),
                amount,
                equiv,
                certain,
                hop,
                path,
                mixed_at,
                transfer: event.amount,
                lookup: false,
            },
        );
    }

    // ---- backward -------------------------------------------------------------------------

    async fn backward(&mut self, key: &Key) {
        if self.keys[key].swap {
            self.backward_swap(key).await;
        }
        if self.keys[key].terminal.is_some() {
            self.terminate(key, Terminate::Absorb);
            return;
        }
        if !self.keys[key].decided {
            self.keys.get_mut(key).expect("known").decided = true;
            if let Some(end) = self.classify(key, false).await {
                // A contract that paid the traced funds in a swap: traced back through what
                // the recipient gave for them in the same transaction. What it paid otherwise
                // ends there. The same contracts as forward (a busy plain wallet ends as its
                // endpoint without the test); the test is repeated at every later step, for
                // payments that reach it then.
                if matches!(end, Terminate::Endpoint { .. })
                    && self.swap_contract(&key.0).await.is_some()
                {
                    self.keys.get_mut(key).expect("known").swap = true;
                    self.backward_swap(key).await;
                }
                self.terminate(key, end);
                return;
            }
        }
        let max_hops = self.config.max_hops;
        if self.keys[key].targets.values().all(|c| c.hop >= max_hops) {
            self.terminate(key, Terminate::Unexplored(StopReason::HopLimit));
            return;
        }
        let named = self.labelled_followed(key);
        if !self.ensure_history(key, named).await {
            return;
        }
        if let Some(why) = self.unaddressed_stop(key) {
            self.terminate(key, Terminate::Unexplored(StopReason::Unlisted(why)));
            return;
        }
        // Backward every inflow counts: unlisted ether is placed by the balance where it
        // arrived, or the trace stops here.
        if let Some(why) = self.place_unlisted(key).await {
            self.terminate(key, Terminate::Unexplored(StopReason::Unlisted(why)));
            return;
        }
        let asset = self.key_asset(key);
        let history = self.keys[key].history.clone().unwrap_or_default();
        let mut others = self.keys[key].other_unlisted.clone();
        others.sort_by_key(|u| u.to_block);
        // Every inflow is its own colour; the replay splits each outflow by where it came
        // from. The history's inflows come first, then the unlisted ether placed by balance,
        // each after everything in the last block it arrived by (nothing it could be
        // confused with is in its blocks).
        let inflows: Vec<usize> = history
            .iter()
            .enumerate()
            .filter(|(_, e)| matches!(e.kind, HKind::In(_)))
            .map(|(i, _)| i)
            .collect();
        let colour_of: HashMap<usize, usize> =
            inflows.iter().enumerate().map(|(c, i)| (*i, c)).collect();
        let mut events: Vec<Event> = Vec::with_capacity(history.len() + others.len());
        // The event of each history entry.
        let mut event_of: Vec<usize> = Vec::with_capacity(history.len());
        let mut next = 0;
        let unlisted_in = |o: usize| Event::In {
            amount: others[o].amount,
            colour: Some(inflows.len() + o),
        };
        for (i, e) in history.iter().enumerate() {
            while next < others.len() && others[next].to_block < e.pos.block_height {
                events.push(unlisted_in(next));
                next += 1;
            }
            event_of.push(events.len());
            events.push(match e.kind {
                HKind::In(_) => Event::In {
                    amount: e.amount,
                    colour: colour_of.get(&i).copied(),
                },
                _ => Event::Out { amount: e.amount },
            });
        }
        events.extend((next..others.len()).map(unlisted_in));
        let colours = inflows.len() + others.len();
        let alloc = allocate(&events, colours, self.config.rule);
        // Per source inflow (lazily): the least of each outflow that came from it, whatever
        // the rule.
        let mut from_source: HashMap<usize, Vec<u128>> = HashMap::new();
        let mut least_from = |c: usize, ei: usize| -> u128 {
            from_source
                .entry(c)
                .or_insert_with(|| source_bounds(&events, c))[ei]
        };
        let targets: Vec<Colour> = self.keys[key].targets.values().cloned().collect();
        for target in targets {
            if target.hop >= max_hops {
                continue;
            }
            let found = find_event(
                &history,
                false,
                &target.tx_hash,
                &target.pos,
                target.from.as_ref(),
                0,
                &[],
            );
            // A traced outflow carries at most its transfer (its seed equivalent is traced
            // back in full).
            let cap = |a: u128| found.map_or(a, |ei| a.min(history[ei].amount));
            let spot = (target.pos, target.tx_hash.clone(), target.from.clone());
            let (done_a, done_e) = self.keys[key]
                .emitted
                .get(&spot)
                .copied()
                .unwrap_or_default();
            let (da, de) = (
                cap(target.amount).saturating_sub(cap(done_a)),
                target.equiv.saturating_sub(done_e),
            );
            if da == 0 && de == 0 {
                continue;
            }
            let done_c = self.keys[key]
                .emitted_certain
                .get(&spot)
                .copied()
                .unwrap_or_default();
            let dc = cap(target.certain).saturating_sub(done_c).min(da);
            let st = self.keys.get_mut(key).expect("known");
            st.emitted
                .insert(spot.clone(), (target.amount, target.equiv));
            st.emitted_certain.insert(spot, done_c + dc);
            let Some(ei) = found else {
                self.unexplained(
                    key,
                    &asset,
                    &target,
                    da,
                    de,
                    "the transfer is not in the sender's history",
                );
                continue;
            };
            // Route order: what this address received in a transaction the route went through
            // after this outflow cannot have paid for it (on Tron a block's inflows otherwise
            // come first): those inflows are replayed right after it, for this outflow only
            // (TRACING.md §4.5, "Route order").
            let later: Vec<usize> = (0..ei)
                .filter(|i| {
                    let e = &history[*i];
                    matches!(e.kind, HKind::In(_))
                        && e.tx_hash != target.tx_hash
                        && target.path.contains(&e.tx_hash)
                })
                .map(|i| event_of[i])
                .collect();
            let (parts, rule_mixed, leasts) = if later.is_empty() {
                let parts = alloc.parts[event_of[ei]].clone();
                let leasts: Vec<u128> = parts
                    .iter()
                    .map(|(c, _)| least_from(*c, event_of[ei]))
                    .collect();
                (parts, alloc.mixed[event_of[ei]], leasts)
            } else {
                let mut order: Vec<usize> =
                    (0..events.len()).filter(|i| !later.contains(i)).collect();
                let at = order
                    .iter()
                    .position(|i| *i == event_of[ei])
                    .expect("the outflow is kept");
                order.splice(at + 1..at + 1, later.iter().copied());
                let moved: Vec<Event> = order.iter().map(|i| events[*i]).collect();
                let a = allocate(&moved, colours, self.config.rule);
                let leasts: Vec<u128> = a.parts[at]
                    .iter()
                    .map(|(c, _)| source_bounds(&moved, *c)[at])
                    .collect();
                (a.parts[at].clone(), a.mixed[at], leasts)
            };
            let funded = sat_sum(parts.iter().map(|(_, a)| *a));
            let out_amount = history[ei].amount;
            // Part of the outflow came from credits the history does not show.
            let mut weights: Vec<u128> = parts.iter().map(|(_, a)| *a).collect();
            weights.push(out_amount.saturating_sub(funded));
            // Amounts are parts of the outflow (none more than its source put in); seed
            // equivalents are shared in the same proportions.
            let amounts = split(da, &weights);
            let equivs = apportion(de, &weights);
            let mixed = rule_mixed || parts.len() > 1;
            for (j, (c, _)) in parts.iter().enumerate() {
                if amounts[j] == 0 && equivs[j] == 0 {
                    continue;
                }
                // Of the sure part of the outflow, at least what the source must have paid
                // into it beyond the rest of the outflow came from this source.
                let certain = (dc + leasts[j]).saturating_sub(out_amount).min(amounts[j]);
                // Several sources, a credit, or more from this source than every rule puts
                // there: the part is the rule's allocation, not a fact (TRACING.md §5).
                let mixed_at = target.mixed_at.clone().or_else(|| {
                    (mixed || certain < amounts[j]).then(|| history[ei].tx_hash.clone())
                });
                if let Some(u) = c.checked_sub(inflows.len()) {
                    // Below the threshold: counted, not listed (it has no transfer to list).
                    if equivs[j] < self.min_amount {
                        self.stats.below_threshold += equivs[j];
                        continue;
                    }
                    let lead = UnlistedLead {
                        piece: &others[u],
                        amount: amounts[j],
                        equiv: equivs[j],
                        certain,
                        mixed_at,
                    };
                    self.unlisted_source(key, &asset, &target, lead);
                    continue;
                }
                let e = &history[inflows[*c]];
                let HKind::In(from) = &e.kind else { continue };
                let hop = target.hop + 1;
                let mut path = target.path.clone();
                if path.last() != Some(&e.tx_hash) {
                    path.push(e.tx_hash.clone());
                }
                if equivs[j] < self.min_amount {
                    self.stats.below_threshold += equivs[j];
                    self.small.push(AccountSmallBranch {
                        tx_hash: e.tx_hash.clone(),
                        from: from.clone(),
                        to: key.0.clone(),
                        asset: asset.clone(),
                        amount: amounts[j],
                        seed_equivalent: equivs[j],
                        hop,
                        mixed_in: mixed_at.clone(),
                    });
                    continue;
                }
                self.push_flow(
                    AccountFlow {
                        tx_hash: e.tx_hash.clone(),
                        hop,
                        time: Some(e.time),
                        from: from.clone(),
                        to: key.0.clone(),
                        asset: asset.clone(),
                        amount: amounts[j],
                        transfer_amount: e.amount,
                        seed_equivalent: equivs[j],
                        certain,
                        role: AccountFlowRole::Source,
                        note: None,
                        mixed_in: mixed_at.clone(),
                        swap: None,
                    },
                    e.pos.index,
                    false,
                );
                self.add_target(
                    (from.clone(), key.1.clone()),
                    &asset,
                    Colour {
                        pos: e.pos,
                        tx_hash: e.tx_hash.clone(),
                        from: Some(key.0.clone()),
                        time: Some(e.time),
                        amount: amounts[j],
                        equiv: equivs[j],
                        certain,
                        hop,
                        path,
                        mixed_at,
                        transfer: e.amount,
                        lookup: false,
                    },
                );
            }
            let k = parts.len();
            if amounts[k] > 0 || equivs[k] > 0 {
                self.stats.shortfalls += 1;
                self.unexplained(
                    key,
                    &asset,
                    &target,
                    amounts[k],
                    equivs[k],
                    "credited without a transfer the history shows (rewards, withdrawals or other credits)",
                );
            }
        }
    }

    /// The address's facts if it is a contract that may swap, in both directions: a contract
    /// that is not a contract wallet, and not at a labelled endpoint other than a DEX or DeFi
    /// protocol (a bridge, mixer or exchange contract ends the trace even if something came
    /// back). Both directions need the address's facts (none with address checks off).
    async fn swap_contract(&mut self, a: &Address) -> Option<AccountSummary> {
        let ends_here = self.labels.lookup(a).is_some_and(|l| {
            self.stops_at(&l) && !matches!(l.category, EntityCategory::Dex | EntityCategory::Defi)
        });
        if ends_here {
            return None;
        }
        match self.summary(a).await {
            Ok(Some(s)) if s.is_contract && !contract_wallet(&s) => Some(s),
            _ => None,
        }
    }

    /// Counts a swap once, however many replays pass through it.
    fn count_swap(&mut self, tx_hash: &str, address: &Address, contract: &Address) {
        if self
            .swapped
            .insert((tx_hash.to_string(), address.clone(), contract.clone()))
        {
            self.stats.swaps += 1;
        }
    }

    /// Backward through a swap: the contract paid the recipient, who gave another asset to
    /// a contract in the same transaction. Returns whether any traced payment was a swap
    /// (those are marked as traced back; the others are left to end at the key).
    async fn backward_swap(&mut self, key: &Key) -> bool {
        let asset = self.key_asset(key);
        let targets: Vec<Colour> = self.keys[key].targets.values().cloned().collect();
        let mut handled = false;
        for target in targets {
            let spot = (target.pos, target.tx_hash.clone(), target.from.clone());
            let (done_a, done_e) = self.keys[key]
                .emitted
                .get(&spot)
                .copied()
                .unwrap_or_default();
            if target.amount <= done_a && target.equiv <= done_e {
                continue;
            }
            let Some(recipient) = target.from.clone() else {
                continue;
            };
            let Ok(tx) = self.tx(&target.tx_hash).await else {
                continue;
            };
            let gave: Vec<_> = tx
                .transfers
                .iter()
                .filter(|t| {
                    t.from == recipient && t.asset.contract != asset.contract && t.amount.raw > 0
                })
                .cloned()
                .collect();
            if gave.is_empty() {
                continue;
            }
            handled = true;
            self.count_swap(&target.tx_hash, &recipient, &key.0);
            self.keys
                .get_mut(key)
                .expect("known")
                .emitted
                .insert(spot, (target.amount, target.equiv));
            let target = Colour {
                amount: target.amount.saturating_sub(done_a),
                equiv: target.equiv.saturating_sub(done_e),
                ..target
            };
            let received: u128 = tx
                .transfers
                .iter()
                .filter(|t| t.to == recipient && t.asset.contract == asset.contract)
                // Saturating: spam-token amounts near 2^128 stop at u128::MAX, which only
                // lowers the amount traced back through what was given (never above it).
                .fold(0u128, |acc, t| acc.saturating_add(t.amount.raw))
                .max(target.amount);
            let shares = apportion(target.equiv, &vec![1; gave.len()]);
            for (g, share) in gave.iter().zip(shares) {
                let amount = given_share(g.amount.raw, target.amount, received);
                let mixed_at = target.mixed_at.clone().or_else(|| Some(tx.hash.clone()));
                self.push_flow(
                    AccountFlow {
                        tx_hash: tx.hash.clone(),
                        hop: target.hop,
                        time: Some(g.time),
                        from: g.from.clone(),
                        to: g.to.clone(),
                        asset: g.asset.clone(),
                        amount,
                        transfer_amount: g.amount.raw,
                        seed_equivalent: share,
                        certain: 0,
                        role: AccountFlowRole::Swap,
                        note: Some(format!(
                            "{} came out of a swap: traced back through the {} given for it",
                            asset.symbol, g.asset.symbol
                        )),
                        mixed_in: mixed_at.clone(),
                        swap: Some(SwapVia {
                            contract: g.to.clone(),
                            name: self.labels.lookup(&g.to).map(|l| label_title(&l)).or_else(
                                || {
                                    self.summaries
                                        .get(&g.to)
                                        .and_then(|s| s.as_ref().ok())
                                        .and_then(|s| s.contract_name.clone())
                                },
                            ),
                        }),
                    },
                    g.position().index,
                    true,
                );
                self.add_target(
                    (recipient.clone(), g.asset.contract.clone()),
                    &g.asset,
                    Colour {
                        pos: g.position(),
                        tx_hash: g.tx_hash.clone(),
                        from: Some(g.to.clone()),
                        time: Some(g.time),
                        amount,
                        equiv: share,
                        certain: 0,
                        hop: target.hop,
                        path: target.path.clone(),
                        mixed_at,
                        transfer: g.amount.raw,
                        lookup: true,
                    },
                );
            }
        }
        handled
    }

    /// Backward: traced funds whose origin is not a transfer.
    fn unexplained(
        &mut self,
        key: &Key,
        asset: &Asset,
        target: &Colour,
        amount: u128,
        equiv: u128,
        why: &str,
    ) {
        self.leads.push(AccountLead {
            kind: LeadKind::Mined,
            title: "Credited without a transfer".into(),
            category: None,
            address: Some(key.0.clone()),
            via: target.from.clone(),
            tx_hash: Some(target.tx_hash.clone()),
            asset: asset.clone(),
            amount,
            seed_equivalent: equiv,
            certain: 0,
            first_time: target.time,
            hops: target.hop,
            confidence: Confidence::Medium,
            claim: Claim::Inference {
                heuristic: "account.unexplained_credit".into(),
                confidence: Confidence::Medium,
                evidence: vec![why.to_string()],
            },
            path: target.path.clone(),
            mixed_in: target.mixed_at.clone(),
            bridge_exits: Vec::new(),
        });
    }

    /// Backward: the part of a traced payment that came from unlisted ether placed by the
    /// balance (ADR-0026). Who paid it is not listed, so it is not followed: a lead at the
    /// address, one per piece of unlisted ether (several payments can draw on one piece).
    fn unlisted_source(&mut self, key: &Key, asset: &Asset, target: &Colour, l: UnlistedLead) {
        let why = self.unlisted_text(key, l.piece) + ", so who paid it is unknown";
        let title = format!("Not followed: {why}");
        // A source one hop back, as a source flow's (rule 29): the traced outflow's hop + 1,
        // its path (no transaction to add: who paid it is not listed).
        let hops = target.hop.saturating_add(1);
        if let Some(prev) = self.leads.iter_mut().find(|p| {
            p.address.as_ref() == Some(&key.0)
                && p.asset.contract == asset.contract
                && p.title == title
        }) {
            prev.amount = prev.amount.saturating_add(l.amount);
            prev.seed_equivalent = prev.seed_equivalent.saturating_add(l.equiv);
            prev.certain = prev.certain.saturating_add(l.certain);
            // The route of the part with the fewest hops (of equal ones the first).
            if hops < prev.hops {
                prev.hops = hops;
                prev.via = target.from.clone();
                prev.tx_hash = Some(target.tx_hash.clone());
                prev.path = target.path.clone();
            }
            prev.first_time = match (prev.first_time, target.time) {
                (Some(a), Some(b)) => Some(a.min(b)),
                (a, b) => a.or(b),
            };
            if prev.mixed_in.is_none() && l.mixed_at.is_some() {
                prev.mixed_in = l.mixed_at;
                prev.claim = amount_claim(&prev.mixed_in, self.config.rule);
                prev.confidence = prev.claim.confidence();
            }
            return;
        }
        let claim = amount_claim(&l.mixed_at, self.config.rule);
        self.leads.push(AccountLead {
            kind: LeadKind::Unexplored {
                stop: StopReason::Unlisted(why),
            },
            title,
            category: None,
            address: Some(key.0.clone()),
            via: target.from.clone(),
            tx_hash: Some(target.tx_hash.clone()),
            asset: asset.clone(),
            amount: l.amount,
            seed_equivalent: l.equiv,
            certain: l.certain,
            first_time: target.time,
            hops,
            confidence: claim.confidence(),
            claim,
            path: target.path.clone(),
            mixed_in: l.mixed_at,
            bridge_exits: Vec::new(),
        });
    }

    /// Forward: for each lead at a labelled bridge, the deposit the bridge recorded for each
    /// transfer into it that carried traced funds (ADR-0025). Reads each deposit transaction
    /// once (usually already read).
    async fn bridge_exits(&mut self) {
        for i in 0..self.leads.len() {
            let lead = &self.leads[i];
            let Some(bridge) = lead.address.clone() else {
                continue;
            };
            if lead.kind != LeadKind::Endpoint || lead.category != Some(EntityCategory::Bridge) {
                continue;
            }
            let asset = lead.asset.clone();
            // A trace that starts with transfers into the bridge: those first.
            let mut into: Vec<IntoBridge> =
                if self.start.as_ref() == Some(&bridge) && self.seed_into.0 == asset.contract {
                    self.seed_into.1.clone()
                } else {
                    Vec::new()
                };
            for (f, &(index, lookup)) in self.flows.iter().zip(&self.flow_spots) {
                if f.to != bridge || f.asset.contract != asset.contract || f.amount == 0 {
                    continue;
                }
                // The same transfer (TRACING.md §4.5, "same transfer"): its transaction, sender
                // and index, or, numbered by another source, its transfer amount. Two
                // transfers are never one exit.
                match into.iter_mut().find(|(h, from, i, l, total, _)| {
                    *h == f.tx_hash
                        && *from == f.from
                        && if *l == lookup {
                            *i == index
                        } else {
                            *total == f.transfer_amount
                        }
                }) {
                    Some(e) => e.5 = e.5.saturating_add(f.amount),
                    None => into.push((
                        f.tx_hash.clone(),
                        f.from.clone(),
                        index,
                        lookup,
                        f.transfer_amount,
                        f.amount,
                    )),
                }
            }
            let mut exits = Vec::new();
            for (tx_hash, from, _, _, transfer_amount, amount) in into {
                let outcome = match self.tx(&tx_hash).await {
                    Ok(tx) => bridge::match_deposit(
                        &tx,
                        &from,
                        &bridge,
                        &asset,
                        transfer_amount,
                        self.labels,
                        self.config.stop_confidence,
                    ),
                    Err(e) => BridgeOutcome::NotRecorded {
                        reason: format!("could not read the transaction: {e}"),
                    },
                };
                exits.push(BridgeExit {
                    tx_hash,
                    from,
                    bridge: bridge.clone(),
                    asset: asset.clone(),
                    amount,
                    transfer_amount,
                    outcome,
                    arrival: None,
                });
            }
            self.leads[i].bridge_exits = exits;
        }
    }

    fn finish(&mut self) {
        let max_hops = self.config.max_hops;
        if self.config.direction == Direction::Backward {
            // Targets at the hop limit on keys that were otherwise followed.
            let keys: Vec<Key> = self.order.clone();
            for key in keys {
                let st = &self.keys[&key];
                if st.terminal.is_some() {
                    continue;
                }
                let parked: Vec<Colour> = st
                    .targets
                    .values()
                    .filter(|c| c.hop >= max_hops)
                    .cloned()
                    .collect();
                if parked.is_empty() {
                    continue;
                }
                let asset = self.key_asset(&key);
                let amount = sat_sum(parked.iter().map(|c| c.amount));
                let equiv = sat_sum(parked.iter().map(|c| c.equiv));
                let certain = sat_sum(parked.iter().map(|c| c.certain));
                let main = parked
                    .iter()
                    .min_by_key(|c| c.hop)
                    .expect("non-empty")
                    .clone();
                let mixed_in = parked.iter().find_map(|c| c.mixed_at.clone());
                let claim = amount_claim(&mixed_in, self.config.rule);
                self.leads.push(AccountLead {
                    kind: LeadKind::Unexplored {
                        stop: StopReason::HopLimit,
                    },
                    title: "Not followed: hop limit reached".into(),
                    category: None,
                    address: Some(key.0.clone()),
                    via: main.from.clone(),
                    tx_hash: Some(main.tx_hash.clone()),
                    asset,
                    amount,
                    seed_equivalent: equiv,
                    certain,
                    first_time: main.time,
                    hops: main.hop,
                    confidence: claim.confidence(),
                    claim,
                    path: main.path.clone(),
                    mixed_in,
                    bridge_exits: Vec::new(),
                });
            }
        }
        self.leads.retain(|l| l.amount > 0 || l.seed_equivalent > 0);
        for l in &mut self.leads {
            l.certain = l.certain.min(l.amount);
            // Mixed only with a little of other funds (dust): the whole amount is traced
            // funds whatever the rule, so it is an on-chain fact after all. Identifications
            // keep their own claim.
            if l.amount > 0
                && l.certain == l.amount
                && matches!(l.kind, LeadKind::AtRest | LeadKind::Unexplored { .. })
                && matches!(&l.claim, Claim::Inference { heuristic, .. } if heuristic.starts_with("allocation."))
            {
                l.claim = Claim::Fact;
                l.confidence = Confidence::Certain;
            }
        }
        self.leads.sort_by(|a, b| {
            b.seed_equivalent
                .cmp(&a.seed_equivalent)
                .then(a.hops.cmp(&b.hops))
        });
    }
}

/// The rule-independent lower bound of every outflow with one source inflow (colour `c`) as
/// the sure funds and every other inflow as other funds (backward, TRACING.md §5.1).
fn source_bounds(events: &[Event], c: usize) -> Vec<u128> {
    lower_bounds(
        &events
            .iter()
            .map(|e| match *e {
                Event::In { amount, colour } if colour == Some(c) => Bound::In {
                    sure: amount,
                    other: 0,
                },
                Event::In { amount, .. } => Bound::In {
                    sure: 0,
                    other: amount,
                },
                Event::Out { amount } => Bound::Out { amount },
            })
            .collect::<Vec<_>>(),
    )
}

/// The part of one traced payment that came from one piece of unlisted ether.
struct UnlistedLead<'a> {
    piece: &'a UnlistedNative,
    amount: u128,
    equiv: u128,
    certain: u128,
    mixed_at: Option<String>,
}

/// How a key ends.
enum Terminate {
    Endpoint {
        title: String,
        category: EntityCategory,
        claim: Claim,
    },
    /// Backward: where funds were created (newly issued tokens).
    Origin {
        title: String,
        claim: Claim,
    },
    /// Forward: funds destroyed (sent to the zero address). A fact; nobody holds them.
    Burned {
        title: String,
    },
    Unexplored(StopReason),
    /// More funds reached a key that already ended: add them to its lead.
    Absorb,
}

/// The claim about an amount on a branch not followed: a fact unless the funds were mixed.
fn amount_claim(mixed_in: &Option<String>, rule: AllocationRule) -> Claim {
    match mixed_in {
        None => Claim::Fact,
        Some(m) => Claim::Inference {
            heuristic: format!("allocation.{}", rule.as_str()),
            confidence: Confidence::Medium,
            evidence: vec![format!(
                "the traced funds were mixed with other funds (mixing point: transaction {m}); amounts are their share under the {} rule",
                rule.as_str()
            )],
        },
    }
}

/// The claim about funds at rest: a fact unless the funds were mixed, whether when the lead
/// was made or at a later step.
fn rest_claim(mixed_in: &Option<String>, rule: AllocationRule) -> Claim {
    match mixed_in {
        None => Claim::Fact,
        Some(m) => Claim::Inference {
            heuristic: format!("allocation.{}", rule.as_str()),
            confidence: Confidence::Medium,
            evidence: vec![format!(
                "the traced funds were mixed with other funds (mixing point: transaction {m}); the amount still held is their share under the {} rule",
                rule.as_str()
            )],
        },
    }
}

/// Backward through a swap: the part of what the recipient `given` that stands for the
/// `traced` amount of the `received` funds. `received` is 0 only when no amount is traced
/// (only the seed equivalent grew) and the lookup lists no transfer of the key's asset to the
/// recipient: then no amount is traced back either (0, as 0 × given / anything), only the
/// seed-equivalent share, instead of a division by zero.
fn given_share(given: u128, traced: u128, received: u128) -> u128 {
    if received == 0 {
        0
    } else {
        mul_div(given, traced, received)
    }
}

fn contract_endpoint(s: &AccountSummary) -> Terminate {
    let mut evidence = vec![
        "the address holds contract code: funds sent to it are pooled by the contract".to_string(),
    ];
    if let Some(n) = &s.contract_name {
        evidence.push(match &s.contract_name_source {
            Some(src) => format!("name in its verified source code: {n} ({src})"),
            None => format!("verified contract name: {n}"),
        });
    }
    Terminate::Endpoint {
        title: match &s.contract_name {
            Some(n) => format!("Sent to a contract: {n} (not identified)"),
            None => "Sent to a contract (not identified)".to_string(),
        },
        category: EntityCategory::UnknownService,
        claim: Claim::Inference {
            heuristic: "account.contract".into(),
            confidence: Confidence::High,
            evidence,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn given_share_of_nothing_received_is_zero() {
        // Review item 6: mul_div would panic on the zero divisor.
        assert_eq!(given_share(5, 0, 0), 0);
        assert_eq!(given_share(10, 3, 6), 5);
    }
}
