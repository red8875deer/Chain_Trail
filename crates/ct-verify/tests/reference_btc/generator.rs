//! Deterministic synthetic graphs (xorshift, fixed seeds) for the reference comparison: random
//! "worlds" of transactions grown forward from a seed or backward to it, built from templates
//! for every shape TRACING.md has a rule for (payments with each change signal, peel steps,
//! consolidations and service spends with the one-owner samples, batch payouts, mining
//! payouts, the four CoinJoin kinds with change and coordinator fees, Whirlpool Tx0, Lightning
//! closes, OP_RETURN outputs, inconsistent and unconfirmed transactions), with random
//! settings (hops, budgets, minimum, address checks, stop level, as of a block, peel-chain
//! allowance, continuations). Odd data (missing transactions or spends, a spend without its
//! transaction, failing address checks) is served the way a replay serves a recording. One case
//! in each turn of [`KINDS`] comes from each mode of `boundaries.rs`, which puts one rule's
//! boundary where it decides.

use std::collections::{BTreeMap, HashMap, HashSet};

use ct_core::{
    Address, BlockRef, Chain, Confidence, OutputSpend, ScriptType, TxInput, TxOutput, UtxoTx,
};
use ct_trace::testing::Recording;
use ct_trace::{Direction, Seed, TraceConfig};

#[path = "boundaries.rs"]
pub mod boundaries;

/// Spends as the in-memory provider derives them: the transaction whose input spends each
/// output, if any (the generator never spends an output twice).
pub fn derive_spends(txs: &BTreeMap<String, UtxoTx>, tx: &UtxoTx) -> Vec<OutputSpend> {
    tx.outputs
        .iter()
        .map(|o| {
            let spender = txs.values().find_map(|t| {
                t.inputs
                    .iter()
                    .position(|i| {
                        i.prev_txid.as_deref() == Some(&tx.txid) && i.prev_vout == o.index
                    })
                    .map(|vin| (t, vin as u32))
            });
            match spender {
                Some((t, vin)) => OutputSpend {
                    spent: true,
                    spending_txid: Some(t.txid.clone()),
                    spending_vin: Some(vin),
                    block: t.block.clone(),
                },
                None => OutputSpend {
                    spent: false,
                    spending_txid: None,
                    spending_vin: None,
                    block: None,
                },
            }
        })
        .collect()
}

pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Rng {
        let mut r = Rng(seed ^ 0x9e37_79b9_7f4a_7c15);
        for _ in 0..4 {
            r.next();
        }
        r
    }

    pub fn next(&mut self) -> u64 {
        // xorshift64*
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    pub fn below(&mut self, n: u64) -> u64 {
        if n == 0 { 0 } else { self.next() % n }
    }

    /// Inclusive.
    pub fn range(&mut self, lo: u64, hi: u64) -> u64 {
        if hi <= lo {
            lo
        } else {
            lo + self.below(hi - lo + 1)
        }
    }

    pub fn chance(&mut self, pct: u64) -> bool {
        self.below(100) < pct
    }

    pub fn pick<T: Clone>(&mut self, v: &[T]) -> T {
        v[self.below(v.len() as u64) as usize].clone()
    }

    pub fn weighted<T: Copy>(&mut self, v: &[(T, u64)]) -> T {
        let total: u64 = v.iter().map(|x| x.1).sum();
        let mut r = self.below(total);
        for &(t, w) in v {
            if r < w {
                return t;
            }
            r -= w;
        }
        v[0].0
    }
}

/// One synthetic case: a graph, a seed and settings, and how the data is served.
pub struct Case {
    pub name: String,
    pub seed: Seed,
    pub config: TraceConfig,
    pub txs: BTreeMap<String, UtxoTx>,
    pub summaries: HashMap<Address, (u64, u64)>,
    pub failing: Vec<Address>,
    /// `Some`: served exactly as this recording (odd data); `None`: by the in-memory provider.
    pub replay: Option<Recording>,
}

#[derive(Debug, Clone)]
pub struct Coin {
    pub txid: String,
    pub vout: u32,
    pub address: Option<Address>,
    pub value: u64,
    pub script: ScriptType,
    /// `None`: in an unconfirmed transaction.
    pub height: Option<u64>,
}

#[derive(Clone)]
struct OutSpec {
    address: Option<Address>,
    value: u64,
    script: ScriptType,
}

fn out(a: &Address, value: u64) -> OutSpec {
    OutSpec {
        address: Some(a.clone()),
        value,
        script: ScriptType::P2wpkh,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum T {
    Payment,
    Peel,
    Consolidation,
    ServiceSpend,
    Batch,
    Whirlpool,
    WabiSabi,
    Chip,
    Generic,
    Tx0,
    Close,
    Inconsistent,
}

/// How the fresh inputs a consolidation adds were funded: what its samples will find.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Src {
    Coinbase,
    Funded,
    Old,
    CoinJoin,
    Funder,
    Missing,
}

const MULTISIG: &str = "OP_PUSHNUM_2 OP_PUSHBYTES_33";

fn block_time(height: u64) -> u64 {
    1_700_000_000 + height * 600
}

pub struct World {
    pub rng: Rng,
    pub txs: BTreeMap<String, UtxoTx>,
    next_addr: u64,
    /// Transactions left out of the data (served as missing).
    missing: HashSet<String>,
    /// Outputs not spent yet, for joining routes (backward).
    spare: Vec<Coin>,
    funder: Option<Address>,
    /// Templates used, for the case's name.
    pub used: Vec<&'static str>,
    /// Activity set by a scenario (busy addresses, failing checks).
    busy: Vec<(Address, (u64, u64))>,
    fail: Vec<Address>,
}

impl World {
    pub fn new(seed: u64) -> World {
        World {
            rng: Rng::new(seed),
            txs: BTreeMap::new(),
            next_addr: 0,
            missing: HashSet::new(),
            spare: Vec::new(),
            funder: None,
            used: Vec::new(),
            busy: Vec::new(),
            fail: Vec::new(),
        }
    }

    pub fn addr(&mut self) -> Address {
        self.next_addr += 1;
        let mut h = [0u8; 20];
        h[..8].copy_from_slice(&self.next_addr.to_be_bytes());
        let r = self.rng.next().to_be_bytes();
        h[8..16].copy_from_slice(&r);
        h[16] = 0xc7;
        Address::bitcoin_p2pkh(h)
    }

    fn txid(&mut self) -> String {
        loop {
            let id = format!(
                "{:016x}{:016x}{:016x}{:016x}",
                self.rng.next(),
                self.rng.next(),
                self.rng.next(),
                self.rng.next()
            );
            if !self.txs.contains_key(&id) {
                return id;
            }
        }
    }

    fn script(&mut self) -> ScriptType {
        let k = self.rng.weighted(&[(0u8, 50), (1, 25), (2, 15), (3, 10)]);
        [
            ScriptType::P2wpkh,
            ScriptType::P2pkh,
            ScriptType::P2sh,
            ScriptType::P2tr,
        ][k as usize]
            .clone()
    }

    /// Build and store a transaction; returns its outputs as coins.
    fn make(
        &mut self,
        ins: &[Coin],
        outs: Vec<OutSpec>,
        height: Option<u64>,
        tweak: impl FnOnce(&mut UtxoTx),
    ) -> (String, Vec<Coin>) {
        let id = self.txid();
        let total_in: u64 = ins.iter().map(|c| c.value).sum();
        let total_out: u64 = outs.iter().map(|o| o.value).sum();
        let mut t = UtxoTx {
            chain: Chain::Bitcoin,
            txid: id.clone(),
            block: height.map(|h| BlockRef {
                height: h,
                hash: format!("{h:064x}"),
                time: block_time(h),
            }),
            version: 2,
            locktime: 0,
            inputs: ins
                .iter()
                .map(|c| TxInput {
                    prev_txid: Some(c.txid.clone()),
                    prev_vout: c.vout,
                    address: c.address.clone(),
                    value: c.value,
                    script_type: Some(c.script.clone()),
                    is_coinbase: false,
                    sequence: u32::MAX,
                    witness_script: None,
                })
                .collect(),
            outputs: outs
                .iter()
                .enumerate()
                .map(|(n, o)| TxOutput {
                    index: n as u32,
                    address: o.address.clone(),
                    value: o.value,
                    script_type: o.script.clone(),
                    script_pubkey: String::new(),
                })
                .collect(),
            fee: total_in.saturating_sub(total_out),
            vsize: 200,
        };
        tweak(&mut t);
        let coins = t
            .outputs
            .iter()
            .map(|o| Coin {
                txid: id.clone(),
                vout: o.index,
                address: o.address.clone(),
                value: o.value,
                script: o.script_type.clone(),
                height,
            })
            .collect();
        self.txs.insert(id.clone(), t);
        (id, coins)
    }

    fn coinbase(&mut self, outs: Vec<OutSpec>, height: u64) -> (String, Vec<Coin>) {
        self.make(&[], outs, Some(height), |t| {
            t.inputs.push(TxInput {
                prev_txid: None,
                prev_vout: u32::MAX,
                address: None,
                value: 0,
                script_type: None,
                is_coinbase: true,
                sequence: u32::MAX,
                witness_script: None,
            });
            t.fee = 0;
        })
    }

    /// A coin of `value` from outside the traced graph, made at `height`.
    fn source(&mut self, value: u64, height: u64, kind: Src) -> Coin {
        let a = self.addr();
        let h = height.max(2);
        match kind {
            Src::Coinbase => {
                let (_, c) = self.coinbase(vec![out(&a, value)], h);
                c[0].clone()
            }
            Src::Funded | Src::Old | Src::Missing => {
                let h = if kind == Src::Old {
                    h.saturating_sub(13_000 + self.rng.below(20_000)).max(2)
                } else {
                    h
                };
                let cb = self.source(value + 5_000, h.saturating_sub(1).max(1), Src::Coinbase);
                let (id, c) = self.make(&[cb], vec![out(&a, value)], Some(h), |_| {});
                if kind == Src::Missing {
                    self.missing.insert(id);
                }
                c[0].clone()
            }
            Src::CoinJoin => {
                let e = value;
                let mut ins = Vec::new();
                for _ in 0..5 {
                    ins.push(self.source(e + 3_000, h.saturating_sub(2).max(1), Src::Coinbase));
                }
                let mut outs = vec![out(&a, e)];
                for _ in 0..4 {
                    let b = self.addr();
                    outs.push(out(&b, e));
                }
                let (_, c) = self.make(&ins, outs, Some(h), |_| {});
                c[0].clone()
            }
            Src::Funder => {
                let f = match &self.funder {
                    Some(f) => f.clone(),
                    None => {
                        let f = self.addr();
                        self.funder = Some(f.clone());
                        f
                    }
                };
                let (_, cb) =
                    self.coinbase(vec![out(&f, value + 7_000)], h.saturating_sub(1).max(1));
                let (_, c) = self.make(&cb, vec![out(&a, value)], Some(h), |_| {});
                c[0].clone()
            }
        }
    }

    fn src_kind(&mut self) -> Src {
        self.rng.weighted(&[
            (Src::Coinbase, 30),
            (Src::Funded, 40),
            (Src::Old, 10),
            (Src::CoinJoin, 5),
            (Src::Funder, 5),
            (Src::Missing, 2),
        ])
    }

    fn fresh(&mut self, value: u64, height: u64) -> Coin {
        let k = self.src_kind();
        let k = if k == Src::CoinJoin && value < 20_000 {
            Src::Funded
        } else {
            k
        };
        self.source(value, height, k)
    }

    /// Split `total` into `n` random parts (each at least 1 when `total` allows).
    fn split(&mut self, total: u64, n: usize) -> Vec<u64> {
        if n == 0 {
            return Vec::new();
        }
        let mut cuts: Vec<u64> = (0..n - 1).map(|_| self.rng.below(total + 1)).collect();
        cuts.sort();
        let mut parts = Vec::with_capacity(n);
        let mut prev = 0;
        for c in cuts {
            parts.push(c - prev);
            prev = c;
        }
        parts.push(total - prev);
        parts
    }

    /// A tx of template `t` spending `main` (plus any inputs the template adds), at `height`.
    pub fn spend(&mut self, t: T, main: Vec<Coin>, height: Option<u64>) -> (String, Vec<Coin>) {
        let h =
            height.unwrap_or_else(|| main.iter().filter_map(|c| c.height).max().unwrap_or(10) + 1);
        self.used.push(match t {
            T::Payment => "payment",
            T::Peel => "peel",
            T::Consolidation => "consolidation",
            T::ServiceSpend => "service-spend",
            T::Batch => "batch",
            T::Whirlpool => "whirlpool",
            T::WabiSabi => "wabisabi",
            T::Chip => "chip",
            T::Generic => "generic",
            T::Tx0 => "tx0",
            T::Close => "close",
            T::Inconsistent => "inconsistent",
        });
        match t {
            T::Payment => self.payment(main, height),
            T::Peel => self.peel(main, height),
            T::Consolidation | T::ServiceSpend => {
                self.consolidation(main, height, h, t == T::ServiceSpend)
            }
            T::Batch => self.batch(main, height, h),
            T::Whirlpool => self.whirlpool(main, height, h),
            T::WabiSabi => self.wabisabi(main, height, h),
            T::Chip => self.chip(main, height, h),
            T::Generic => self.generic(main, height, h),
            T::Tx0 => self.tx0(main, height, h),
            T::Close => self.close(main, height),
            T::Inconsistent => {
                let total: u64 = main.iter().map(|c| c.value).sum();
                let a = self.addr();
                let b = self.addr();
                let outs = vec![out(&a, total / 2 + 1_000), out(&b, total / 2 + 1_000)];
                self.make(&main, outs, height, |_| {})
            }
        }
    }

    fn fee(&mut self, total: u64) -> u64 {
        (total / 50).min(self.rng.range(0, 3_000))
    }

    fn payment(&mut self, main: Vec<Coin>, height: Option<u64>) -> (String, Vec<Coin>) {
        let total: u64 = main.iter().map(|c| c.value).sum();
        let fee = self.fee(total);
        let avail = total - fee;
        let n = self.rng.weighted(&[(1usize, 20), (2, 55), (3, 25)]);
        let mut values = self.split(avail, n);
        // Round payment: one output round, the rest of the value in the other.
        if n == 2 && self.rng.chance(30) && avail > 30_000 {
            let round = (self.rng.range(1, avail / 10_000 - 1)) * 10_000;
            values = vec![round, avail - round];
            if self.rng.chance(50) {
                values.swap(0, 1);
            }
        }
        let in_script = main[0].script.clone();
        let mut outs: Vec<OutSpec> = values
            .iter()
            .map(|&v| {
                let a = self.addr();
                let s = self.script();
                OutSpec {
                    address: Some(a),
                    value: v,
                    script: s,
                }
            })
            .collect();
        // Script type: exactly one output of the inputs' type.
        if self.rng.chance(30) {
            let k = self.rng.below(outs.len() as u64) as usize;
            for (i, o) in outs.iter_mut().enumerate() {
                o.script = if i == k {
                    in_script.clone()
                } else if in_script == ScriptType::P2pkh {
                    ScriptType::P2sh
                } else {
                    ScriptType::P2pkh
                };
            }
        }
        // Address reuse: change back to an input's address.
        if self.rng.chance(25) && main[0].address.is_some() {
            let k = self.rng.below(outs.len() as u64) as usize;
            outs[k].address = main[self.rng.below(main.len() as u64) as usize]
                .address
                .clone();
        }
        if self.rng.chance(4) {
            let k = self.rng.below(outs.len() as u64) as usize;
            outs[k].address = None;
            outs[k].script = ScriptType::P2pk;
        }
        if self.rng.chance(10) {
            let v = if self.rng.chance(20) && outs[0].value > 1_000 {
                outs[0].value -= 600;
                600
            } else {
                0
            };
            let k = self.rng.below(outs.len() as u64 + 1) as usize;
            outs.insert(
                k,
                OutSpec {
                    address: None,
                    value: v,
                    script: ScriptType::OpReturn,
                },
            );
        }
        self.make(&main, outs, height, |_| {})
    }

    fn peel(&mut self, main: Vec<Coin>, height: Option<u64>) -> (String, Vec<Coin>) {
        let main: Vec<Coin> = main.into_iter().take(2).collect();
        let total: u64 = main.iter().map(|c| c.value).sum();
        let fee = self.fee(total);
        let avail = total - fee;
        let pct = if self.rng.chance(85) {
            self.rng.range(2, 16)
        } else {
            self.rng.range(17, 45)
        };
        let mut pay = (avail * pct / 100).max(1);
        if self.rng.chance(40) && pay > 20_000 {
            pay = pay / 10_000 * 10_000;
        }
        let pay = pay.min(avail);
        let mut change = avail - pay;
        if change.is_multiple_of(10) && change > 0 {
            change -= 1;
        }
        let pa = self.addr();
        let in_script = main[0].script.clone();
        let other = if in_script == ScriptType::P2pkh {
            ScriptType::P2sh
        } else {
            ScriptType::P2pkh
        };
        let ca = if self.rng.chance(45) {
            main[0].address.clone().unwrap_or_else(|| self.addr())
        } else {
            self.addr()
        };
        let script_signal = self.rng.chance(50);
        let mut outs = vec![
            OutSpec {
                address: Some(pa),
                value: pay,
                script: if script_signal {
                    other.clone()
                } else {
                    in_script.clone()
                },
            },
            OutSpec {
                address: Some(ca),
                value: change,
                script: in_script,
            },
        ];
        if self.rng.chance(50) {
            outs.swap(0, 1);
        }
        if self.rng.chance(8) {
            outs.push(OutSpec {
                address: None,
                value: 0,
                script: ScriptType::OpReturn,
            });
        }
        self.make(&main, outs, height, |_| {})
    }

    fn consolidation(
        &mut self,
        main: Vec<Coin>,
        height: Option<u64>,
        h: u64,
        service: bool,
    ) -> (String, Vec<Coin>) {
        let n_addr = self.rng.weighted(&[
            (19usize, 5),
            (20, 10),
            (30, 15),
            (49, 10),
            (50, 25),
            (60, 20),
            (75, 15),
        ]);
        let postmix = self.rng.chance(25);
        let kind = if postmix && self.rng.chance(70) {
            Src::CoinJoin
        } else {
            self.rng.weighted(&[
                (Src::Funded, 30),
                (Src::Old, 25),
                (Src::CoinJoin, 15),
                (Src::Funder, 20),
                (Src::Missing, 5),
                (Src::Coinbase, 5),
            ])
        };
        let mut ins = main.clone();
        let mut addrs: HashSet<Address> = main.iter().filter_map(|c| c.address.clone()).collect();
        let big = main.iter().map(|c| c.value).max().unwrap_or(100_000);
        let mut k = 0;
        while addrs.len() < n_addr {
            // The five largest decide the samples: make them of the chosen kind.
            let v = match (postmix, k < 6) {
                (true, true) => std_at_least(big + 1_000 + 1_000 * k as u64),
                (true, false) => self
                    .rng
                    .pick(&[100_000u64, 1_000_000, 50_000, 200_000, 20_000])
                    .min(std_at_least(big)),
                (false, true) => big + 1_000 + self.rng.range(0, big),
                (false, false) => self.rng.range(10_000, big.max(20_000)),
            };
            let src = if k < 6 { kind } else { self.src_kind() };
            let src = if src == Src::Missing && k >= 6 {
                Src::Funded
            } else {
                src
            };
            let back = self.rng.range(1, 30);
            let c = self.source(v, h.saturating_sub(back), src);
            if let Some(a) = &c.address {
                addrs.insert(a.clone());
            }
            ins.push(c.clone());
            // Sometimes the same address twice.
            if self.rng.chance(10) {
                let v = if postmix {
                    100_000
                } else {
                    self.rng.range(10_000, 50_000)
                };
                let mut d = self.source(v, h.saturating_sub(5), Src::Coinbase);
                if let (Some(a), Some(t)) = (c.address.clone(), self.txs.get_mut(&d.txid)) {
                    t.outputs[0].address = Some(a.clone());
                    d.address = Some(a);
                }
                ins.push(d);
            }
            k += 1;
        }
        if self.rng.chance(10) {
            let mut d = self.source(
                if postmix { 50_000 } else { 30_000 },
                h.saturating_sub(3),
                Src::Coinbase,
            );
            if let Some(t) = self.txs.get_mut(&d.txid) {
                t.outputs[0].address = None;
                t.outputs[0].script_type = ScriptType::P2pk;
            }
            d.address = None;
            d.script = ScriptType::P2pk;
            ins.push(d);
        }
        // Shuffle a little so the main coin is not always first.
        let n = ins.len();
        for i in 0..n {
            let j = self.rng.below(n as u64) as usize;
            ins.swap(i, j);
        }
        let total: u64 = ins.iter().map(|c| c.value).sum();
        let fee = self.fee(total);
        let avail = total - fee;
        let outs = if service {
            let r = self.rng.range(3, (addrs.len() / 5).max(3) as u64 + 1) as usize;
            let values = self.split(avail, r);
            values
                .into_iter()
                .map(|v| {
                    let a = self.addr();
                    out(&a, v)
                })
                .collect()
        } else if self.rng.chance(40) {
            // Regathering shape: a chosen amount plus change.
            let chosen = (avail / 2 / 1_000_000).max(1) * 1_000_000;
            let chosen = if chosen >= avail { avail / 2 } else { chosen };
            let a = self.addr();
            let b = self.addr();
            let mut rest = avail - chosen;
            if rest.is_multiple_of(1_000_000) {
                rest -= 1;
            }
            vec![out(&a, chosen), out(&b, rest)]
        } else if self.rng.chance(50) {
            let a = self.addr();
            vec![out(&a, avail)]
        } else {
            let a = self.addr();
            let b = self.addr();
            let x = self.rng.range(1, avail - 1);
            vec![out(&a, x), out(&b, avail - x)]
        };
        self.make(&ins, outs, height, |_| {})
    }

    fn batch(&mut self, main: Vec<Coin>, height: Option<u64>, h: u64) -> (String, Vec<Coin>) {
        let n = self.rng.weighted(&[
            (19usize, 5),
            (20, 10),
            (35, 10),
            (50, 25),
            (70, 15),
            (100, 20),
            (120, 15),
        ]);
        let mut ins = main;
        let extra = self.rng.range(0, 3);
        for _ in 0..extra {
            let v = self.rng.range(50_000, 5_000_000);
            let k = if self.rng.chance(60) {
                Src::Coinbase
            } else {
                self.src_kind()
            };
            let back = self.rng.range(1, 50);
            ins.push(self.source(v, h.saturating_sub(back), k));
        }
        let total: u64 = ins.iter().map(|c| c.value).sum();
        let fee = self.fee(total);
        let values = self.split(total - fee, n);
        let mut outs: Vec<OutSpec> = values
            .into_iter()
            .map(|v| {
                let a = self.addr();
                out(&a, v)
            })
            .collect();
        if self.rng.chance(10) {
            outs[0].address = None;
            outs[0].script = ScriptType::P2pk;
        }
        self.make(&ins, outs, height, |_| {})
    }

    fn whirlpool(&mut self, main: Vec<Coin>, height: Option<u64>, h: u64) -> (String, Vec<Coin>) {
        let n = self.rng.range(5, 8) as usize;
        let mut ins: Vec<Coin> = main.into_iter().take(n - 1).collect();
        let e = ins
            .iter()
            .map(|c| c.value)
            .min()
            .unwrap_or(100_000)
            .saturating_sub(500)
            .max(1_000);
        while ins.len() < n {
            let v = e + self.rng.range(0, 2_000);
            let c = self.source(v, h.saturating_sub(3), Src::Funded);
            ins.push(c);
        }
        let outs: Vec<OutSpec> = (0..n)
            .map(|_| {
                let a = self.addr();
                out(&a, e)
            })
            .collect();
        self.make(&ins, outs, height, |_| {})
    }

    fn wabisabi(&mut self, main: Vec<Coin>, height: Option<u64>, h: u64) -> (String, Vec<Coin>) {
        let n_in = self.rng.range(50, 56) as usize;
        let n_out = self.rng.range(50, 60) as usize;
        let mut ins = main;
        while ins.len() < n_in {
            let v = self.rng.range(200_000, 3_000_000);
            ins.push(self.source(v, h.saturating_sub(4), Src::Coinbase));
        }
        let total: u64 = ins.iter().map(|c| c.value).sum();
        let avail = total - total / 100;
        let denoms = [
            5_000u64, 8_192, 10_000, 16_384, 19_683, 20_000, 50_000, 100_000, 131_072, 200_000,
            262_144, 500_000,
        ];
        let std_share = self.rng.range(45, 90);
        let mut outs = Vec::new();
        let mut used = 0;
        for i in 0..n_out - 1 {
            let v = if (i as u64 * 100) < std_share * n_out as u64 {
                self.rng.pick(&denoms)
            } else {
                self.rng.range(6_000, 400_000)
            };
            used += v;
            let a = self.addr();
            outs.push(out(&a, v));
        }
        let a = self.addr();
        outs.push(out(&a, avail.saturating_sub(used).max(1)));
        if self.rng.chance(15) {
            // A few outputs to repeated addresses.
            for i in 1..6 {
                outs[i].address = outs[0].address.clone();
            }
        }
        self.make(&ins, outs, height, |_| {})
    }

    fn chip(&mut self, main: Vec<Coin>, height: Option<u64>, h: u64) -> (String, Vec<Coin>) {
        let total_main: u64 = main.iter().map(|c| c.value).sum();
        let k = (0..14)
            .rev()
            .find(|&k| (100_000u64 << k) * 5 <= total_main)
            .unwrap_or(0);
        let k = if self.rng.chance(30) && k > 0 {
            k - 1
        } else {
            k
        };
        let e = 100_000u64 << k;
        let e = if self.rng.chance(8) { e + 1 } else { e };
        let n = self.rng.range(5, 9) as usize;
        let rem = if self.rng.chance(50) {
            self.rng.range(1, e / 10)
        } else {
            0
        };
        let need = e * n as u64 + rem + 2_000;
        let mut ins = main;
        let have: u64 = ins.iter().map(|c| c.value).sum();
        if have < need {
            ins.push(self.source(need - have, h.saturating_sub(2), Src::Funded));
        } else if ins
            .iter()
            .filter_map(|c| c.address.clone())
            .collect::<HashSet<_>>()
            .len()
            < 2
        {
            ins.push(self.source(20_000, h.saturating_sub(2), Src::Funded));
        }
        let total: u64 = ins.iter().map(|c| c.value).sum();
        let mut outs: Vec<OutSpec> = (0..n)
            .map(|_| {
                let a = self.addr();
                out(&a, e)
            })
            .collect();
        let mut rest = total - e * n as u64 - 1_000;
        if rem > 0 {
            let a = self.addr();
            outs.push(out(&a, rem));
            rest -= rem;
        }
        // Whatever is left is the fee, unless the chips would not cover it.
        let _ = rest;
        self.make(&ins, outs, height, |_| {})
    }

    /// A generic (JoinMarket-style) round: `count` equal outputs, each participant's change,
    /// sometimes a coordinator's fee, sometimes a second level (Wasabi 1.x).
    fn generic(&mut self, main: Vec<Coin>, height: Option<u64>, h: u64) -> (String, Vec<Coin>) {
        let count = self
            .rng
            .weighted(&[(3usize, 35), (4, 25), (5, 20), (7, 10), (2, 5), (9, 5)]);
        let mut ins = main;
        let smallest = ins.iter().map(|c| c.value).min().unwrap_or(1_000_000);
        let e = (smallest * self.rng.range(30, 90) / 100).max(20_000);
        let e = if e >= smallest {
            smallest.saturating_sub(15_000).max(1)
        } else {
            e
        };
        while ins.len() < count {
            let v = e + self.rng.range(0, e) + 15_000;
            let c = self.source(v, h.saturating_sub(3), Src::Funded);
            ins.push(c);
        }
        if self.rng.chance(15) {
            // An ambiguous pair: two inputs whose changes would match the same output.
            let v = ins[0].value + 3;
            ins.push(self.source(v, h.saturating_sub(3), Src::Funded));
        }
        let mut outs: Vec<OutSpec> = (0..count)
            .map(|_| {
                let a = self.addr();
                out(&a, e)
            })
            .collect();
        let mut used: u64 = e * count as u64;
        if self.rng.chance(15) {
            // A second level (Wasabi 1.x): two outputs of about 2e, paid by their own input.
            let level = 2 * e + 7;
            ins.push(self.source(2 * level + 20_000, h.saturating_sub(3), Src::Funded));
            for _ in 0..2 {
                let a = self.addr();
                outs.push(out(&a, level));
            }
            used += 2 * level;
        }
        let total: u64 = ins.iter().map(|c| c.value).sum();
        for input in &ins {
            let v = input.value;
            if v <= e + 2_000 || self.rng.chance(15) {
                continue;
            }
            let fee = self.rng.range(0, 9_000).min(v - e - 1);
            let c = v - e - fee;
            if used + c > total {
                continue;
            }
            used += c;
            let a = self.addr();
            outs.push(out(&a, c));
        }
        if self.rng.chance(35) && total > used + 10_000 {
            // The coordinator's fee.
            let a = self.addr();
            let fee = (total - used) / 2;
            outs.push(out(&a, fee));
        }
        if self.rng.chance(10) {
            // Equal outputs to one address: one owner, not a CoinJoin.
            outs[1].address = outs[0].address.clone();
            let k = 2 % outs.len();
            outs[k].address = outs[0].address.clone();
        }
        let n = outs.len();
        for i in 0..n {
            let j = self.rng.below(n as u64) as usize;
            outs.swap(i, j);
        }
        self.make(&ins, outs, height, |_| {})
    }

    fn tx0(&mut self, main: Vec<Coin>, height: Option<u64>, h: u64) -> (String, Vec<Coin>) {
        let pools = [100_000u64, 1_000_000, 5_000_000, 50_000_000];
        let have: u64 = main.iter().map(|c| c.value).sum();
        let pool = pools
            .iter()
            .rev()
            .copied()
            .find(|&p| p * 3 < have)
            .unwrap_or(100_000);
        let pool = if self.rng.chance(20) {
            self.rng.pick(&pools)
        } else {
            pool
        };
        let premix = match self.rng.below(10) {
            0 => pool,                      // exactly the pool: not a Tx0
            1 => pool + pool * 5 / 100,     // the upper bound
            2 => pool + pool * 5 / 100 + 1, // just past it
            _ => pool + self.rng.range(1, pool * 5 / 100),
        };
        let n = self
            .rng
            .weighted(&[(1usize, 5), (2, 20), (3, 25), (5, 25), (8, 15), (20, 10)]);
        let fee_value = self
            .rng
            .weighted(&[(pool / 20, 45), (pool / 40, 25), (pool / 30, 30)]);
        let mut ins = main;
        let need = premix * n as u64 + fee_value + 50_000;
        let have: u64 = ins.iter().map(|c| c.value).sum();
        if have < need {
            ins.push(self.source(need - have, h.saturating_sub(2), Src::Funded));
        }
        let total: u64 = ins.iter().map(|c| c.value).sum();
        let mut outs: Vec<OutSpec> = (0..n)
            .map(|_| {
                let a = self.addr();
                out(&a, premix)
            })
            .collect();
        let a = self.addr();
        outs.push(out(&a, fee_value));
        let change = total - premix * n as u64 - fee_value - 1_500;
        let others = self.rng.range(1, 3);
        let parts = self.split(change, others as usize);
        for p in parts {
            let a = self.addr();
            outs.push(out(&a, p));
        }
        if n >= 3 && self.rng.chance(30) {
            // Enough inputs from enough addresses that the Tx0 also meets the generic
            // CoinJoin rule (§3.2: then no change guess).
            while ins.len() < n {
                let c = self.source(30_000, h.saturating_sub(2), Src::Funded);
                ins.push(c);
            }
            let total: u64 = ins.iter().map(|c| c.value).sum();
            let last = outs.len() - 1;
            outs[last].value += total - outs.iter().map(|o| o.value).sum::<u64>() - 1_500;
        }
        let op_returns = self.rng.weighted(&[(1usize, 88), (0, 6), (2, 6)]);
        for _ in 0..op_returns {
            let k = self.rng.below(outs.len() as u64 + 1) as usize;
            outs.insert(
                k,
                OutSpec {
                    address: None,
                    value: 0,
                    script: ScriptType::OpReturn,
                },
            );
        }
        if self.rng.chance(8) && n >= 2 {
            let i = outs.iter().position(|o| o.value == premix).unwrap();
            let j = outs.iter().rposition(|o| o.value == premix).unwrap();
            outs[j].address = outs[i].address.clone();
        } else if self.rng.chance(10) {
            // A premix output's address also on the change.
            let i = outs.iter().position(|o| o.value == premix).unwrap();
            if let Some(j) = outs
                .iter()
                .rposition(|o| o.value != premix && o.script != ScriptType::OpReturn)
            {
                outs[j].address = outs[i].address.clone();
            }
        }
        self.make(&ins, outs, height, |_| {})
    }

    fn close(&mut self, main: Vec<Coin>, height: Option<u64>) -> (String, Vec<Coin>) {
        let c = main[0].clone();
        let total = c.value;
        let fee = self.fee(total);
        let force = self.rng.chance(35);
        let n = if force {
            self.rng.range(1, 4) as usize
        } else {
            self.rng.weighted(&[(1usize, 40), (2, 50), (3, 10)])
        };
        let values = self.split(total - fee, n);
        let outs: Vec<OutSpec> = values
            .into_iter()
            .map(|v| {
                let a = self.addr();
                out(&a, v)
            })
            .collect();
        let k1 = format!(
            "02{:016x}{:016x}{:016x}{:016x}",
            self.rng.next(),
            self.rng.next(),
            self.rng.next(),
            self.rng.next()
        );
        let k2 = format!(
            "03{:016x}{:016x}{:016x}{:016x}",
            self.rng.next(),
            self.rng.next(),
            self.rng.next(),
            self.rng.next()
        );
        let bad = self.rng.chance(8);
        // §3.3: the two key items are not examined, whatever their length or characters.
        let k2 = if self.rng.chance(8) {
            k2[..64].to_string()
        } else if self.rng.chance(12) {
            format!("{k2}ab")
        } else {
            k2
        };
        let k1 = match self.rng.below(16) {
            0 => "OP_0".to_string(),
            1 => "zz".to_string(),
            _ => k1,
        };
        let ws = if bad {
            format!("{MULTISIG} {k1} OP_PUSHNUM_2 OP_CHECKMULTISIG")
        } else {
            format!("{MULTISIG} {k1} OP_PUSHBYTES_33 {k2} OP_PUSHNUM_2 OP_CHECKMULTISIG")
        };
        // "Separated by runs of whitespace": now and then two spaces, or a tab, a line break
        // or other Unicode whitespace, between two items.
        let ws = if self.rng.chance(16) {
            let sep = self.rng.pick(&["  ", "\t", "\n", " \u{a0}"]);
            ws.replacen(" OP_PUSHNUM_2", &format!("{sep}OP_PUSHNUM_2"), 1)
        } else {
            ws
        };
        let lock = 0x2000_0000 | (self.rng.below(1 << 24) as u32);
        let seq = 0x8000_0000 | (self.rng.below(1 << 24) as u32);
        let half_force = self.rng.chance(20);
        self.make(&[c], outs, height, move |t| {
            t.inputs[0].witness_script = Some(ws);
            t.inputs[0].script_type = Some(ScriptType::P2wsh);
            if force {
                t.locktime = lock;
                t.inputs[0].sequence = if half_force { 0x7000_0000 } else { seq };
            }
        })
    }
}

// ---- cases ----

/// The smallest of 10ⁿ, 2·10ⁿ, 5·10ⁿ (standard denominations) at least `x`.
fn std_at_least(x: u64) -> u64 {
    let mut p = 10_000u64;
    loop {
        for m in [1, 2, 5] {
            if p * m >= x {
                return p * m;
            }
        }
        p *= 10;
    }
}

/// A seed's input value: small, ordinary or large.
fn value(r: &mut Rng) -> u64 {
    match r.weighted(&[(0u8, 10), (1, 60), (2, 30)]) {
        0 => r.range(1_000, 99_999),
        1 => r.range(100_000, 5_000_000),
        _ => r.range(10_000_000, 900_000_000),
    }
}

/// Settings drawn for a case.
fn settings(w: &mut World, direction: Direction) -> TraceConfig {
    let r = &mut w.rng;
    TraceConfig {
        direction,
        max_hops: r.weighted(&[(0u32, 3), (1, 15), (2, 30), (3, 25), (4, 15), (8, 12)]),
        max_txs: r.weighted(&[
            (1u32, 8),
            (2, 10),
            (4, 15),
            (8, 20),
            (12, 20),
            (30, 12),
            (100, 15),
        ]),
        min_amount: None,
        check_addresses: r.chance(85),
        stop_confidence: r.weighted(&[
            (Confidence::Medium, 75),
            (Confidence::High, 15),
            (Confidence::Low, 10),
        ]),
        seed_share: None,
        mixed_in: None,
        continued_from: None,
        as_of_height: None,
        max_chain_steps: if r.chance(50) {
            None
        } else {
            Some(r.range(0, 5) as u32)
        },
    }
}

/// Busy, failing and plain addresses among those in the graph.
fn activity(w: &mut World, case: &mut Case) {
    let mut addrs: Vec<Address> = Vec::new();
    let mut seen = HashSet::new();
    for t in case.txs.values() {
        for a in t.outputs.iter().filter_map(|o| o.address.as_ref()) {
            if seen.insert(a.clone()) {
                addrs.push(a.clone());
            }
        }
    }
    let busy_pct = w.rng.pick(&[0u64, 5, 12, 25]);
    for a in &addrs {
        if w.rng.chance(busy_pct) {
            let counts = w.rng.weighted(&[
                ((1_000u64, 100u64), 20),
                ((5_000, 600), 20),
                ((10_000, 1_000), 15),
                ((40_000, 9_000), 15),
                ((999, 100), 10),
                ((1_000, 99), 10),
                ((10_000, 999), 10),
            ]);
            case.summaries.insert(a.clone(), counts);
        } else if w.rng.chance(2) {
            case.failing.push(a.clone());
        }
    }
}

fn amount_of(case: &Case) -> Option<u64> {
    let tx = case.txs.get(match &case.seed {
        Seed::Output { txid, .. } | Seed::Payment { txid, .. } | Seed::Tx { txid } => txid,
    })?;
    Some(match &case.seed {
        Seed::Output { vout, .. } => tx.outputs.get(*vout as usize)?.value,
        Seed::Payment { address, .. } => tx
            .outputs
            .iter()
            .filter(|o| o.address.as_ref() == Some(address))
            .map(|o| o.value)
            .sum(),
        Seed::Tx { .. } if case.config.direction == Direction::Backward => tx.total_out(),
        Seed::Tx { .. } => tx
            .outputs
            .iter()
            .filter(|o| o.script_type != ScriptType::OpReturn)
            .map(|o| o.value)
            .sum(),
    })
}

/// Settings that depend on the graph: the minimum, as of a block, continuations.
fn finish(w: &mut World, case: &mut Case) {
    let amount = amount_of(case).unwrap_or(0);
    let seed_txid = match &case.seed {
        Seed::Output { txid, .. } | Seed::Payment { txid, .. } | Seed::Tx { txid } => txid.clone(),
    };
    let r = &mut w.rng;
    if r.chance(6) && amount > 1 {
        case.config.seed_share = Some(match r.below(12) {
            0 => 0,
            1 => amount + 1,
            2 => amount,
            _ => r.range(1, amount - 1),
        });
    }
    if r.chance(5) {
        case.config.mixed_in = Some(format!("{:064x}", r.next()));
    }
    let traced = case.config.seed_share.unwrap_or(amount).max(1);
    match r.below(10) {
        0..=5 => {}
        6 => case.config.min_amount = Some(traced),
        7 => case.config.min_amount = Some(r.range(1, traced)),
        8 => {
            // Exactly a seed output's part, or an output's value somewhere in the graph.
            let values: Vec<u64> = case
                .txs
                .values()
                .flat_map(|t| t.outputs.iter().map(|o| o.value))
                .filter(|&v| v > 0 && v <= traced)
                .collect();
            if !values.is_empty() {
                case.config.min_amount = Some(r.pick(&values));
            }
        }
        _ => case.config.min_amount = Some(if r.chance(30) { traced + 1 } else { 1 }),
    }
    // As of a block: often exactly the block of some spend after the seed.
    let seed_height = case
        .txs
        .get(&seed_txid)
        .and_then(|t| t.block.as_ref().map(|b| b.height));
    if r.chance(55) {
        let heights: Vec<u64> = case
            .txs
            .values()
            .filter_map(|t| t.block.as_ref().map(|b| b.height))
            .filter(|&h| seed_height.is_none_or(|s| h >= s))
            .collect();
        case.config.as_of_height = match (r.below(10), seed_height) {
            (0, Some(s)) => Some(s.saturating_sub(1)),
            (1, Some(s)) => Some(s),
            (2, _) => Some(10_000_000),
            _ if !heights.is_empty() => Some(r.pick(&heights)),
            _ => None,
        };
    }
}

fn into_case(w: &mut World, name: String, seed: Seed, config: TraceConfig) -> Case {
    let mut case = Case {
        name,
        seed,
        config,
        txs: std::mem::take(&mut w.txs),
        summaries: HashMap::new(),
        failing: Vec::new(),
        replay: None,
    };
    activity(w, &mut case);
    for (a, counts) in std::mem::take(&mut w.busy) {
        case.failing.retain(|f| *f != a);
        case.summaries.insert(a, counts);
    }
    for a in std::mem::take(&mut w.fail) {
        case.summaries.remove(&a);
        if !case.failing.contains(&a) {
            case.failing.push(a);
        }
    }
    finish(w, &mut case);
    if !w.missing.is_empty() {
        let all = case.txs.clone();
        let mut rec = recording(&all, &case.summaries, &case.failing);
        for m in &w.missing {
            rec.txs.remove(m);
        }
        case.replay = Some(rec);
    }
    case
}

/// The data as a recording: every transaction, its spends, and every address's activity
/// (a failing address is left out, so its check fails).
pub fn recording(
    txs: &BTreeMap<String, UtxoTx>,
    summaries: &HashMap<Address, (u64, u64)>,
    failing: &[Address],
) -> Recording {
    let mut rec = Recording::default();
    for t in txs.values() {
        rec.txs.insert(t.txid.clone(), t.clone());
        rec.outspends.insert(t.txid.clone(), derive_spends(txs, t));
        for a in t
            .outputs
            .iter()
            .filter_map(|o| o.address.as_ref())
            .chain(t.inputs.iter().filter_map(|i| i.address.as_ref()))
        {
            if failing.contains(a) {
                continue;
            }
            let (tx_count, spent) = summaries.get(a).copied().unwrap_or((2, 1));
            rec.summaries.insert(
                a.as_str().to_string(),
                ct_core::AddressSummary {
                    address: a.clone(),
                    tx_count,
                    received_outputs: tx_count,
                    received: 0,
                    spent_outputs: spent,
                    spent: 0,
                    // Unconfirmed activity that would make a count just under the threshold
                    // reach it (§3.3a counts transactions and spent outputs).
                    unconfirmed_tx_count: if tx_count == 999 || tx_count == 9_999 {
                        10
                    } else {
                        0
                    },
                    unconfirmed_delta: 0,
                },
            );
        }
    }
    rec
}

fn fwd_templates(focus: Option<T>) -> Vec<(T, u64)> {
    let mut v = vec![
        (T::Payment, 40),
        (T::Peel, 25),
        (T::Consolidation, 6),
        (T::ServiceSpend, 3),
        (T::Batch, 4),
        (T::Whirlpool, 2),
        (T::WabiSabi, 1),
        (T::Chip, 2),
        (T::Generic, 4),
        (T::Tx0, 3),
        (T::Close, 3),
        (T::Inconsistent, 1),
    ];
    if let Some(f) = focus {
        for x in &mut v {
            if x.0 == f {
                x.1 += 60;
            }
        }
    }
    v
}

/// A world grown forward from a seed transaction.
fn forward_world(w: &mut World, focus: Option<T>, seed_t: T) -> String {
    let h0 = w.rng.range(1_000, 40_000);
    let n_in = w.rng.range(1, 3);
    let mut ins = Vec::new();
    for _ in 0..n_in {
        let v = value(&mut w.rng);
        let c = w.fresh(v, h0 - 5);
        ins.push(c);
    }
    let unconfirmed_seed = w.rng.chance(6);
    let (seed, outs) = w.spend(seed_t, ins, if unconfirmed_seed { None } else { Some(h0) });
    let templates = fwd_templates(focus);
    let mut frontier: Vec<(Coin, u32)> = outs
        .into_iter()
        .filter(|c| c.script != ScriptType::OpReturn)
        .map(|c| (c, 0))
        .collect();
    let steps = w.rng.range(2, 18);
    let max_depth = w.rng.range(2, 9) as u32;
    let mut next: Option<usize> = None;
    for _ in 0..steps {
        if frontier.is_empty() {
            break;
        }
        let i = next
            .take()
            .unwrap_or_else(|| w.rng.below(frontier.len() as u64) as usize)
            .min(frontier.len() - 1);
        let (coin, depth) = frontier.remove(i);
        if depth >= max_depth || w.rng.chance(12) {
            continue;
        }
        let t = w.rng.weighted(&templates);
        let mut main = vec![coin];
        if w.rng.chance(15) && !frontier.is_empty() && t != T::Close {
            let j = w.rng.below(frontier.len() as u64) as usize;
            main.push(frontier.remove(j).0);
        }
        if t == T::Payment && w.rng.chance(20) {
            let v = w.rng.range(10_000, 3_000_000);
            let h = main[0].height.unwrap_or(h0);
            main.push(w.fresh(v, h));
        }
        let confirmed = main.iter().all(|c| c.height.is_some());
        let base = main.iter().filter_map(|c| c.height).max().unwrap_or(h0);
        let height = if !confirmed || w.rng.chance(7) {
            None
        } else {
            Some(base + w.rng.range(0, 40))
        };
        let (_, outs) = w.spend(t, main, height);
        let before = frontier.len();
        for o in outs {
            if o.script != ScriptType::OpReturn && o.value > 0 {
                frontier.push((o, depth + 1));
            }
        }
        // Follow a peel chain's change most of the time.
        if t == T::Peel && w.rng.chance(75) && frontier.len() > before {
            let new = &frontier[before..];
            let k = new
                .iter()
                .enumerate()
                .max_by_key(|(_, c)| c.0.value)
                .map(|(k, _)| k)
                .unwrap();
            next = Some(before + k);
        }
    }
    seed
}

fn bwd_templates(focus: Option<T>) -> Vec<(T, u64)> {
    let mut v = vec![
        (T::Payment, 40),
        (T::Peel, 25),
        (T::Consolidation, 6),
        (T::ServiceSpend, 3),
        (T::Batch, 6),
        (T::Whirlpool, 2),
        (T::WabiSabi, 1),
        (T::Chip, 2),
        (T::Generic, 5),
        (T::Tx0, 3),
        (T::Close, 3),
        (T::Inconsistent, 1),
    ];
    if let Some(f) = focus {
        for x in &mut v {
            if x.0 == f {
                x.1 += 60;
            }
        }
    }
    v
}

/// A coin made at or before `h`, with up to `depth` traced transactions behind it.
fn backward_coin(w: &mut World, depth: u32, h: u64, value: u64, templates: &[(T, u64)]) -> Coin {
    if depth == 0 || w.rng.chance(20) {
        let k = if w.rng.chance(50) {
            Src::Coinbase
        } else {
            w.src_kind()
        };
        return w.source(value, h, k);
    }
    if w.rng.chance(12)
        && let Some(i) = w
            .spare
            .iter()
            .position(|c| c.height.is_some_and(|x| x < h) && c.value > 0)
    {
        return w.spare.remove(i);
    }
    let t = w.rng.weighted(templates);
    let n_main = match t {
        T::Close => 1,
        T::Peel | T::Payment => w.rng.range(1, 2),
        _ => w.rng.range(1, 2),
    };
    let hh = h.saturating_sub(w.rng.range(1, 30)).max(50);
    let mut main = Vec::new();
    for _ in 0..n_main {
        let v = value + w.rng.range(10_000, value.max(20_000));
        main.push(backward_coin(w, depth - 1, hh - 1, v, templates));
    }
    let (_, outs) = w.spend(t, main, Some(hh));
    let mut outs: Vec<Coin> = outs
        .into_iter()
        .filter(|c| c.script != ScriptType::OpReturn && c.value > 0)
        .collect();
    if outs.is_empty() {
        return w.source(value, h, Src::Coinbase);
    }
    let i = match t {
        // The change of a peel step most of the time (a chain backward).
        T::Peel if w.rng.chance(70) => {
            let m = outs.iter().map(|c| c.value).max().unwrap();
            outs.iter().position(|c| c.value == m).unwrap()
        }
        _ => w.rng.below(outs.len() as u64) as usize,
    };
    let c = outs.remove(i);
    w.spare.extend(outs);
    c
}

/// A world grown backward from a seed transaction.
fn backward_world(w: &mut World, focus: Option<T>, seed_t: T) -> String {
    let templates = bwd_templates(focus);
    let h0 = w.rng.range(15_000, 60_000);
    let depth = w.rng.range(1, 5) as u32;
    let n_in = match seed_t {
        T::Close => 1,
        _ => w.rng.range(1, 3),
    };
    let mut ins = Vec::new();
    for _ in 0..n_in {
        let v = value(&mut w.rng);
        ins.push(backward_coin(w, depth, h0 - 1, v, &templates));
    }
    let unconfirmed = w.rng.chance(4);
    let (seed, _) = w.spend(seed_t, ins, if unconfirmed { None } else { Some(h0) });
    seed
}

/// A peel chain of `n` steps from a fresh coin; returns the transactions in order.
fn peel_chain(w: &mut World, n: usize) -> Vec<String> {
    let h0 = w.rng.range(1_000, 30_000);
    let v = w.rng.range(5_000_000, 900_000_000);
    let mut coin = w.fresh(v, h0);
    let mut ids = Vec::new();
    let mut h = h0;
    for _ in 0..n {
        h += w.rng.range(1, 6);
        let (id, outs) = w.peel(vec![coin.clone()], Some(h));
        w.used.push("peel");
        ids.push(id);
        let spend: Vec<Coin> = outs
            .into_iter()
            .filter(|c| c.script != ScriptType::OpReturn)
            .collect();
        let big = spend.iter().max_by_key(|c| c.value).unwrap().clone();
        // Spend the payment sometimes, so it is not always at rest.
        for c in &spend {
            if c.vout != big.vout && w.rng.chance(30) {
                let (_, _) = w.payment(vec![c.clone()], Some(h + 1));
            }
        }
        coin = big;
    }
    ids
}

/// The kinds of case, in turn: 20 of random worlds and scenarios, then the boundary modes.
const KINDS: usize = 20 + boundaries::MODES;

pub fn case(i: usize, base: u64) -> Case {
    let mut w = World::new(base.wrapping_mul(0x1000_0000_01b3).wrapping_add(i as u64));
    let kind = i % KINDS;
    let focus_f = [
        None,
        Some(T::Peel),
        Some(T::Consolidation),
        Some(T::ServiceSpend),
        Some(T::Batch),
        Some(T::Generic),
        Some(T::Whirlpool),
        Some(T::Chip),
        Some(T::Tx0),
        Some(T::Close),
        Some(T::WabiSabi),
    ];
    match kind {
        // Forward from one output, a payment or a whole transaction.
        0..=4 => {
            let focus = w.rng.pick(&focus_f);
            let seed_t = w.rng.weighted(&[
                (T::Payment, 60),
                (T::Peel, 15),
                (T::Batch, 5),
                (T::Consolidation, 5),
                (T::Generic, 5),
                (T::Tx0, 3),
                (T::Close, 4),
                (T::Whirlpool, 3),
            ]);
            let seed = forward_world(&mut w, focus, seed_t);
            let tx = w.txs[&seed].clone();
            let config = settings(&mut w, Direction::Forward);
            let outs: Vec<&TxOutput> = tx
                .outputs
                .iter()
                .filter(|o| o.script_type != ScriptType::OpReturn)
                .collect();
            let s = match kind {
                0 | 1 => {
                    let o = w.rng.pick(&outs);
                    Seed::Output {
                        txid: seed.clone(),
                        vout: o.index,
                    }
                }
                2 => match outs.iter().find_map(|o| o.address.clone()) {
                    Some(a) => Seed::Payment {
                        txid: seed.clone(),
                        address: a,
                    },
                    None => Seed::Tx { txid: seed.clone() },
                },
                _ => Seed::Tx { txid: seed.clone() },
            };
            let name = format!("forward-{}-{}", kind, w.used.join(","));
            into_case(&mut w, name, s, config)
        }
        // Backward from a whole transaction, an output or a payment.
        5..=9 => {
            let focus = w.rng.pick(&focus_f);
            let seed_t = w.rng.weighted(&[
                (T::Payment, 55),
                (T::Peel, 15),
                (T::Batch, 8),
                (T::Consolidation, 8),
                (T::ServiceSpend, 3),
                (T::Generic, 5),
                (T::Tx0, 2),
                (T::Close, 2),
                (T::Whirlpool, 2),
            ]);
            let seed = backward_world(&mut w, focus, seed_t);
            let tx = w.txs[&seed].clone();
            let config = settings(&mut w, Direction::Backward);
            let outs: Vec<&TxOutput> = tx
                .outputs
                .iter()
                .filter(|o| o.script_type != ScriptType::OpReturn && o.value > 0)
                .collect();
            let s = if kind <= 6 || outs.is_empty() {
                Seed::Tx { txid: seed.clone() }
            } else if kind == 7 {
                match outs.iter().find_map(|o| o.address.clone()) {
                    Some(a) => Seed::Payment {
                        txid: seed.clone(),
                        address: a,
                    },
                    None => Seed::Tx { txid: seed.clone() },
                }
            } else {
                let o = w.rng.pick(&outs);
                Seed::Output {
                    txid: seed.clone(),
                    vout: o.index,
                }
            };
            let name = format!("backward-{}-{}", kind, w.used.join(","));
            into_case(&mut w, name, s, config)
        }
        // Peel chains, forward and back, with small allowances and budgets.
        10 | 11 => {
            let n = w.rng.range(3, 14) as usize;
            let ids = peel_chain(&mut w, n);
            let mut config = settings(
                &mut w,
                if kind == 10 {
                    Direction::Forward
                } else {
                    Direction::Backward
                },
            );
            config.max_chain_steps = Some(w.rng.range(0, n as u64) as u32);
            config.max_txs = w.rng.range(1, 6) as u32;
            config.max_hops = w.rng.range(1, 4) as u32;
            let s = if kind == 10 {
                let first = &w.txs[&ids[0]];
                let o = first
                    .outputs
                    .iter()
                    .filter(|o| o.script_type != ScriptType::OpReturn)
                    .max_by_key(|o| o.value)
                    .unwrap();
                if w.rng.chance(50) {
                    Seed::Output {
                        txid: ids[0].clone(),
                        vout: o.index,
                    }
                } else {
                    Seed::Tx {
                        txid: ids[0].clone(),
                    }
                }
            } else {
                let last = &w.txs[&ids[n - 1]];
                let o = last
                    .outputs
                    .iter()
                    .filter(|o| o.script_type != ScriptType::OpReturn)
                    .max_by_key(|o| o.value)
                    .unwrap();
                if w.rng.chance(70) {
                    Seed::Output {
                        txid: ids[n - 1].clone(),
                        vout: o.index,
                    }
                } else {
                    Seed::Tx {
                        txid: ids[n - 1].clone(),
                    }
                }
            };
            let name = format!(
                "peel-chain-{}",
                if kind == 10 { "forward" } else { "backward" }
            );
            into_case(&mut w, name, s, config)
        }
        // A large batch at the seed: past the address-check budget.
        12 => {
            let h0 = w.rng.range(1_000, 30_000);
            let v = w.rng.range(50_000_000, 900_000_000);
            let c = w.fresh(v, h0 - 1);
            let (seed, outs) = if w.rng.chance(40) {
                let n = w.rng.range(205, 260) as usize;
                let total = c.value - 10_000;
                let each = total / n as u64;
                let specs: Vec<OutSpec> = (0..n)
                    .map(|_| {
                        let a = w.addr();
                        out(&a, each)
                    })
                    .collect();
                w.make(&[c], specs, Some(h0), |_| {})
            } else {
                w.batch(vec![c], Some(h0), h0)
            };
            w.used.push("batch");
            for o in outs.iter().take(40) {
                if w.rng.chance(40) {
                    let t = w.rng.pick(&[T::Payment, T::Peel, T::Payment]);
                    let dh = w.rng.range(1, 20);
                    w.spend(t, vec![o.clone()], Some(h0 + dh));
                }
            }
            let mut config = settings(&mut w, Direction::Forward);
            config.check_addresses = true;
            config.max_txs = w.rng.pick(&[1u32, 1, 2, 5, 12, 20]);
            let name = "batch-at-the-seed".to_string();
            let wide = w.rng.chance(30);
            let mut case = into_case(&mut w, name, Seed::Tx { txid: seed }, config);
            if wide && case.config.seed_share.is_none() {
                // Every output under the minimum: more than 200 small branches.
                let amount = amount_of(&case).unwrap_or(0);
                case.config.min_amount = Some((amount / 50).max(1));
            }
            case
        }
        // Backward through a mining pool's payout.
        13 => {
            let h0 = w.rng.range(5_000, 40_000);
            let n_in = w
                .rng
                .weighted(&[(1u64, 15), (2, 15), (4, 20), (7, 25), (12, 25)]);
            let mut ins = Vec::new();
            for k in 0..n_in {
                let v = if n_in >= 7 {
                    w.rng.range(400_000_000, 420_000_000)
                } else {
                    w.rng.range(100_000_000, 700_000_000)
                };
                let src = if k == 0 || w.rng.chance(85) {
                    Src::Coinbase
                } else {
                    w.rng.pick(&[Src::Funded, Src::Missing, Src::Coinbase])
                };
                let back = w.rng.range(2, 200);
                ins.push(w.source(v, h0 - back, src));
            }
            if w.rng.chance(if n_in == 1 { 70 } else { 20 }) {
                // Two inputs from one coinbase.
                let c = ins[0].clone();
                if let Some(t) = w.txs.get_mut(&c.txid) {
                    let a = t.outputs[0].address.clone();
                    t.outputs.push(TxOutput {
                        index: 1,
                        address: a.clone(),
                        value: 5_000_000,
                        script_type: ScriptType::P2wpkh,
                        script_pubkey: String::new(),
                    });
                    ins.push(Coin {
                        txid: c.txid.clone(),
                        vout: 1,
                        address: a,
                        value: 5_000_000,
                        script: ScriptType::P2wpkh,
                        height: c.height,
                    });
                }
            }
            if w.rng.chance(25) {
                // A large input that is not newly mined.
                let v = w.rng.range(800_000_000, 3_000_000_000);
                ins.push(w.source(v, h0 - 3, Src::Funded));
            }
            let (payout, outs) = w.batch(ins, Some(h0), h0);
            w.used.push("payout");
            let o = w.rng.pick(&outs);
            let (seed, _) = w.payment(vec![o.clone()], Some(h0 + 3));
            let mut config = settings(&mut w, Direction::Backward);
            config.max_hops = config.max_hops.max(1);
            let s = if w.rng.chance(50) {
                Seed::Tx { txid: seed }
            } else {
                Seed::Tx { txid: payout }
            };
            into_case(&mut w, "mining-payout".into(), s, config)
        }
        // Into and out of a consolidation, at the start and away from it.
        14 => {
            let h0 = w.rng.range(20_000, 60_000);
            let dir = if w.rng.chance(50) {
                Direction::Forward
            } else {
                Direction::Backward
            };
            let v = w.rng.range(100_000, 50_000_000);
            let c = w.fresh(v, h0 - 3);
            let two = dir == Direction::Forward && w.rng.chance(30);
            let (pre, main, ins) = if two {
                // Two traced coins into one consolidation whose samples may not be readable:
                // its verdict is worked out for each coin (§2 forward step 10).
                let (p1, p2) = (w.addr(), w.addr());
                let small = w.rng.range(1, v / 3);
                let (pre, po) = w.make(
                    &[c],
                    vec![out(&p1, v - small - 5_000), out(&p2, small)],
                    Some(h0 - 1),
                    |_| {},
                );
                (pre, po[0].clone(), po)
            } else {
                let (pre, pouts) = w.payment(vec![c], Some(h0 - 1));
                let main = pouts
                    .into_iter()
                    .filter(|c| c.script != ScriptType::OpReturn && c.value > 0)
                    .max_by_key(|c| c.value)
                    .unwrap();
                (pre, main.clone(), vec![main])
            };
            let t = if w.rng.chance(75) {
                T::Consolidation
            } else {
                T::ServiceSpend
            };
            let (cons, couts) = w.spend(t, ins, Some(h0));
            if two && w.rng.chance(60) {
                let others: Vec<String> = w.txs[&cons]
                    .inputs
                    .iter()
                    .filter_map(|i| i.prev_txid.clone())
                    .filter(|id| *id != pre)
                    .collect();
                w.missing.extend(others);
            }
            for o in &couts {
                if w.rng.chance(50) {
                    w.payment(vec![o.clone()], Some(h0 + 2));
                }
            }
            let mut config = settings(&mut w, dir);
            config.max_hops = config.max_hops.max(1);
            let s = match (dir, w.rng.below(3)) {
                (Direction::Forward, _) if two => Seed::Tx { txid: pre },
                (Direction::Forward, 0) => Seed::Output {
                    txid: main.txid.clone(),
                    vout: main.vout,
                },
                (Direction::Forward, 1) => Seed::Tx { txid: pre },
                (Direction::Forward, _) => Seed::Tx {
                    txid: main.txid.clone(),
                },
                (_, 0) => Seed::Tx { txid: cons },
                (_, _) => {
                    let o = w.rng.pick(&couts);
                    let (s, _) = w.payment(vec![o], Some(h0 + 5));
                    Seed::Tx { txid: s }
                }
            };
            into_case(&mut w, format!("consolidation-{:?}", dir), s, config)
        }
        // Routes: a coin first reached by a long route, then by a short one; a small payment
        // to an address an earlier check found busy.
        16 if w.rng.chance(35) => {
            // Backward: the long route to X (through A and Y) is followed first, as it carries
            // more; X is held at the hop limit, then reached again through B by a shorter one.
            let h0 = w.rng.range(1_000, 40_000);
            let big = w.rng.range(20_000_000, 400_000_000);
            let small = w.rng.range(2_000_000, big / 10);
            let c = w.fresh(big + small + 1_000_000, h0 - 1);
            let (ya, ba) = (w.addr(), w.addr());
            let (_, x) = w.make(&[c], vec![out(&ya, big), out(&ba, small)], Some(h0), |_| {});
            let (aa, ta) = (w.addr(), w.addr());
            let (_, y) = w.make(
                &[x[0].clone()],
                vec![out(&aa, big - 2_000)],
                Some(h0 + 1),
                |_| {},
            );
            let (_, a) = w.make(
                &[y[0].clone()],
                vec![out(&ta, big - 4_000)],
                Some(h0 + 2),
                |_| {},
            );
            let (_, bt) = w.make(
                &[x[1].clone()],
                vec![out(&ta, small - 2_000)],
                Some(h0 + 2),
                |_| {},
            );
            let unconfirmed = w.rng.chance(30);
            let dest = w.addr();
            let (seed, _) = w.make(
                &[a[0].clone(), bt[0].clone()],
                vec![out(&dest, big + small - 10_000)],
                if unconfirmed { None } else { Some(h0 + 3) },
                |_| {},
            );
            let mut config = settings(&mut w, Direction::Backward);
            config.max_hops = 3;
            config.max_txs = 100;
            config.min_amount = Some(w.rng.range(1, 1_000_000));
            config.as_of_height = None;
            into_case(
                &mut w,
                "routes-back".into(),
                Seed::Tx { txid: seed },
                config,
            )
        }
        16 => {
            let h0 = w.rng.range(1_000, 40_000);
            let big = w.rng.range(20_000_000, 400_000_000);
            let small = w.rng.range(2_000_000, big / 10);
            let v1 = big + w.rng.range(1, big);
            let v2 = small / 2 + 1;
            let tiny = w.rng.range(1, 30_000);
            let c = w.fresh(big + small + v1 + v2 + tiny + 2_000_000, h0 - 1);
            let busy = w.addr();
            let a = w.addr();
            let b = w.addr();
            let outs = vec![
                out(&a, big),
                out(&b, small),
                out(&busy, v1),
                out(&busy, v2),
                out(&busy, tiny),
            ];
            let (seed, souts) = w.make(&[c], outs, Some(h0), |_| {});
            if w.rng.chance(30) {
                w.fail.push(busy);
            } else {
                let counts = w.rng.pick(&[(5_000u64, 600u64), (20_000, 2_000)]);
                w.busy.push((busy, counts));
            }
            let (_, t1) = w.payment(vec![souts[0].clone()], Some(h0 + 1));
            let c1 = t1
                .into_iter()
                .filter(|c| c.script != ScriptType::OpReturn)
                .max_by_key(|c| c.value)
                .unwrap();
            let (_, t2) = w.payment(vec![c1], Some(h0 + 2));
            let c2 = t2
                .into_iter()
                .filter(|c| c.script != ScriptType::OpReturn)
                .max_by_key(|c| c.value)
                .unwrap();
            let (_, x) = w.payment(vec![c2, souts[1].clone()], Some(h0 + 3));
            for y in x
                .into_iter()
                .filter(|c| c.script != ScriptType::OpReturn && c.value > 0)
            {
                if w.rng.chance(70) {
                    let t = w.rng.pick(&[T::Payment, T::Peel]);
                    let (_, z) = w.spend(t, vec![y], Some(h0 + 4));
                    if w.rng.chance(50)
                        && let Some(z0) = z
                            .into_iter()
                            .find(|c| c.script != ScriptType::OpReturn && c.value > 0)
                    {
                        w.payment(vec![z0], Some(h0 + 5));
                    }
                }
            }
            let mut config = settings(&mut w, Direction::Forward);
            config.max_hops = w.rng.range(2, 5) as u32;
            config.max_txs = w.rng.pick(&[2u32, 2, 3, 6, 100]);
            config.check_addresses = true;
            let s = if w.rng.chance(70) {
                Seed::Tx { txid: seed }
            } else {
                Seed::Payment {
                    txid: seed,
                    address: a,
                }
            };
            into_case(&mut w, "routes".into(), s, config)
        }
        // Into a Tx0 (forward) or out of one (backward).
        17 => {
            let h0 = w
                .rng
                .weighted(&[(w.rng.0 % 20_000 + 1_000, 75), (30_000, 25)]);
            let v = w.rng.range(2_000_000, 300_000_000);
            let c = w.fresh(v, h0 - 2);
            let (pre, pouts) = w.payment(vec![c], Some(h0 - 1));
            let main = pouts
                .into_iter()
                .filter(|c| c.script != ScriptType::OpReturn && c.value > 0)
                .max_by_key(|c| c.value)
                .unwrap();
            let (tx0, touts) = w.tx0(vec![main.clone()], Some(h0), h0);
            w.used.push("tx0");
            let mut spendable: Vec<Coin> = touts
                .into_iter()
                .filter(|c| c.script != ScriptType::OpReturn && c.value > 0)
                .collect();
            let premix = spendable.iter().map(|c| c.value).max().unwrap_or(0);
            let mut last = tx0.clone();
            for o in spendable.drain(..) {
                if w.rng.chance(40) {
                    let t = if o.value == premix && w.rng.chance(50) {
                        T::Whirlpool
                    } else {
                        T::Payment
                    };
                    last = w.spend(t, vec![o], Some(h0 + 2)).0;
                }
            }
            let dir = if w.rng.chance(70) {
                Direction::Forward
            } else {
                Direction::Backward
            };
            let config = settings(&mut w, dir);
            let s = match dir {
                Direction::Forward if w.rng.chance(50) => Seed::Output {
                    txid: main.txid.clone(),
                    vout: main.vout,
                },
                Direction::Forward => Seed::Tx { txid: pre },
                Direction::Backward => Seed::Tx { txid: last },
            };
            into_case(&mut w, "tx0".into(), s, config)
        }
        // A JoinMarket-style round with change, forward from a participant, back from its change.
        18 => {
            let h0 = w.rng.range(1_000, 40_000);
            let v = w.rng.range(500_000, 200_000_000);
            let c = w.fresh(v, h0 - 2);
            let two_parts = w.rng.chance(30);
            let (pre, main) = if two_parts {
                // Two coins of the seed transaction spent together: the coin entering the
                // CoinJoin gets its parts one after the other (the larger first).
                let (p1, p2) = (w.addr(), w.addr());
                let small = w.rng.range(1, v / 3);
                let (s, so) = w.make(
                    &[c],
                    vec![out(&p1, v - small - 5_000), out(&p2, small)],
                    Some(h0 - 2),
                    |_| {},
                );
                let m = w.addr();
                let (_, mo) = w.make(&so, vec![out(&m, v - 10_000)], Some(h0 - 1), |_| {});
                (s, mo[0].clone())
            } else {
                let (pre, pouts) = w.payment(vec![c], Some(h0 - 1));
                let main = pouts
                    .into_iter()
                    .filter(|c| c.script != ScriptType::OpReturn && c.value > 0)
                    .max_by_key(|c| c.value)
                    .unwrap();
                (pre, main)
            };
            let (cj, couts) = w.generic(vec![main.clone()], Some(h0), h0);
            w.used.push("generic");
            let mut next = cj.clone();
            for o in couts.iter().filter(|c| c.value > 0) {
                if w.rng.chance(45) {
                    next = w.payment(vec![o.clone()], Some(h0 + 1)).0;
                }
            }
            let dir = if w.rng.chance(55) {
                Direction::Forward
            } else {
                Direction::Backward
            };
            let config = settings(&mut w, dir);
            let tiny = dir == Direction::Forward && w.rng.chance(25);
            let s = match dir {
                Direction::Forward if two_parts => Seed::Tx { txid: pre },
                Direction::Forward if tiny || w.rng.chance(50) => Seed::Output {
                    txid: main.txid.clone(),
                    vout: main.vout,
                },
                Direction::Forward => Seed::Tx { txid: pre },
                Direction::Backward => Seed::Tx { txid: next },
            };
            let mut case = into_case(&mut w, "coinjoin-change".into(), s, config);
            if tiny {
                // A share so small the change's part is 0 sats (§2 flows: still recorded).
                case.config.seed_share = Some(w.rng.range(1, 9));
                case.config.min_amount = Some(1);
                case.config.max_hops = case.config.max_hops.max(2);
            }
            case
        }
        // A continuation whose remainder goes to a first seed output worth less than it.
        19 => {
            let h0 = w.rng.range(1_000, 40_000);
            let n = w.rng.range(3, 7) as usize;
            let large = w.rng.range(1_000_000, 50_000_000);
            let c = w.fresh(large + 100_000, h0 - 1);
            let payee = w.addr();
            let mut outs: Vec<OutSpec> = (0..n).map(|_| out(&payee, w.rng.range(1, 3))).collect();
            outs.push(out(&payee, large));
            let (seed, souts) = w.make(&[c], outs, Some(h0), |_| {});
            let amount: u64 = souts.iter().map(|c| c.value).sum();
            // The tiny first output, spent alone.
            let first = souts[0].clone();
            let x = w.addr();
            let (_, xo) = w.make(
                std::slice::from_ref(&first),
                vec![out(&x, first.value)],
                Some(h0 + 1),
                |_| {},
            );
            if w.rng.chance(50) {
                w.payment(vec![xo[0].clone()], Some(h0 + 2));
            }
            let mut config = settings(&mut w, Direction::Forward);
            config.max_hops = w.rng.range(1, 4) as u32;
            let s = if w.rng.chance(50) {
                Seed::Tx { txid: seed }
            } else {
                Seed::Payment {
                    txid: seed,
                    address: payee,
                }
            };
            let mut case = into_case(&mut w, "share-remainder".into(), s, config);
            case.config.seed_share = Some(amount - w.rng.range(1, 3));
            case.config.min_amount = Some(1);
            case.config.mixed_in = None;
            case
        }
        // A rule's boundary where it decides (`boundaries.rs`).
        k if k >= 20 => boundaries::case(k - 20, i / KINDS, &mut w),
        // Odd data: spends missing, short, or spent without the spending transaction.
        _ => {
            let fwd = w.rng.chance(60);
            let seed = if fwd {
                forward_world(&mut w, None, T::Payment)
            } else {
                backward_world(&mut w, None, T::Payment)
            };
            let config = settings(
                &mut w,
                if fwd {
                    Direction::Forward
                } else {
                    Direction::Backward
                },
            );
            let s = if fwd {
                let tx = &w.txs[&seed];
                let o = tx
                    .outputs
                    .iter()
                    .find(|o| o.script_type != ScriptType::OpReturn)
                    .unwrap();
                Seed::Output {
                    txid: seed.clone(),
                    vout: o.index,
                }
            } else {
                Seed::Tx { txid: seed.clone() }
            };
            let mut case = into_case(&mut w, "odd-data".into(), s, config);
            let mut rec = case
                .replay
                .take()
                .unwrap_or_else(|| recording(&case.txs, &case.summaries, &case.failing));
            if fwd {
                // The seed coin's own spend record, sometimes.
                let vout = match &case.seed {
                    Seed::Output { vout, .. } => *vout as usize,
                    _ => 0,
                };
                let spent_at = rec
                    .outspends
                    .get(&seed)
                    .and_then(|s| s.get(vout))
                    .and_then(|x| x.block.as_ref().map(|b| b.height));
                match w.rng.below(6) {
                    0 => {
                        rec.outspends.remove(&seed);
                    }
                    1 => {
                        if let Some(s) = rec.outspends.get_mut(&seed) {
                            s.truncate(vout);
                        }
                    }
                    2 | 3 => {
                        if let Some(x) = rec.outspends.get_mut(&seed).and_then(|s| s.get_mut(vout))
                            && x.spent
                        {
                            x.spending_txid = None;
                            // As of a block before the spend, or at or after it.
                            if let Some(h) = spent_at {
                                case.config.as_of_height =
                                    Some(if w.rng.chance(50) { h - 1 } else { h });
                                let seed_h =
                                    rec.txs[&seed].block.as_ref().map(|b| b.height).unwrap_or(0);
                                if h - 1 < seed_h {
                                    case.config.as_of_height = Some(h);
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }
            let ids: Vec<String> = rec.txs.keys().filter(|id| **id != seed).cloned().collect();
            for id in ids {
                match w.rng.below(14) {
                    0 => {
                        rec.txs.remove(&id);
                    }
                    1 => {
                        rec.outspends.remove(&id);
                    }
                    2 => {
                        if let Some(s) = rec.outspends.get_mut(&id) {
                            s.pop();
                        }
                    }
                    3 => {
                        if let Some(s) = rec.outspends.get_mut(&id)
                            && let Some(x) = s.iter_mut().find(|x| x.spent)
                        {
                            x.spending_txid = None;
                        }
                    }
                    _ => {}
                }
            }
            case.replay = Some(rec);
            case
        }
    }
}

/// DISAGREEMENTS.md D1 (RESOLVED), smallest case: S pays one output; C spends it alone with a
/// 2-of-2 witness script whose second key is `key_hex` hex characters, and has one output,
/// unspent. Forward from S:0, every check off.
pub fn d1_case(key_hex: usize) -> Case {
    let mut w = World::new(1);
    let src = w.source(10_000_000, 99, Src::Funded);
    let (a, b) = (w.addr(), w.addr());
    let (s, so) = w.make(&[src], vec![out(&a, 9_990_000)], Some(100), |_| {});
    let k1 = format!("02{}", "11".repeat(32));
    let k2 = format!("03{}", "22".repeat(32))[..key_hex].to_string();
    let ws = format!("{MULTISIG} {k1} OP_PUSHBYTES_33 {k2} OP_PUSHNUM_2 OP_CHECKMULTISIG");
    w.make(
        &[so[0].clone()],
        vec![out(&b, 9_980_000)],
        Some(101),
        move |t| {
            t.inputs[0].witness_script = Some(ws);
            t.inputs[0].script_type = Some(ScriptType::P2wsh);
        },
    );
    let config = TraceConfig {
        direction: Direction::Forward,
        max_hops: 3,
        max_txs: 10,
        min_amount: None,
        check_addresses: false,
        stop_confidence: Confidence::Medium,
        seed_share: None,
        mixed_in: None,
        continued_from: None,
        as_of_height: None,
        max_chain_steps: None,
    };
    Case {
        name: format!("d1-key-{key_hex}-hex"),
        seed: Seed::Output { txid: s, vout: 0 },
        config,
        txs: std::mem::take(&mut w.txs),
        summaries: HashMap::new(),
        failing: Vec::new(),
        replay: None,
    }
}

/// The cases of a run: `n` from `base`.
pub fn cases(n: usize, base: u64) -> impl Iterator<Item = Case> {
    (0..n).map(move |i| case(i, base))
}
