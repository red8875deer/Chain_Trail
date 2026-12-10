//! Deterministic synthetic account graphs (xorshift, fixed seeds) for the reference
//! comparison: each case is a list of transactions served to the engine by the testing
//! provider (`MemoryAccount`) and, as plain data (every history page of the graph), to the
//! reference.

#![allow(dead_code)]

use std::collections::{BTreeMap, BTreeSet};

use async_trait::async_trait;
use ct_core::{
    AccountSummary, AccountTx, Address, Amount, Asset, BlockRef, Chain, HistoryPage, Transfer,
    TransferKind,
};
use ct_providers::{AccountProvider, ProviderError};
use ct_trace::Direction;
use ct_trace::account::testing::MemoryAccount;
use ct_trace::account::{AccountSeed, AccountTraceConfig, AllocationRule};

use super::reference::{Data, history_key};

pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Rng {
        Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    pub fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    pub fn below(&mut self, n: u64) -> u64 {
        if n == 0 { 0 } else { self.next() % n }
    }

    pub fn range(&mut self, lo: u64, hi: u64) -> u64 {
        lo + self.below(hi - lo + 1)
    }

    pub fn chance(&mut self, pct: u64) -> bool {
        self.below(100) < pct
    }

    pub fn pick<T: Clone>(&mut self, v: &[T]) -> T {
        v[self.below(v.len() as u64) as usize].clone()
    }
}

/// One synthetic trace: the graph, the seed, the settings and how the source numbers rows.
#[derive(Clone)]
pub struct Case {
    pub name: String,
    pub chain: Chain,
    pub txs: Vec<AccountTx>,
    pub seed: AccountSeed,
    pub config: AccountTraceConfig,
    pub failing: Vec<Address>,
    pub page: usize,
    /// Histories give transaction position 0 (Ethereum token lists).
    pub strip_positions: bool,
    /// Histories number an address's own token transfers per transaction (TronGrid).
    pub ordinals: bool,
    /// A transfer to the seed address that the transaction lookup lists and no history does
    /// (a credit the history does not show, §4.5 rules 5 and 10).
    pub ghost: Option<Transfer>,
}

/// The testing provider, with the seed transaction's lookup patched (`Case::ghost`).
pub struct CaseProvider {
    inner: MemoryAccount,
    seed_tx: Option<AccountTx>,
}

#[async_trait]
impl AccountProvider for CaseProvider {
    fn name(&self) -> &str {
        self.inner.name()
    }

    fn chain(&self) -> Chain {
        self.inner.chain()
    }

    async fn tip_height(&self) -> Result<u64, ProviderError> {
        self.inner.tip_height().await
    }

    async fn account(&self, address: &Address) -> Result<AccountSummary, ProviderError> {
        self.inner.account(address).await
    }

    async fn history(
        &self,
        address: &Address,
        token: Option<&Address>,
        cursor: Option<&str>,
    ) -> Result<HistoryPage, ProviderError> {
        self.inner.history(address, token, cursor).await
    }

    async fn tx(&self, hash: &str) -> Result<AccountTx, ProviderError> {
        match &self.seed_tx {
            Some(t) if t.hash == hash => Ok(t.clone()),
            _ => self.inner.tx(hash).await,
        }
    }

    async fn recent(
        &self,
        address: &Address,
        cursor: Option<&str>,
    ) -> Result<HistoryPage, ProviderError> {
        self.inner.recent(address, cursor).await
    }
}

impl Case {
    /// The seed transaction as lookups show it.
    pub fn seed_tx(&self) -> Option<AccountTx> {
        let g = self.ghost.as_ref()?;
        let mut t = self
            .txs
            .iter()
            .find(|t| t.hash == self.seed.tx_hash)?
            .clone();
        t.transfers.push(g.clone());
        Some(t)
    }

    pub fn provider(&self) -> CaseProvider {
        CaseProvider {
            inner: self.memory(),
            seed_tx: self.seed_tx(),
        }
    }

    fn memory(&self) -> MemoryAccount {
        let mut p = MemoryAccount::new(self.txs.clone()).with_page(self.page);
        if self.chain == Chain::Tron {
            p = p.with_chain(Chain::Tron);
        }
        if self.strip_positions {
            p = p.without_history_tx_index();
        }
        if self.ordinals {
            p = p.with_history_ordinals();
        }
        for f in &self.failing {
            p = p.with_failing(f);
        }
        p
    }

    /// Every history page of every address of the graph, as the provider serves it: the data
    /// the reference reads.
    pub async fn data(&self) -> Data {
        let p = self.memory();
        let mut d = Data {
            chain: Some(self.chain),
            ..Default::default()
        };
        let mut addrs: BTreeSet<Address> = BTreeSet::new();
        for t in &self.txs {
            d.txs.insert(t.hash.clone(), t.clone());
            addrs.insert(t.from.clone());
            for x in &t.transfers {
                addrs.insert(x.from.clone());
                addrs.insert(x.to.clone());
            }
        }
        addrs.insert(zero(self.chain));
        if let Some(t) = self.seed_tx() {
            for x in &t.transfers {
                addrs.insert(x.from.clone());
            }
            d.txs.insert(t.hash.clone(), t);
        }
        let token = self.seed.token.clone();
        for a in addrs {
            let mut cursor: Option<String> = None;
            loop {
                match p.history(&a, token.as_ref(), cursor.as_deref()).await {
                    Ok(page) => {
                        let next = page.next.clone();
                        d.history
                            .insert(history_key(&a, token.as_ref(), cursor.as_deref()), page);
                        match next {
                            Some(c) => cursor = Some(c),
                            None => break,
                        }
                    }
                    Err(e) => {
                        d.failing.insert(a.to_string(), e.to_string());
                        break;
                    }
                }
            }
        }
        d
    }
}

pub fn address(chain: Chain, n: u64) -> Address {
    match chain {
        Chain::Tron => Address::tron_from_hex(&format!("{n:040x}")).expect("a Tron address"),
        c => Address::parse(c, &format!("0x{n:040x}")).expect("an Ethereum address"),
    }
}

pub fn zero(chain: Chain) -> Address {
    address(chain, 0)
}

fn tx_hash(chain: Chain, rng: &mut Rng) -> String {
    let h = format!(
        "{:016x}{:016x}{:016x}{:016x}",
        rng.next(),
        rng.next(),
        rng.next(),
        rng.next()
    );
    if chain == Chain::Tron {
        h
    } else {
        format!("0x{h}")
    }
}

/// A graph being built: balances follow the chain order of generation.
struct Builder {
    chain: Chain,
    asset: Asset,
    token: bool,
    block: u64,
    next_tx_index: u32,
    next_log: u32,
    block_wide_logs: bool,
    txs: Vec<AccountTx>,
    bal: BTreeMap<Address, u128>,
    unit: u128,
}

/// One move: (from, to, amount).
type Mv = (Address, Address, u128);

impl Builder {
    fn new_block(&mut self, rng: &mut Rng) {
        self.block += rng.range(1, 3);
        self.next_tx_index = rng.below(3) as u32;
        self.next_log = rng.below(4) as u32;
    }

    fn tx(&mut self, rng: &mut Rng, from: &Address, moves: &[Mv], success: bool) -> String {
        let hash = tx_hash(self.chain, rng);
        let step = if self.chain == Chain::Tron { 3 } else { 12 };
        let time = 1_600_000_000 + self.block * step;
        let tx_index = if self.chain == Chain::Tron {
            0
        } else {
            self.next_tx_index
        };
        self.next_tx_index += rng.range(1, 2) as u32;
        let mut per_tx = 0u32;
        let mut transfers = Vec::new();
        if success {
            for (i, (f, t, a)) in moves.iter().enumerate() {
                let index = if self.token && self.block_wide_logs {
                    let x = self.next_log;
                    self.next_log += rng.range(1, 2) as u32;
                    x
                } else {
                    let x = per_tx;
                    per_tx += 1;
                    x
                };
                transfers.push(Transfer {
                    tx_hash: hash.clone(),
                    index,
                    block_height: self.block,
                    tx_index,
                    time,
                    from: f.clone(),
                    to: t.clone(),
                    asset: self.asset.clone(),
                    amount: Amount::new(*a, self.asset.decimals),
                    kind: if self.token {
                        TransferKind::Token
                    } else if f == from && i == 0 {
                        TransferKind::Native
                    } else {
                        TransferKind::Internal
                    },
                });
                let fb = self.bal.entry(f.clone()).or_default();
                *fb = fb.saturating_sub(*a);
                *self.bal.entry(t.clone()).or_default() += a;
            }
        }
        let fee = if self.token || rng.chance(15) {
            if self.token {
                rng.range(1, 900) as u128
            } else {
                0
            }
        } else {
            rng.range(1, 2_000) as u128 * self.unit / 10_000
        };
        if !self.token && fee > 0 {
            let fb = self.bal.entry(from.clone()).or_default();
            *fb = fb.saturating_sub(fee);
        }
        self.txs.push(AccountTx {
            chain: self.chain,
            hash: hash.clone(),
            block: Some(BlockRef {
                height: self.block,
                hash: format!("{:064x}", self.block),
                time,
            }),
            tx_index,
            from: from.clone(),
            to: moves.first().map(|m| m.1.clone()),
            success,
            fee,
            method: None,
            transfers,
            bridge_deposits: None,
            internal_unlisted: false,
        });
        hash
    }

    fn balance(&self, a: &Address) -> u128 {
        self.bal.get(a).copied().unwrap_or(0)
    }

    /// An amount a sender pays: part of its balance, all of it, or (rarely) more.
    fn amount(&self, rng: &mut Rng, from: &Address) -> u128 {
        let b = self.balance(from);
        match rng.below(10) {
            _ if b == 0 => rng.range(1, 50) as u128 * self.unit / 7,
            0 => b,
            1 => b + rng.range(1, 30) as u128 * self.unit / 13,
            2 => rng.range(1, 999) as u128,
            _ => (b / 1000).max(1) * rng.range(1, 999) as u128 + rng.below(1000) as u128,
        }
        .max(1)
        .min(b.max(1) * 2)
    }
}

/// Hand-made cases, each the smallest graph for a disagreement (DISAGREEMENTS.md) or a rule
/// the random graphs reach rarely.
pub fn fixed_cases() -> Vec<Case> {
    vec![d1_case(), hop_lead_emptied_case()]
}

/// Graphs past the default count that reach rules the first ones reach rarely (found by
/// `search_rare_rules`): `over_allocated` (12050, 25415, 23157), a key taken past the
/// work-step budget after it had ended (14598, 29136), and the one forward graph of D1 (12356,
/// Poison: an ended key's lead recomputed with an earlier time).
pub const EXTRA_CASES: &[u64] = &[12050, 25415, 23157, 14598, 29136, 12356];

fn fixed_builder(chain: Chain, token: bool, seed: u64) -> (Builder, Rng) {
    let asset = if token {
        Asset::token(chain, address(chain, 0xC0FFEE), "TOK", 6)
    } else {
        Asset::native(chain)
    };
    (
        Builder {
            chain,
            asset,
            token,
            block: 100,
            next_tx_index: 0,
            next_log: 0,
            block_wide_logs: true,
            txs: Vec::new(),
            bal: BTreeMap::new(),
            unit: 1_000_000,
        },
        Rng::new(seed),
    )
}

/// D1: backward, the seed sender A ends at its first step (its history cannot be read); a
/// traced outflow of A from an earlier block reaches it later, from C's history.
fn d1_case() -> Case {
    let chain = Chain::Ethereum;
    let (mut b, mut rng) = fixed_builder(chain, true, 1);
    let (a, bb, c) = (
        address(chain, 0xA),
        address(chain, 0xB),
        address(chain, 0xC),
    );
    b.tx(&mut rng, &a, &[(a.clone(), c.clone(), 50)], true);
    b.block += 1;
    let seed = b.tx(
        &mut rng,
        &a,
        &[(a.clone(), bb.clone(), 100), (c.clone(), bb.clone(), 40)],
        true,
    );
    Case {
        name: "fixed D1 (backward key ended, then reached from an earlier block)".into(),
        chain,
        txs: b.txs,
        seed: AccountSeed {
            tx_hash: seed,
            to: bb,
            token: Some(address(chain, 0xC0FFEE)),
        },
        config: AccountTraceConfig {
            direction: Direction::Backward,
            max_hops: 2,
            max_addresses: 8,
            max_history: 20,
            min_amount: None,
            rule: AllocationRule::ProRata,
            check_addresses: false,
            ..AccountTraceConfig::default()
        },
        failing: vec![a],
        page: 10,
        strip_positions: true,
        ordinals: false,
        ghost: None,
    }
}

/// Rule 6 and rule 9: K's only traced inflow is at the hop limit (a hop-limit lead), then one
/// below it arrives by a shorter route, K's history is read and K is busy: the hop-limit lead
/// is emptied into the busy wallet's lead.
fn hop_lead_emptied_case() -> Case {
    let chain = Chain::Ethereum;
    let (mut b, mut rng) = fixed_builder(chain, true, 2);
    let a = |n| address(chain, n);
    let (f, s, aa, bb, c, k, d) = (a(0xF), a(0x5), a(0xA), a(0xB), a(0xC), a(0x1C), a(0xD));
    let seed = b.tx(&mut rng, &f, &[(f.clone(), s.clone(), 1000)], true);
    for (from, to, amount) in [
        (&s, &aa, 700),
        (&s, &c, 300),
        (&aa, &bb, 700),
        (&bb, &k, 700),
        (&c, &k, 300),
        (&d, &k, 1),
        (&d, &k, 2),
        (&d, &k, 3),
    ] {
        b.block += 1;
        b.tx(&mut rng, from, &[(from.clone(), to.clone(), amount)], true);
    }
    Case {
        name: "fixed: hop-limit lead emptied into a busy wallet".into(),
        chain,
        txs: b.txs,
        seed: AccountSeed {
            tx_hash: seed,
            to: s,
            token: Some(address(chain, 0xC0FFEE)),
        },
        config: AccountTraceConfig {
            direction: Direction::Forward,
            max_hops: 3,
            max_addresses: 8,
            max_history: 3,
            min_amount: None,
            rule: AllocationRule::ProRata,
            check_addresses: false,
            ..AccountTraceConfig::default()
        },
        failing: Vec::new(),
        page: 10,
        strip_positions: true,
        ordinals: false,
        ghost: None,
    }
}

/// Case number `n` (deterministic).
pub fn generate(n: u64) -> Case {
    let mut rng = Rng::new(n + 1);
    let chain = if rng.chance(50) {
        Chain::Ethereum
    } else {
        Chain::Tron
    };
    let token = rng.chance(50);
    let contract = address(chain, 0xC0FFEE);
    let asset = if token {
        Asset::token(chain, contract.clone(), "TOK", 6)
    } else {
        Asset::native(chain)
    };
    let unit: u128 = match (chain, token) {
        (Chain::Ethereum, false) => 1_000_000_000_000_000,
        _ => 1_000_000,
    };
    let mut b = Builder {
        chain,
        asset,
        token,
        block: 1_000 + rng.below(50),
        next_tx_index: 0,
        next_log: 0,
        block_wide_logs: rng.chance(80),
        txs: Vec::new(),
        bal: BTreeMap::new(),
        unit,
    };
    let n_part = rng.range(3, 7);
    let parts: Vec<Address> = (0..n_part).map(|i| address(chain, 0x1000 + i)).collect();
    let externals: Vec<Address> = (0..rng.range(1, 3))
        .map(|i| address(chain, 0x2000 + i))
        .collect();
    let faucet = address(chain, 0xFA0CE7);
    let strangers: Vec<Address> = (0..2).map(|i| address(chain, 0x3000 + i)).collect();
    let z = zero(chain);
    let mut motifs: Vec<String> = Vec::new();

    // Funding.
    for p in &parts {
        if rng.chance(85) {
            if rng.chance(40) {
                b.new_block(&mut rng);
            }
            let a = rng.range(5, 500) as u128 * unit + rng.below(unit as u64) as u128;
            let src = if token && rng.chance(15) {
                z.clone()
            } else {
                faucet.clone()
            };
            b.tx(&mut rng, &faucet, &[(src, p.clone(), a)], true);
        }
    }
    // Activity.
    let n_tx = rng.range(6, 26);
    for _ in 0..n_tx {
        if rng.chance(60) {
            b.new_block(&mut rng);
        }
        let s = rng.pick(&parts);
        let others: Vec<Address> = parts
            .iter()
            .chain(externals.iter())
            .filter(|a| **a != s)
            .cloned()
            .collect();
        let r = rng.pick(&others);
        let motif = rng.below(100);
        match motif {
            0..=54 => {
                let a = b.amount(&mut rng, &s);
                let to = if rng.chance(3) { z.clone() } else { r };
                b.tx(&mut rng, &s, &[(s.clone(), to, a)], true);
            }
            55..=62 => {
                // One sender pays two.
                let r2 = rng.pick(&others);
                let a1 = b.amount(&mut rng, &s) / 2 + 1;
                let a2 = b.amount(&mut rng, &s) / 3 + 1;
                b.tx(
                    &mut rng,
                    &s,
                    &[(s.clone(), r.clone(), a1), (s.clone(), r2, a2)],
                    true,
                );
                motifs.push("multi_pay".into());
            }
            63..=69 => {
                // Two senders pay one address in one transaction.
                let s2 = rng.pick(&others);
                let a1 = b.amount(&mut rng, &s);
                let a2 = b.amount(&mut rng, &s2);
                let to = if r == s2 { rng.pick(&externals) } else { r };
                if s2 != to {
                    b.tx(
                        &mut rng,
                        &s,
                        &[(s.clone(), to.clone(), a1), (s2.clone(), to, a2)],
                        true,
                    );
                    motifs.push("multi_sender".into());
                }
            }
            70..=76 => {
                // Dust from a stranger.
                let d = rng.pick(&strangers);
                let a = rng.range(1, 900) as u128;
                let to = rng.pick(&parts);
                b.tx(&mut rng, &d, &[(d.clone(), to, a)], true);
                motifs.push("dust".into());
            }
            77..=81 => {
                // Ping-pong in one block.
                let a = b.amount(&mut rng, &s);
                b.tx(&mut rng, &s, &[(s.clone(), r.clone(), a)], true);
                let back = (a / rng.range(1, 3) as u128).max(1);
                b.tx(&mut rng, &r, &[(r.clone(), s.clone(), back)], true);
                motifs.push("ping_pong".into());
            }
            82..=85 => {
                // Round trip in one transaction: s→r, r→x, x→r.
                let x = rng.pick(&others);
                if x != r {
                    let a = b.amount(&mut rng, &s);
                    let a2 = (a / 2).max(1);
                    let a3 = (a2 / rng.range(1, 2) as u128).max(1);
                    b.tx(
                        &mut rng,
                        &s,
                        &[
                            (s.clone(), r.clone(), a),
                            (r.clone(), x.clone(), a2),
                            (x.clone(), r.clone(), a3),
                        ],
                        true,
                    );
                    motifs.push("round_trip".into());
                }
            }
            86..=88 => {
                // Mint (tokens) or a payment to the zero address.
                if token {
                    let a = rng.range(1, 100) as u128 * unit;
                    b.tx(&mut rng, &s, &[(z.clone(), s.clone(), a)], true);
                } else {
                    let a = b.amount(&mut rng, &s);
                    b.tx(&mut rng, &s, &[(s.clone(), z.clone(), a)], true);
                }
                motifs.push("zero".into());
            }
            89..=90 => {
                b.tx(&mut rng, &s, &[], false);
                motifs.push("failed".into());
            }
            91..=92 => {
                let a = b.amount(&mut rng, &s);
                b.tx(&mut rng, &s, &[(s.clone(), s.clone(), a)], true);
                motifs.push("self".into());
            }
            93..=94 => {
                b.tx(&mut rng, &s, &[(s.clone(), r, 0)], true);
                motifs.push("zero_amount".into());
            }
            _ => {
                // A sweep of everything.
                let a = b.balance(&s).max(1);
                b.tx(&mut rng, &s, &[(s.clone(), r, a)], true);
                motifs.push("sweep".into());
            }
        }
    }

    // The seed: a transaction paying some address in the asset from another.
    let direction = if rng.chance(50) {
        Direction::Forward
    } else {
        Direction::Backward
    };
    let candidates: Vec<(usize, Address)> = b
        .txs
        .iter()
        .enumerate()
        .filter(|(_, t)| t.success)
        .flat_map(|(i, t)| {
            t.transfers
                .iter()
                .filter(|x| x.from != x.to && x.amount.raw > 0)
                .map(move |x| (i, x.to.clone()))
        })
        .collect();
    let (si, to) = if candidates.is_empty() {
        // Always something: pay the first participant.
        b.new_block(&mut rng);
        let a = rng.range(1, 100) as u128 * unit;
        b.tx(
            &mut rng,
            &faucet,
            &[(faucet.clone(), parts[0].clone(), a)],
            true,
        );
        (b.txs.len() - 1, parts[0].clone())
    } else {
        let half = candidates.len() / 2;
        let pool = match direction {
            Direction::Forward if rng.chance(70) => &candidates[..half.max(1)],
            Direction::Backward if rng.chance(70) => &candidates[half..],
            _ => &candidates[..],
        };
        rng.pick(pool)
    };
    // Sometimes a seed transaction that pays the seed address twice (one part possibly 0).
    let (si, to) = if rng.chance(12) {
        let s2 = rng.pick(&parts);
        let others: Vec<Address> = parts.iter().filter(|a| **a != s2).cloned().collect();
        let r = rng.pick(&others);
        let x = rng.pick(&strangers);
        let a1 = b.amount(&mut rng, &s2);
        let a2 = if rng.chance(50) {
            0
        } else {
            rng.range(1, 99) as u128
        };
        if rng.chance(50) {
            b.new_block(&mut rng);
        }
        b.tx(
            &mut rng,
            &s2,
            &[(s2.clone(), r.clone(), a1), (x.clone(), r.clone(), a2)],
            true,
        );
        motifs.push("seed_pair".into());
        (b.txs.len() - 1, r)
    } else if rng.chance(8) {
        // The seed transaction pays the same funds to the seed address twice: s pays r, r pays
        // x and x pays r back, all in it (§4.5, "Reaching a key again").
        let x = rng.pick(&externals);
        let s2 = rng.pick(&parts);
        let r = rng.pick(
            &parts
                .iter()
                .filter(|a| **a != s2)
                .cloned()
                .collect::<Vec<_>>(),
        );
        let a = b.amount(&mut rng, &s2).max(3);
        let a2 = rng.range(1, a as u64) as u128;
        let a3 = rng.range(1, a2 as u64) as u128;
        if rng.chance(50) {
            b.new_block(&mut rng);
        }
        b.tx(
            &mut rng,
            &s2,
            &[
                (s2.clone(), r.clone(), a),
                (r.clone(), x.clone(), a2),
                (x.clone(), r.clone(), a3),
            ],
            true,
        );
        motifs.push("seed_round_trip".into());
        (b.txs.len() - 1, r)
    } else {
        (si, to)
    };
    let seed_tx = b.txs[si].clone();
    let seed = AccountSeed {
        tx_hash: seed_tx.hash.clone(),
        to: to.clone(),
        token: token.then(|| contract.clone()),
    };

    // Settings.
    let rule = rng.pick(&[
        AllocationRule::ProRata,
        AllocationRule::Fifo,
        AllocationRule::Lifo,
        AllocationRule::Libr,
        AllocationRule::Poison,
    ]);
    let seed_sum: u128 = seed_tx
        .transfers
        .iter()
        .filter(|x| x.to == to && x.from != to)
        .map(|x| x.amount.raw)
        .sum();
    // Movements per address (for busy thresholds at the edge).
    let mut moves: BTreeMap<Address, u32> = BTreeMap::new();
    for t in &b.txs {
        if t.success {
            for x in &t.transfers {
                if x.from != x.to {
                    *moves.entry(x.from.clone()).or_default() += 1;
                    *moves.entry(x.to.clone()).or_default() += 1;
                }
            }
        }
        if !token && t.fee > 0 {
            *moves.entry(t.from.clone()).or_default() += 1;
        }
    }
    let counts: Vec<u32> = moves.values().copied().collect();
    let max_history = match rng.below(50) {
        0 => 0,
        1..=20 => rng.pick(&counts),
        21..=25 => rng.pick(&counts).saturating_sub(1),
        _ => rng.range(4, 30) as u32,
    };
    let transfer_amounts: Vec<u128> = b
        .txs
        .iter()
        .flat_map(|t| t.transfers.iter().map(|x| x.amount.raw))
        .filter(|&a| a > 0 && a <= seed_sum)
        .collect();
    let seed_share = if rng.chance(10) && seed_sum > 1 {
        Some(rng.range(1, (seed_sum.min(u64::MAX as u128)) as u64) as u128)
    } else {
        None
    };
    let traced = seed_share.unwrap_or(seed_sum);
    let min_amount = match rng.below(20) {
        0..=8 => None,
        9..=12 if !transfer_amounts.is_empty() => {
            let a = rng.pick(&transfer_amounts);
            (a <= traced).then_some(a)
        }
        13..=17 => Some((traced / rng.range(5, 400) as u128).max(1)),
        18 => Some(traced + 1),
        _ => Some(0),
    };
    let blocks: Vec<u64> = b
        .txs
        .iter()
        .filter_map(|t| t.block.as_ref().map(|x| x.height))
        .filter(|&h| h >= seed_tx.block.as_ref().unwrap().height)
        .collect();
    let as_of_height = match rng.below(100) {
        // Before the seed: refused (§4.5 rule 1).
        0..=1 => Some(seed_tx.block.as_ref().unwrap().height - 1),
        2..=46 => Some(rng.pick(&blocks)),
        _ => None,
    };
    let mixed_in = if rng.chance(5) {
        Some(rng.pick(&b.txs).hash.clone())
    } else {
        None
    };
    let config = AccountTraceConfig {
        direction,
        max_hops: if rng.chance(2) {
            0
        } else {
            rng.pick(&[1, 2, 2, 2, 3, 3, 4])
        },
        max_addresses: if rng.chance(1) {
            0
        } else {
            rng.range(1, 8) as u32
        },
        max_history,
        min_amount,
        rule,
        check_addresses: false,
        seed_share,
        mixed_in,
        as_of_height,
        ..AccountTraceConfig::default()
    };
    let failing = if rng.chance(6) {
        vec![rng.pick(&parts)]
    } else {
        Vec::new()
    };
    let ghost = if rng.chance(7) {
        let st = seed_tx.block.as_ref().unwrap();
        let g = address(chain, 0x6405_7000);
        let a = rng.range(1, 400) as u128 * unit / 3 + 1;
        motifs.push("ghost".into());
        Some(Transfer {
            tx_hash: seed_tx.hash.clone(),
            index: seed_tx.transfers.iter().map(|x| x.index).max().unwrap_or(0) + 1,
            block_height: st.height,
            tx_index: seed_tx.tx_index,
            time: st.time,
            from: g,
            to: to.clone(),
            asset: b.asset.clone(),
            amount: Amount::new(a, b.asset.decimals),
            kind: if token {
                TransferKind::Token
            } else {
                TransferKind::Internal
            },
        })
    } else {
        None
    };
    let strip_positions = chain == Chain::Ethereum && token;
    let ordinals = chain == Chain::Tron && token && rng.chance(80);
    motifs.sort();
    motifs.dedup();
    Case {
        name: format!(
            "synthetic #{n} ({:?} {} {:?} {:?}; {})",
            chain,
            if token { "token" } else { "native" },
            direction,
            rule,
            motifs.join(",")
        ),
        chain,
        txs: b.txs,
        seed,
        config,
        failing,
        page: rng.range(2, 9) as usize,
        strip_positions,
        ordinals,
        ghost,
    }
}
