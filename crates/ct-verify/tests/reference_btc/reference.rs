//! The reference Bitcoin trace (ADR-0035 A.8), written from `docs/TRACING.md` §2 "Exact
//! rules for a Bitcoin trace", §3, §5 and §6 alone. Input: the seed, the settings and the data
//! (a recording, or a synthetic graph); output: the report the trace must give.
//!
//! It calls no engine function: only the seed, settings and report types are shared, so the
//! comparison with the engine's report is a check of the engine against the document.

use std::collections::{BTreeMap, HashMap, HashSet};

use ct_core::{Address, AddressSummary, Claim, Confidence, EntityCategory, OutputSpend, UtxoTx};
use ct_trace::{
    Direction, Flow, FlowRole, Lead, LeadKind, Seed, SeedOutput, SmallBranch, StopReason,
    TraceConfig, TraceReport, TraceStats,
};

use super::rules::{self, Kind, Muts, Shape};

/// A boundary's coverage key and the mutation that turns it around.
type Alt = (&'static str, fn(&mut Muts));

/// What the trace reads. Each answer is the data, or the data source's error message as the
/// trace would give it.
pub trait Data {
    fn name(&self) -> String;
    fn tx(&self, txid: &str) -> Result<UtxoTx, String>;
    fn outspends(&self, txid: &str) -> Result<Vec<OutputSpend>, String>;
    fn summary(&self, address: &Address) -> Result<AddressSummary, String>;
}

/// How often each rule was reached (the synthetic corpus asserts every one is).
pub type Coverage = BTreeMap<&'static str, u32>;

/// Why a trace is refused: the rule of §2 that refuses it. TRACING.md gives no refusal texts,
/// so only the rule is compared, and when several refuse the same trace it does not say which
/// is reported: every rule that applies is listed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// The seed transaction could not be read (the data source's error).
    SeedUnreadable,
    /// "As of a block, the seed transaction must be confirmed at or below it."
    AsOf,
    /// The chosen output does not exist, or no output pays the address.
    NoSeedOutput,
    /// "A continuation follows `seed_share` sats (0, or more than the amount, is refused)".
    Share,
    /// "A minimum larger than the traced amount ... is refused".
    Minimum,
}

#[derive(Debug, Clone)]
pub struct Refused {
    pub kinds: Vec<Refusal>,
    pub text: String,
}

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} {:?}", self.text, self.kinds)
    }
}

/// A flow note the comparison checks is there (§2 "Flows": an ordinary transaction's edges
/// carry "the channel close, else the verdict's note, else its shape"); the text is not given.
pub const NOTE: &str = "\u{1}a note";
/// A flow whose note TRACING.md does not describe: not compared.
pub const NOTE_ANY: &str = "\u{1}not compared";
/// After a txid in a lead's evidence: a naming TRACING.md counts (§2 "Two passes at the end":
/// an unconfirmed coin's own transaction, the first not confirmed, is named "once"). The
/// reference writes the txid so marked once per naming; the comparison counts how often the
/// engine's evidence text holds the txid.
pub const COUNTED: &str = " \u{1}counted";

/// `MAX_CHAIN_TXS` (§3.4).
const MAX_CHAIN_TXS: u32 = 250;
/// `SMALL_BRANCHES_LISTED` (§2 "Small branches").
const SMALL_LISTED: usize = 200;
/// §2 "Past 200 parts cut by the budget".
const BUDGET_PARTS_LISTED: u32 = 200;
/// §3.3a dormancy.
const DORMANT_AFTER_DAYS: u64 = 90;

/// §2 "How tracing proceeds": the default minimum.
pub fn default_min(traced: u64, m: &Muts) -> u64 {
    let min = if traced < 100_000 {
        (traced / 100).max(1)
    } else {
        (traced / 1_000).max(1_000)
    };
    min + u64::from(m.default_min_up)
}

#[derive(Debug, Clone, PartialEq)]
struct Route {
    path: Vec<String>,
    counted: u32,
}

impl Route {
    fn hops(&self) -> usize {
        self.path.len() - 1
    }

    fn then(&self, txid: &str, counted: u32) -> Route {
        let mut path = self.path.clone();
        path.push(txid.to_string());
        Route { path, counted }
    }
}

/// A forward queue entry: one coin.
#[derive(Debug, Clone)]
struct Coin {
    txid: String,
    vout: u32,
    amount: u64,
    route: Route,
    mixed: Option<String>,
    peel: bool,
}

impl Coin {
    fn key(&self) -> String {
        format!("{}:{}", self.txid, self.vout)
    }
}

#[derive(Debug, Clone)]
struct Out {
    /// `None`: the whole transaction (a whole-transaction seed traced back).
    vout: Option<u32>,
    address: Option<Address>,
    amount: u64,
}

/// A backward queue entry: a transaction with its traced outputs.
#[derive(Debug, Clone)]
struct Branch {
    txid: String,
    outs: Vec<Out>,
    route: Route,
    mixed: Option<String>,
    peel: bool,
}

#[derive(Debug, Clone)]
enum Check {
    Busy(Confidence),
    Plain,
    Failed(String),
}

enum Fail {
    Budget,
    Error(String),
}

/// One part of a lead before merging.
struct Part {
    kind: LeadKind,
    title: String,
    category: Option<EntityCategory>,
    address: Option<Address>,
    via: Option<Address>,
    txid: String,
    vout: Option<u32>,
    mixed: Option<String>,
    amount: u64,
    time: Option<u64>,
    path: Vec<String>,
    claim: Claim,
}

/// The place a lead stands for when it ends at a coin (forward) or an input / traced output
/// (backward): everything but kind, title, category and claim.
#[derive(Clone)]
struct At {
    address: Option<Address>,
    via: Option<Address>,
    txid: String,
    vout: Option<u32>,
    mixed: Option<String>,
    time: Option<u64>,
    path: Vec<String>,
}

fn inference(heuristic: &str, confidence: Confidence) -> Claim {
    Claim::Inference {
        heuristic: heuristic.to_string(),
        confidence,
        evidence: Vec::new(),
    }
}

struct St<'a> {
    data: &'a dyn Data,
    m: &'a Muts,
    cov: Coverage,
    dir: Direction,
    min: u64,
    /// The minimum is the default one (none given).
    default_min: bool,
    max_hops: u32,
    max_txs: u32,
    max_chain: u32,
    as_of: Option<u64>,
    stop: Confidence,
    checks_on: bool,
    seed_txid: String,
    /// Seed outputs that are exempt (a trace from one output or a payment).
    exempt_coins: HashSet<u32>,
    /// Seed outputs, for "wholly traced funds never mixed" (§6).
    seed_coins: HashSet<u32>,
    start_mixed: Option<String>,
    start_addrs: HashSet<Address>,
    fetched: HashMap<String, UtxoTx>,
    txs_examined: u32,
    chain_txs: u32,
    sampled: HashMap<String, UtxoTx>,
    spends: HashMap<String, Vec<OutputSpend>>,
    checks: HashMap<Address, Check>,
    addresses_checked: u32,
    checks_failed: u32,
    checks_skipped: u32,
    start_failed: u32,
    routes: HashMap<String, Route>,
    /// Pro-rata state per transaction (§5): T, what each part received, the loss.
    t_in: HashMap<String, u64>,
    got: HashMap<String, Vec<u64>>,
    loss: HashMap<String, i128>,
    /// A forward CoinJoin's matched change per input: T and what the change received.
    cj_in: HashMap<(String, usize), (u64, u64)>,
    /// Forward verdicts (true: a service stop).
    verdicts: HashMap<String, bool>,
    clean_through: HashSet<String>,
    passed1: HashSet<String>,
    sample_failed_at: HashSet<String>,
    failed_fetches: u32,
    fq: Vec<Coin>,
    bq: Vec<Branch>,
    fheld: Vec<Coin>,
    bheld: Vec<Branch>,
    leads: Vec<Lead>,
    lead_index: HashMap<String, usize>,
    flows: Vec<Flow>,
    flow_index: HashMap<String, usize>,
    small: Vec<SmallBranch>,
    below: u64,
    budget_parts: u32,
    peel_steps: u32,
}

/// Run the reference. `Err` when the trace is refused (or the seed cannot be read).
pub fn trace(
    seed: &Seed,
    cfg: &TraceConfig,
    data: &dyn Data,
    m: &Muts,
) -> (Result<TraceReport, Refused>, Coverage) {
    let mut st = St {
        data,
        m,
        cov: Coverage::new(),
        dir: cfg.direction,
        min: 0,
        default_min: cfg.min_amount.is_none(),
        max_hops: cfg.max_hops,
        max_txs: cfg.max_txs,
        max_chain: cfg.max_chain_steps.unwrap_or(MAX_CHAIN_TXS),
        as_of: cfg.as_of_height,
        stop: cfg.stop_confidence,
        checks_on: cfg.check_addresses,
        seed_txid: String::new(),
        exempt_coins: HashSet::new(),
        seed_coins: HashSet::new(),
        start_mixed: None,
        start_addrs: HashSet::new(),
        fetched: HashMap::new(),
        txs_examined: 0,
        chain_txs: 0,
        sampled: HashMap::new(),
        spends: HashMap::new(),
        checks: HashMap::new(),
        addresses_checked: 0,
        checks_failed: 0,
        checks_skipped: 0,
        start_failed: 0,
        routes: HashMap::new(),
        t_in: HashMap::new(),
        got: HashMap::new(),
        loss: HashMap::new(),
        cj_in: HashMap::new(),
        verdicts: HashMap::new(),
        clean_through: HashSet::new(),
        passed1: HashSet::new(),
        sample_failed_at: HashSet::new(),
        failed_fetches: 0,
        fq: Vec::new(),
        bq: Vec::new(),
        fheld: Vec::new(),
        bheld: Vec::new(),
        leads: Vec::new(),
        lead_index: HashMap::new(),
        flows: Vec::new(),
        flow_index: HashMap::new(),
        small: Vec::new(),
        below: 0,
        budget_parts: 0,
        peel_steps: 0,
    };
    let r = st.run(seed, cfg);
    (r, st.cov)
}

impl St<'_> {
    fn hit(&mut self, rule: &'static str) {
        *self.cov.entry(rule).or_default() += 1;
    }

    // ---- limits ----

    /// §2 step 1: "under the minimum".
    fn small_amount(&mut self, amount: u64) -> bool {
        if amount == self.min && self.default_min && self.min >= 100_000 {
            self.hit("part exactly at a default minimum of 0.1%");
        }
        if self.m.min_le {
            amount <= self.min
        } else {
            amount < self.min
        }
    }

    /// "Counted hops at least `max-hops`".
    fn at_limit(&self, counted: u32) -> bool {
        if self.m.hop_off {
            counted > self.max_hops
        } else {
            counted >= self.max_hops
        }
    }

    fn chain_left(&self) -> bool {
        if self.m.peel_allowance {
            self.chain_txs <= self.max_chain
        } else {
            self.chain_txs < self.max_chain
        }
    }

    /// Transactions fetched to follow funds, the seed included, peel-chain steps not.
    fn budget_used(&mut self) -> u32 {
        let used = self.txs_examined - self.chain_txs;
        if used < self.max_txs && used + self.failed_fetches >= self.max_txs {
            self.hit("budget decided with a failed fetch not counted");
        }
        used
    }

    /// §2 step 4: "As of a block, a spend in a later block, or not confirmed, is not made."
    fn made(&self, s: &OutputSpend) -> bool {
        if !s.spent {
            return false;
        }
        match self.as_of {
            None => true,
            Some(h) => s.block.as_ref().is_some_and(|b| {
                if self.m.asof_strict {
                    b.height < h
                } else {
                    b.height <= h
                }
            }),
        }
    }

    // ---- reads ----

    /// Fetch to follow funds (`chain`: as a peel-chain step).
    fn fetch(&mut self, txid: &str, chain: bool) -> Result<(), String> {
        let t = self
            .data
            .tx(txid)
            .inspect_err(|_| self.failed_fetches += 1)?;
        self.fetched.insert(txid.to_string(), t);
        self.txs_examined += 1;
        if chain {
            self.chain_txs += 1;
            self.hit("chain step fetched");
        }
        Ok(())
    }

    /// §2 "Transactions fetched only to look at".
    fn sample(&mut self, txid: &str) -> Result<UtxoTx, Fail> {
        if let Some(t) = self.fetched.get(txid) {
            return Ok(t.clone());
        }
        if let Some(t) = self.sampled.get(txid) {
            return Ok(t.clone());
        }
        if self.sampled.len() as u32 >= self.max_txs {
            self.hit("sample past the allowance");
            return Err(Fail::Budget);
        }
        match self.data.tx(txid) {
            Ok(t) => {
                self.sampled.insert(txid.to_string(), t.clone());
                Ok(t)
            }
            Err(e) => {
                self.hit("sample data error");
                Err(Fail::Error(format!(
                    "could not check this transaction's inputs: {e}"
                )))
            }
        }
    }

    fn read_spends(&mut self, txid: &str) -> Result<Vec<OutputSpend>, String> {
        if let Some(s) = self.spends.get(txid) {
            return Ok(s.clone());
        }
        let s = self.data.outspends(txid)?;
        self.spends.insert(txid.to_string(), s.clone());
        Ok(s)
    }

    /// §2 step 3: an address check, with its budget. `None`: not an endpoint.
    fn check(&mut self, a: &Address) -> Check {
        if !self.checks_on {
            return Check::Plain;
        }
        if let Some(c) = self.checks.get(a).cloned() {
            self.hit("address check reused");
            return self.endpoint_at_stop(c);
        }
        let budget = (3 * self.max_txs).max(50);
        if self.addresses_checked >= budget {
            self.checks_skipped += 1;
            self.hit("address check skipped (budget)");
            return Check::Plain;
        }
        self.addresses_checked += 1;
        let c = match self.data.summary(a) {
            Ok(s) => match rules::busy(&s) {
                Some(level) => {
                    self.hit(if level == Confidence::High {
                        "busy address High"
                    } else {
                        "busy address Medium"
                    });
                    Check::Busy(level)
                }
                None => Check::Plain,
            },
            Err(e) => {
                self.checks_failed += 1;
                self.hit("address check failed");
                Check::Failed(e)
            }
        };
        self.checks.insert(a.clone(), c.clone());
        self.endpoint_at_stop(c)
    }

    fn endpoint_at_stop(&mut self, c: Check) -> Check {
        match c {
            Check::Busy(level) if level >= self.stop => Check::Busy(level),
            Check::Busy(_) => {
                self.hit("busy address below the stop level");
                Check::Plain
            }
            other => other,
        }
    }

    /// "What is already known": an earlier address check that found a busy wallet.
    fn known_endpoint(&self, a: &Address) -> Option<Confidence> {
        if !self.checks_on {
            return None;
        }
        match self.checks.get(a) {
            Some(Check::Busy(level)) if *level >= self.stop => Some(*level),
            _ => None,
        }
    }

    // ---- leads, flows, small branches ----

    fn lead(&mut self, mut p: Part) {
        if matches!(
            p.kind,
            LeadKind::Unexplored {
                stop: StopReason::Budget
            }
        ) {
            self.budget_parts += 1;
            if self.budget_parts > BUDGET_PARTS_LISTED {
                self.hit("budget part past 200");
                p.address = None;
                p.vout = None;
            }
        }
        let coin_keyed = matches!(p.kind, LeadKind::AtRest | LeadKind::Unexplored { .. });
        let place = p
            .address
            .as_ref()
            .map(|a| format!("a:{a}"))
            .unwrap_or_else(|| format!("t:{}", p.txid));
        let coin = if coin_keyed {
            format!("{}:{:?}", p.txid, p.vout)
        } else {
            String::new()
        };
        let key = format!(
            "{}|{place}|{}|{coin}",
            serde_json::to_string(&p.kind).unwrap(),
            p.title
        );
        let hops = (p.path.len() - 1) as u32;
        if let Some(&i) = self.lead_index.get(&key) {
            self.hit("lead parts merged");
            if hops < self.leads[i].hops {
                self.hit("lead takes a shorter route");
            }
            let l = &mut self.leads[i];
            l.amount += p.amount;
            if hops < l.hops {
                l.hops = hops;
                l.path = p.path;
                l.txid = Some(p.txid);
                l.via = p.via;
            }
            if l.mixed_in.is_none() && p.mixed.is_some() {
                l.mixed_in = p.mixed;
            }
            l.first_time = match (l.first_time, p.time) {
                (Some(a), Some(b)) => Some(a.min(b)),
                (a, b) => a.or(b),
            };
            return;
        }
        self.lead_index.insert(key, self.leads.len());
        self.leads.push(Lead {
            kind: p.kind,
            title: p.title,
            category: p.category,
            address: p.address,
            via: p.via,
            txid: Some(p.txid),
            vout: p.vout,
            mixed_in: p.mixed,
            amount: p.amount,
            first_time: p.time,
            hops,
            confidence: p.claim.confidence(),
            claim: p.claim,
            path: p.path,
        });
    }

    fn at_lead(
        &mut self,
        at: &At,
        amount: u64,
        kind: LeadKind,
        title: String,
        category: Option<EntityCategory>,
        claim: Claim,
    ) {
        self.lead(Part {
            kind,
            title,
            category,
            address: at.address.clone(),
            via: at.via.clone(),
            txid: at.txid.clone(),
            vout: at.vout,
            mixed: at.mixed.clone(),
            amount,
            time: at.time,
            path: at.path.clone(),
            claim,
        });
    }

    fn busy_lead(&mut self, at: &At, amount: u64, level: Confidence) {
        self.hit("lead busy wallet");
        let mut at = at.clone();
        at.vout = None;
        self.at_lead(
            &at,
            amount,
            LeadKind::Endpoint,
            "Likely service (busy wallet)".into(),
            Some(EntityCategory::UnknownService),
            inference("service.busy_address", level),
        );
    }

    fn unexplored(&mut self, at: &At, amount: u64, stop: StopReason) {
        let title = match &stop {
            StopReason::HopLimit => {
                self.hit("lead not followed: hop limit");
                "Not followed: hop limit reached".to_string()
            }
            StopReason::Budget => {
                self.hit("lead not followed: budget");
                "Not followed: transaction budget used up".to_string()
            }
            StopReason::Error(e) => {
                self.hit("lead not followed: data error");
                format!("Not followed: data error ({e})")
            }
            StopReason::Stopped => "Not followed: trace stopped by you".to_string(),
            StopReason::Unlisted(e) => format!("Not followed: {e}"),
        };
        self.at_lead(
            at,
            amount,
            LeadKind::Unexplored { stop },
            title,
            None,
            Claim::Fact,
        );
    }

    fn fail_lead(&mut self, at: &At, amount: u64, f: Fail) {
        match f {
            Fail::Budget => self.unexplored(at, amount, StopReason::Budget),
            Fail::Error(e) => self.unexplored(at, amount, StopReason::Error(e)),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn flow(
        &mut self,
        txid: &str,
        hop: usize,
        from: (Option<Address>, String),
        to: (Option<Address>, String),
        mixed: Option<String>,
        amount: u64,
        role: FlowRole,
        peel: bool,
        note: Option<&str>,
    ) {
        let key = format!(
            "{txid}|{:?}|{}|{:?}|{}|{hop}|{:?}",
            from.0, from.1, to.0, to.1, mixed
        );
        if let Some(&i) = self.flow_index.get(&key) {
            self.hit("flow parts merged");
            self.flows[i].amount += amount;
            return;
        }
        let time = self
            .fetched
            .get(txid)
            .and_then(|t| t.block.as_ref().map(|b| b.time));
        self.flow_index.insert(key, self.flows.len());
        self.flows.push(Flow {
            txid: txid.to_string(),
            hop: hop as u32,
            time,
            from: from.0,
            to: to.0,
            from_coin: Some(from.1),
            to_coin: Some(to.1),
            mixed_in: mixed,
            amount,
            role,
            peel,
            note: note.map(str::to_string),
        });
    }

    // ---- §5 pro rata ----

    /// Add `amount` to the transaction's T and give each part what it is owed now less what it
    /// already received. `weights`: the parts' values in order. Returns each part's increase.
    fn share(&mut self, txid: &str, weights: &[u64], total_in: u64, amount: u64) -> Vec<u64> {
        let w_total = total_in.max(1) as u128;
        let t = {
            let t = self.t_in.entry(txid.to_string()).or_default();
            *t += amount;
            *t
        };
        let base = if self.m.uncapped {
            t as u128
        } else {
            (t as u128).min(w_total)
        };
        let mut owed: Vec<u128> = weights
            .iter()
            .map(|&w| base * w as u128 / w_total)
            .collect();
        if self.m.remainder_largest && !owed.is_empty() {
            let all: u128 = base * weights.iter().map(|&w| w as u128).sum::<u128>() / w_total;
            let rem = all - owed.iter().sum::<u128>();
            let mut largest = 0;
            for (i, &w) in weights.iter().enumerate() {
                if w > weights[largest] {
                    largest = i;
                }
            }
            owed[largest] += rem;
        }
        let got = self
            .got
            .entry(txid.to_string())
            .or_insert_with(|| vec![0; weights.len()]);
        let mut incs = Vec::with_capacity(weights.len());
        for (g, &o) in got.iter_mut().zip(&owed) {
            let o = o.min(u64::MAX as u128) as u64;
            incs.push(o.saturating_sub(*g));
            *g = (*g).max(o);
        }
        let new_loss = t as i128 - owed.iter().map(|&o| o as i128).sum::<i128>();
        let old = self.loss.insert(txid.to_string(), new_loss).unwrap_or(0);
        if new_loss != old {
            self.hit("fees change with the loss");
        }
        incs
    }

    fn fees(&self) -> u64 {
        self.loss.values().sum::<i128>().max(0) as u64
    }

    // ---- the run ----

    fn run(&mut self, seed: &Seed, cfg: &TraceConfig) -> Result<TraceReport, Refused> {
        let seed_txid = match seed {
            Seed::Output { txid, .. } | Seed::Payment { txid, .. } | Seed::Tx { txid } => {
                txid.clone()
            }
        };
        self.seed_txid = seed_txid.clone();
        let stx = self.data.tx(&seed_txid).map_err(|e| Refused {
            kinds: vec![Refusal::SeedUnreadable],
            text: format!("the seed transaction: {e}"),
        })?;
        let mut refused = Vec::new();
        if let Some(h) = self.as_of
            && !stx.block.as_ref().is_some_and(|b| b.height <= h)
        {
            self.hit("refused: seed not confirmed as of the block");
            refused.push(Refusal::AsOf);
        }
        let whole = matches!(seed, Seed::Tx { .. });
        let outs: Vec<ct_core::TxOutput> = match seed {
            Seed::Output { vout, .. } => stx
                .outputs
                .iter()
                .filter(|o| o.index == *vout)
                .cloned()
                .collect(),
            Seed::Payment { address, .. } => stx
                .outputs
                .iter()
                .filter(|o| o.address.as_ref() == Some(address))
                .cloned()
                .collect(),
            // "every output that is not an OP_RETURN and holds more than 0 sats"
            Seed::Tx { .. } => stx
                .outputs
                .iter()
                .filter(|o| {
                    o.script_type != ct_core::ScriptType::OpReturn
                        && (o.value > 0 || self.m.whole_zero)
                })
                .cloned()
                .collect(),
        };
        if whole
            && stx
                .outputs
                .iter()
                .any(|o| o.script_type != ct_core::ScriptType::OpReturn && o.value == 0)
        {
            self.hit("whole transaction: a 0-sat output left out");
        }
        // The chosen output, or an output paying the address, must exist: TRACING.md names
        // no seed without one but the whole transaction (DISAGREEMENTS.md, Interpretations).
        match seed {
            Seed::Output { .. } if outs.is_empty() => {
                self.hit("refused: no such output");
                refused.push(Refusal::NoSeedOutput);
            }
            Seed::Payment { .. } if outs.is_empty() => {
                self.hit("refused: no output to the address");
                refused.push(Refusal::NoSeedOutput);
            }
            _ => {}
        }
        // "Backward from a whole transaction: the sum of all its outputs (an OP_RETURN's value
        // included)"; a burn "is traced back with that amount like any whole transaction".
        let amount: u64 =
            if whole && self.dir == Direction::Backward && !(self.m.burn_zero && outs.is_empty()) {
                stx.total_out()
            } else {
                outs.iter().map(|o| o.value).sum()
            };
        let share_bad = match cfg.seed_share {
            Some(0) => {
                self.hit("refused: share 0");
                true
            }
            Some(s) if s > amount => {
                self.hit("refused: share over the amount");
                true
            }
            _ => false,
        };
        if share_bad {
            refused.push(Refusal::Share);
        }
        let traced = cfg.seed_share.unwrap_or(amount);
        self.min = cfg
            .min_amount
            .unwrap_or_else(|| default_min(traced, self.m));
        // With a share refused the traced amount is not settled: the minimum refuses too when
        // it is larger than the seed's amount.
        let min_of_amount = cfg
            .min_amount
            .unwrap_or_else(|| default_min(amount, self.m));
        if self.min > traced || (share_bad && min_of_amount > amount) {
            self.hit("refused: minimum over the amount");
            if amount == 0 {
                self.hit("refused: an amount of 0");
            }
            refused.push(Refusal::Minimum);
        }
        if !refused.is_empty() {
            return Err(Refused {
                kinds: refused,
                text: "refused".into(),
            });
        }
        if cfg.seed_share.is_some() {
            self.hit("continuation share");
        }
        if whole
            && self.dir == Direction::Backward
            && stx
                .outputs
                .iter()
                .any(|o| o.script_type == ct_core::ScriptType::OpReturn && o.value > 0)
        {
            self.hit("whole transaction back with an OP_RETURN value");
        }
        if whole && outs.is_empty() {
            // §2 "The start": no seed outputs; forward the amount is 0, backward all outputs'.
            self.hit(match self.dir {
                Direction::Forward => "whole transaction without seed outputs (forward)",
                Direction::Backward => "whole transaction without seed outputs (backward)",
            });
            if traced > 0 {
                self.hit("a burn traced back");
            }
        }
        let mut parts: Vec<u64> = outs
            .iter()
            .map(|o| (o.value as u128 * traced as u128 / amount.max(1) as u128) as u64)
            .collect();
        let left = traced - parts.iter().sum::<u64>();
        // "what that leaves goes to the first" (with no seed output, it has nowhere to go).
        if let Some(first) = parts.first_mut() {
            *first += left;
        }
        if parts.contains(&0) {
            self.hit("seed output with a part of 0");
        }
        if let (Some(p), Some(o)) = (parts.first(), outs.first())
            && *p > o.value
        {
            self.hit("first seed output's part above its value");
        }
        self.start_mixed = cfg.mixed_in.clone().or_else(|| {
            (traced < amount).then(|| {
                self.hit("start mixed by a share");
                seed_txid.clone()
            })
        });
        if cfg.mixed_in.is_some() {
            self.hit("start mixed by the settings");
        }
        if whole {
            self.start_addrs = stx
                .inputs
                .iter()
                .filter_map(|i| i.address.clone())
                .collect();
        } else {
            self.start_addrs = outs.iter().filter_map(|o| o.address.clone()).collect();
            self.exempt_coins = outs.iter().map(|o| o.index).collect();
        }
        self.seed_coins = outs.iter().map(|o| o.index).collect();
        let time = stx.block.as_ref().map(|b| b.time);
        let seed_outputs: Vec<SeedOutput> = outs
            .iter()
            .zip(&parts)
            .map(|(o, &p)| SeedOutput {
                txid: seed_txid.clone(),
                vout: o.index,
                address: o.address.clone(),
                amount: o.value,
                time,
                traced: p,
            })
            .collect();
        self.fetched.insert(seed_txid.clone(), stx.clone());
        self.txs_examined = 1;
        let route = Route {
            path: vec![seed_txid.clone()],
            counted: 0,
        };
        match self.dir {
            Direction::Forward => {
                self.hit(match seed {
                    Seed::Output { .. } => "forward from an output",
                    Seed::Payment { .. } => "forward from a payment",
                    Seed::Tx { .. } => "forward from a whole transaction",
                });
                for (o, &p) in outs.iter().zip(&parts) {
                    self.arrive_coin(Coin {
                        txid: seed_txid.clone(),
                        vout: o.index,
                        amount: p,
                        route: route.clone(),
                        mixed: self.start_mixed.clone(),
                        peel: false,
                    });
                }
                self.run_forward();
            }
            Direction::Backward => {
                self.hit(match seed {
                    Seed::Output { .. } => "backward from an output",
                    Seed::Payment { .. } => "backward from a payment",
                    Seed::Tx { .. } => "backward from a whole transaction",
                });
                let touts: Vec<Out> = if whole {
                    vec![Out {
                        vout: None,
                        address: None,
                        amount: traced,
                    }]
                } else {
                    outs.iter()
                        .zip(&parts)
                        .map(|(o, &p)| Out {
                            vout: Some(o.index),
                            address: o.address.clone(),
                            amount: p,
                        })
                        .collect()
                };
                self.routes.insert(seed_txid.clone(), route.clone());
                self.bq.push(Branch {
                    txid: seed_txid.clone(),
                    outs: touts,
                    route,
                    mixed: self.start_mixed.clone(),
                    peel: false,
                });
                self.run_backward();
            }
        }
        if self.as_of.is_some() {
            self.hit("as of a block");
        }
        Ok(self.report(seed, cfg, traced, seed_outputs))
    }

    fn report(
        &mut self,
        seed: &Seed,
        cfg: &TraceConfig,
        traced: u64,
        seed_outputs: Vec<SeedOutput>,
    ) -> TraceReport {
        // Claims: mixing, then the two passes at the end (§2 "Two passes at the end", §6). An
        // inference's evidence here holds only the transactions TRACING.md says it names: the
        // mixing transaction (§6, "whose evidence names the transaction"; an inference "adds
        // that evidence") and the first unconfirmed transaction on the path ("the first such
        // on the path is named"); for funds at rest in an unconfirmed coin also the coin's own
        // transaction ("the evidence names that earlier one as well as the coin's own"), and,
        // when that is the first not confirmed, exactly once ("names it, once"). The
        // comparison checks the engine's evidence names them (and counts the counted one).
        let unconfirmed: HashSet<String> = self
            .fetched
            .iter()
            .filter(|(_, t)| t.block.is_none())
            .map(|(id, _)| id.clone())
            .collect();
        let mut leads: Vec<Lead> = Vec::new();
        for mut l in std::mem::take(&mut self.leads) {
            let mut names: Vec<String> = Vec::new();
            if let Some(m) = &l.mixed_in {
                names.push(m.clone());
                if l.claim.is_fact() {
                    self.hit("fact made an allocation by mixing");
                    l.claim = inference("allocation.pro_rata", Confidence::Medium);
                }
            }
            // Funds at rest in an unconfirmed coin: the coin's own transaction, which §2 puts on
            // its path, last.
            let own = match (&l.kind, &l.txid) {
                (LeadKind::AtRest, Some(t)) if unconfirmed.contains(t) => {
                    assert_eq!(
                        l.path.last(),
                        Some(t),
                        "reference: an unconfirmed coin's path does not end in its transaction"
                    );
                    Some(t.clone())
                }
                _ => None,
            };
            let on_path: Vec<String> = l
                .path
                .iter()
                .filter(|t| unconfirmed.contains(*t))
                .cloned()
                .collect();
            if let Some(first) = on_path.first().cloned() {
                if on_path.len() >= 2 {
                    self.hit("lead behind two unconfirmed transactions");
                }
                let mut named = if self.m.unconf_every {
                    on_path.clone()
                } else if self.m.unconf_last {
                    on_path[on_path.len() - 1..].to_vec()
                } else {
                    vec![first.clone()]
                };
                if let Some(own) = own {
                    named.retain(|t| *t != own);
                    if first == own {
                        self.hit("at rest unconfirmed: its own transaction the first unconfirmed");
                        if l.mixed_in.as_ref() == Some(&own) {
                            // §6 names it too, as the mixing transaction: the count is not
                            // the text's.
                            self.hit("at rest unconfirmed, mixed in its own transaction");
                            named.push(own);
                        } else {
                            named.push(format!("{own}{COUNTED}"));
                            if self.m.own_twice {
                                named.push(format!("{own}{COUNTED}"));
                            }
                        }
                    } else {
                        self.hit("at rest unconfirmed behind an earlier unconfirmed transaction");
                        named.push(own);
                    }
                }
                names.extend(named);
                self.hit("lead through an unconfirmed transaction");
                l.claim = match l.claim {
                    Claim::Fact => inference("unconfirmed", Confidence::Medium),
                    Claim::Inference {
                        heuristic,
                        confidence,
                        evidence,
                    } => {
                        if confidence > Confidence::Medium {
                            self.hit("unconfirmed route lowers an inference");
                        }
                        Claim::Inference {
                            heuristic,
                            confidence: confidence.min(Confidence::Medium),
                            evidence,
                        }
                    }
                    other => other,
                };
            }
            if let Claim::Inference { evidence, .. } = &mut l.claim {
                *evidence = names;
            }
            l.confidence = l.claim.confidence();
            leads.push(l);
        }
        leads.sort_by(|a, b| b.amount.cmp(&a.amount).then(a.hops.cmp(&b.hops)));
        let mut small = std::mem::take(&mut self.small);
        small.sort_by(|a, b| b.amount.cmp(&a.amount).then(a.hop.cmp(&b.hop)));
        if small.len() > SMALL_LISTED {
            self.hit("more than 200 small branches");
        }
        small.truncate(SMALL_LISTED);
        let budget_exhausted = leads.iter().any(|l| {
            matches!(
                l.kind,
                LeadKind::Unexplored {
                    stop: StopReason::Budget
                }
            )
        });
        let seed_text = match seed {
            Seed::Output { txid, vout } => format!("{txid}:{vout}"),
            Seed::Payment { txid, address } => format!("{txid} → {address}"),
            Seed::Tx { txid } => txid.clone(),
        };
        let report = TraceReport {
            direction: self.dir,
            seed: seed_text,
            seed_amount: traced,
            seed_outputs,
            allocation: "pro_rata".into(),
            min_amount: self.min,
            config: cfg.clone(),
            leads,
            flows: std::mem::take(&mut self.flows),
            labels_seen: Vec::new(),
            stats: TraceStats {
                txs_examined: self.txs_examined,
                addresses_checked: self.addresses_checked,
                fees: self.fees(),
                below_threshold: self.below,
                peel_steps: self.peel_steps,
                budget_exhausted,
                address_checks_failed: self.checks_failed,
                address_checks_skipped: self.checks_skipped,
                start_input_checks_failed: self.start_failed,
                chain_txs: self.chain_txs,
            },
            small_branches: small,
        };
        if report.accounted() != report.seed_amount {
            self.hit("REFERENCE ACCOUNTING DOES NOT BALANCE");
        }
        report
    }

    // ---- forward ----

    /// §2 "Order of work" and "Routes": a part reaching a coin.
    fn arrive_coin(&mut self, mut c: Coin) {
        let key = c.key();
        match self.routes.get(&key).cloned() {
            Some(r) if r.hops() <= c.route.hops() => {
                if r.path != c.route.path || r.counted != c.route.counted {
                    self.hit("part takes the remembered route");
                }
                c.route = r;
            }
            Some(_) => {
                self.hit("part brings a shorter route");
                self.routes.insert(key.clone(), c.route.clone());
            }
            None => {
                self.routes.insert(key.clone(), c.route.clone());
            }
        }
        if let Some(e) = self.fq.iter_mut().find(|e| e.key() == key) {
            *self.cov.entry("part joins a queued coin").or_default() += 1;
            e.amount += c.amount;
            if e.mixed.is_none() && c.mixed.is_some() {
                e.mixed = c.mixed;
            }
            if c.route.hops() < e.route.hops() {
                e.route = c.route;
            }
            return;
        }
        self.fq.push(c);
    }

    fn run_forward(&mut self) {
        loop {
            while !self.fq.is_empty() {
                let mut best = 0;
                for i in 1..self.fq.len() {
                    let (a, b) = (&self.fq[i], &self.fq[best]);
                    if a.amount > b.amount || (a.amount == b.amount && a.key() < b.key()) {
                        best = i;
                    }
                }
                let c = self.fq.remove(best);
                self.fwd_coin(c);
            }
            if self.fheld.is_empty() {
                break;
            }
            let held = std::mem::take(&mut self.fheld);
            let mut again = false;
            for c in held {
                let r = self.routes.get(&c.key()).cloned();
                match r {
                    Some(r) if r.hops() < c.route.hops() && !self.at_limit(r.counted) => {
                        self.hit("held part queued again by a shorter route");
                        self.hit("held part queued again (forward)");
                        again = true;
                        let mut c = c;
                        c.route = r;
                        self.arrive_coin(c);
                    }
                    _ => {
                        let at = self.coin_at(&c);
                        self.unexplored(&at, c.amount, StopReason::HopLimit);
                    }
                }
            }
            if !again {
                break;
            }
        }
    }

    fn coin_at(&self, c: &Coin) -> At {
        let tx = &self.fetched[&c.txid];
        let addr = tx
            .outputs
            .iter()
            .find(|o| o.index == c.vout)
            .and_then(|o| o.address.clone());
        At {
            address: addr.clone(),
            via: addr,
            txid: c.txid.clone(),
            vout: Some(c.vout),
            mixed: c.mixed.clone(),
            time: tx.block.as_ref().map(|b| b.time),
            path: c.route.path.clone(),
        }
    }

    fn coin_exempt(&self, c: &Coin, addr: Option<&Address>) -> bool {
        (c.txid == self.seed_txid && self.exempt_coins.contains(&c.vout))
            || addr.is_some_and(|a| self.start_addrs.contains(a))
    }

    /// "Where it went is known" (§2 "Limits limit requests too").
    fn where_known(&self, c: &Coin) -> bool {
        let Some(sp) = self.spends.get(&c.txid) else {
            return false;
        };
        let Some(s) = sp.get(c.vout as usize) else {
            return false;
        };
        if !self.made(s) {
            return true;
        }
        s.spending_txid
            .as_ref()
            .is_some_and(|t| self.fetched.contains_key(t))
    }

    fn fwd_coin(&mut self, c: Coin) {
        let key = c.key();
        let at = self.coin_at(&c);
        let addr = at.address.clone();
        let exempt = self.coin_exempt(&c, addr.as_ref());
        // 1. Small.
        if self.small_amount(c.amount) && !self.passed1.contains(&key) {
            if !exempt
                && let Some(a) = &addr
                && matches!(self.checks.get(a), Some(Check::Failed(_)))
            {
                self.hit("small part to an address whose check failed");
            }
            if !exempt && let Some(level) = addr.as_ref().and_then(|a| self.known_endpoint(a)) {
                self.hit("small part to a known endpoint");
                self.busy_lead(&at, c.amount, level);
                return;
            }
            self.hit("small branch (forward)");
            self.below += c.amount;
            self.small.push(SmallBranch {
                txid: c.txid.clone(),
                vout: Some(c.vout),
                address: addr,
                amount: c.amount,
                hop: c.route.hops() as u32,
                mixed_in: c.mixed.clone(),
            });
            return;
        }
        if self.passed1.contains(&key) {
            self.hit("later part of a coin goes on");
        }
        self.passed1.insert(key);
        // 2. Budget used up.
        if self.budget_used() >= self.max_txs
            && !self.at_limit(c.route.counted)
            && !(c.peel && self.chain_left())
            && !self.where_known(&c)
        {
            if !exempt && let Some(level) = addr.as_ref().and_then(|a| self.known_endpoint(a)) {
                self.hit("budget used up: known endpoint");
                self.busy_lead(&at, c.amount, level);
                return;
            }
            self.hit("budget used up at a coin");
            self.unexplored(&at, c.amount, StopReason::Budget);
            return;
        }
        if self.budget_used() >= self.max_txs {
            self.hit("budget used up but the coin goes on");
        }
        // 3. Address.
        if exempt {
            self.hit("exempt coin not checked");
        } else if let Some(a) = &addr {
            match self.check(a) {
                Check::Busy(level) => {
                    self.busy_lead(&at, c.amount, level);
                    return;
                }
                Check::Failed(e) => {
                    self.unexplored(
                        &at,
                        c.amount,
                        StopReason::Error(format!("address check failed: {e}")),
                    );
                    return;
                }
                Check::Plain => {}
            }
        } else {
            self.hit("coin without an address");
        }
        // 4. Spend.
        let spends = match self.read_spends(&c.txid) {
            Ok(s) => s,
            Err(e) => {
                self.hit("spends could not be read");
                self.unexplored(&at, c.amount, StopReason::Error(e));
                return;
            }
        };
        let Some(sp) = spends.get(c.vout as usize) else {
            self.hit("no spend record for the output");
            let reason = format!(
                "unexpected response from {}: no spend record for {}:{}",
                self.data.name(),
                c.txid,
                c.vout
            );
            self.unexplored(&at, c.amount, StopReason::Error(reason));
            return;
        };
        if sp.spent && !self.made(sp) {
            self.hit("spend after the as-of block not made");
            if sp.spending_txid.is_none() {
                self.hit("spent without its transaction, after the as-of block");
            }
        }
        // 5. Unspent.
        if !self.made(sp) {
            let unconfirmed = self.fetched[&c.txid].block.is_none();
            let (title, claim) = if unconfirmed {
                self.hit("at rest unconfirmed");
                (
                    "Funds at rest (unconfirmed)".to_string(),
                    inference("unconfirmed", Confidence::Medium),
                )
            } else if let Some(h) = self.as_of {
                self.hit("at rest as of a block");
                (
                    format!("Funds at rest (unspent as of block {h})"),
                    Claim::Fact,
                )
            } else {
                self.hit("at rest");
                ("Funds at rest (unspent)".to_string(), Claim::Fact)
            };
            self.at_lead(&at, c.amount, LeadKind::AtRest, title, None, claim);
            return;
        }
        let Some(s) = sp.spending_txid.clone() else {
            self.hit("spent without the spending transaction");
            self.unexplored(
                &at,
                c.amount,
                StopReason::Error(
                    "the data source reports this coin spent without the spending transaction"
                        .into(),
                ),
            );
            return;
        };
        if self.as_of.is_some() && sp.block.as_ref().map(|b| b.height) == self.as_of {
            self.hit("spend at the as-of block made");
        }
        if sp.block.is_none() {
            self.hit("unconfirmed spend followed");
        }
        // 6. Hop limit.
        if self.at_limit(c.route.counted) {
            self.hit("held at the hop limit");
            self.fheld.push(c);
            return;
        }
        // 7. Fetch.
        if !self.fetched.contains_key(&s) {
            let chain = c.peel && self.chain_left();
            if !chain && self.budget_used() >= self.max_txs {
                self.hit("fetch without the budget");
                self.unexplored(&at, c.amount, StopReason::Budget);
                return;
            }
            if c.peel && !chain {
                self.hit("peel chain past its allowance");
            }
            if self.sampled.contains_key(&s) {
                self.hit("sampled transaction fetched again");
            }
            if let Err(e) = self.fetch(&s, chain) {
                self.hit("fetch failed");
                self.unexplored(&at, c.amount, StopReason::Error(e));
                return;
            }
        } else {
            self.hit("spending transaction already fetched");
        }
        let tx = self.fetched[&s].clone();
        // 8. Inconsistent.
        if !tx.is_coinbase() && tx.total_out() > tx.total_in() {
            self.hit("inconsistent transaction");
            self.unexplored(
                &at,
                c.amount,
                StopReason::Error(format!(
                    "transaction {s} pays out more than its inputs: inconsistent data"
                )),
            );
            return;
        }
        self.boundaries(&tx);
        let kind = rules::kind(&tx, self.m);
        match kind {
            Kind::CoinJoin(cj) => self.fwd_coinjoin(c, &at, &tx, cj),
            Kind::Shape(sh) => {
                if self.fwd_service(&c, &at, &tx, sh, exempt) {
                    return;
                }
                self.fwd_ordinary(c, &at, &tx, kind);
            }
            Kind::Tx0(t) => {
                self.hit(if t.high { "Tx0 High" } else { "Tx0 Medium" });
                if rules::coinjoin(&tx, self.m).is_some() {
                    self.hit("Tx0 that also meets a CoinJoin rule");
                }
                self.fwd_ordinary(c, &at, &tx, kind);
            }
            Kind::Mined | Kind::Ordinary => self.fwd_ordinary(c, &at, &tx, kind),
        }
    }

    /// Step 9.
    fn fwd_coinjoin(&mut self, c: Coin, at: &At, tx: &UtxoTx, cj: rules::Cj) {
        self.hit(match (cj.kind, cj.level) {
            (rules::CjKind::Whirlpool, _) => "CoinJoin Whirlpool",
            (rules::CjKind::WabiSabi, _) => "CoinJoin WabiSabi",
            (rules::CjKind::Chip, _) => "CoinJoin chip split",
            (rules::CjKind::Generic, Confidence::High) => "CoinJoin generic High",
            (rules::CjKind::Generic, _) => "CoinJoin generic Medium",
        });
        let s = tx.txid.clone();
        let hop = c.route.hops() + 1;
        let from = (at.address.clone(), c.key());
        let input = tx
            .inputs
            .iter()
            .position(|i| i.prev_txid.as_deref() == Some(&c.txid) && i.prev_vout == c.vout);
        let pairs = rules::coinjoin_change(tx, &cj, self.m);
        let mut rest = c.amount;
        if let Some(i) = input
            && let Some(p) = pairs[i]
        {
            self.hit("CoinJoin change matched (forward)");
            let v = tx.inputs[i].value.max(1) as u128;
            let w = tx.outputs[p].value as u128;
            let st = self.cj_in.entry((s.clone(), i)).or_default();
            st.0 += c.amount;
            let base = if self.m.uncapped {
                st.0 as u128
            } else {
                (st.0 as u128).min(v)
            };
            let owed = (base * w / v) as u64;
            let inc = owed.saturating_sub(st.1);
            let later = st.0 > c.amount;
            st.1 = st.1.max(owed);
            rest = c.amount.saturating_sub(inc);
            if inc == 0 {
                self.hit("CoinJoin change of 0 sats queued");
            }
            if later {
                self.hit("CoinJoin change: a later part");
            }
            let mixed = c.mixed.clone().or_else(|| Some(s.clone()));
            let out = &tx.outputs[p];
            self.flow(
                &s,
                hop,
                from.clone(),
                (out.address.clone(), format!("{s}:{}", out.index)),
                mixed.clone(),
                inc,
                FlowRole::Change {
                    confidence: Confidence::High,
                    evidence: Vec::new(),
                },
                false,
                Some(NOTE_ANY),
            );
            self.arrive_coin(Coin {
                txid: s.clone(),
                vout: out.index,
                amount: inc,
                route: c.route.then(&s, c.route.counted + 1),
                mixed,
                peel: false,
            });
        }
        if rest > 0 {
            self.flow(
                &s,
                hop,
                from,
                (None, s.clone()),
                c.mixed.clone(),
                rest,
                FlowRole::Payment,
                false,
                Some(NOTE_ANY),
            );
            self.hit("lead CoinJoin (forward)");
            let mut path = c.route.path.clone();
            path.push(s.clone());
            self.lead(Part {
                kind: LeadKind::Endpoint,
                title: format!("Likely mixed in {}", cj.kind.name()),
                category: Some(EntityCategory::Mixer),
                address: None,
                via: at.address.clone(),
                txid: s.clone(),
                vout: None,
                mixed: c.mixed.clone(),
                amount: rest,
                time: tx.block.as_ref().map(|b| b.time),
                path,
                claim: inference("coinjoin", cj.level),
            });
        }
    }

    /// The one-owner rules (§3.3a) on a consolidation or service spend at or above the stop
    /// level: whether one holds, and the first sample that could not be read. Where a rule's
    /// boundary decides (the rule read one step the other way would decide otherwise), its
    /// coverage key is counted.
    fn one_owner(&mut self, tx: &UtxoTx) -> (bool, Option<Fail>) {
        let m = *self.m;
        let samples = rules::samples(tx);
        let mut first: Option<Fail> = None;
        // Post-mix.
        if rules::postmix_applies(tx) {
            self.hit("post-mix rule tried");
            let (mut read, mut cjs, mut tx0s) = (0usize, 0usize, 0usize);
            for s in &samples {
                match self.sample(s) {
                    Ok(t) => {
                        read += 1;
                        match rules::kind(&t, &m) {
                            // "of any kind" by §3.3's kind of a transaction
                            Kind::CoinJoin(_) => cjs += 1,
                            // "a Whirlpool Tx0 does not count, even one that also meets a
                            // CoinJoin kind's rule"
                            Kind::Tx0(_) if rules::coinjoin(&t, &m).is_some() => tx0s += 1,
                            _ => {}
                        }
                    }
                    Err(f) => {
                        first.get_or_insert(f);
                    }
                }
            }
            let holds = |one: bool, tx0: bool, gt: bool| {
                let c = cjs + if tx0 { tx0s } else { 0 };
                read >= if one { 1 } else { 2 }
                    && if gt {
                        c * 10 > read * 6
                    } else {
                        c * 10 >= read * 6
                    }
            };
            let real = holds(m.postmix_one, m.postmix_tx0, m.postmix_gt);
            if holds(!m.postmix_one, m.postmix_tx0, m.postmix_gt) != real {
                self.hit("post-mix: at least two read decided");
            }
            if holds(m.postmix_one, !m.postmix_tx0, m.postmix_gt) != real {
                self.hit("post-mix: a Tx0 sample decided");
            }
            if holds(m.postmix_one, m.postmix_tx0, !m.postmix_gt) != real {
                self.hit("post-mix: exactly 60% decided");
            }
            if real {
                self.hit("post-mix rule holds");
                return (true, first);
            }
        }
        // Dormancy.
        if let Some(b) = &tx.block {
            self.hit("dormancy rule tried");
            if first.is_some() {
                self.hit("sample failure then another rule tried");
            }
            let time = b.time;
            // Each sample read and confirmed gives an age, here in seconds (never below 0).
            let mut ages: Vec<u64> = Vec::new();
            for s in &samples {
                match self.sample(s) {
                    Ok(t) => {
                        if let Some(sb) = &t.block {
                            ages.push(time.saturating_sub(sb.time));
                        }
                    }
                    Err(f) => {
                        first.get_or_insert(f);
                    }
                }
            }
            let holds = |ge: bool, seconds: bool, half: bool| {
                let limit = DORMANT_AFTER_DAYS;
                let dormant = ages
                    .iter()
                    .filter(|&&a| {
                        // "in whole days rounded down ... more than 90 days"
                        let (age, limit) = if seconds {
                            (a, limit * 86_400)
                        } else {
                            (a / 86_400, limit)
                        };
                        if ge { age >= limit } else { age > limit }
                    })
                    .count();
                !ages.is_empty()
                    && if half {
                        dormant * 2 >= ages.len()
                    } else {
                        dormant * 2 > ages.len()
                    }
            };
            let real = holds(m.dormant_ge, m.dormant_seconds, m.dormant_half);
            if holds(!m.dormant_ge, m.dormant_seconds, m.dormant_half) != real {
                self.hit("dormancy: an age of 90 days decided");
            }
            if holds(m.dormant_ge, !m.dormant_seconds, m.dormant_half) != real {
                self.hit("dormancy: an age rounded down to 90 days decided");
            }
            if holds(m.dormant_ge, m.dormant_seconds, !m.dormant_half) != real {
                self.hit("dormancy: exactly half decided");
            }
            if real {
                self.hit("dormancy rule holds");
                return (true, first);
            }
        }
        // Regathering.
        if rules::regather_applies(tx) {
            self.hit("regathering rule tried");
            if first.is_some() {
                self.hit("sample failure then another rule tried");
            }
            let own: HashSet<&Address> = tx
                .inputs
                .iter()
                .filter_map(|i| i.address.as_ref())
                .collect();
            // How many sampled transactions each address funds: its own addresses left out
            // ("not input addresses of the consolidation itself"), and kept.
            let mut funded: BTreeMap<Address, usize> = BTreeMap::new();
            let mut funded_own: BTreeMap<Address, usize> = BTreeMap::new();
            let mut all = true;
            for s in &samples {
                match self.sample(s) {
                    Ok(t) => {
                        let funders: HashSet<&Address> =
                            t.inputs.iter().filter_map(|i| i.address.as_ref()).collect();
                        for a in funders {
                            *funded_own.entry(a.clone()).or_default() += 1;
                            if !own.contains(a) {
                                *funded.entry(a.clone()).or_default() += 1;
                            }
                        }
                    }
                    Err(f) => {
                        first.get_or_insert(f);
                        all = false;
                        break;
                    }
                }
            }
            let n = samples.len();
            let best = |map: &BTreeMap<Address, usize>| map.values().copied().max().unwrap_or(0);
            let holds = |own: bool, least: usize| {
                let b = best(if own { &funded_own } else { &funded });
                all && b >= least && b * 10 >= n * 6
            };
            let least = |four: bool, two: bool| {
                if four {
                    4
                } else if two {
                    2
                } else {
                    3
                }
            };
            let real = holds(m.regather_own, least(m.regather_four, m.regather_two));
            if holds(!m.regather_own, least(m.regather_four, m.regather_two)) != real {
                self.hit("regathering: the consolidation's own address decided");
            }
            if holds(m.regather_own, least(!m.regather_four, m.regather_two)) != real {
                self.hit("regathering: at least 3 against 4 decided");
            }
            if holds(m.regather_own, least(m.regather_four, !m.regather_two)) != real {
                self.hit("regathering: at least 3 against 2 decided");
            }
            if real {
                self.hit("regathering rule holds");
                return (true, first);
            }
        }
        (false, first)
    }

    /// Step 10. `true`: the coin ended here.
    fn fwd_service(&mut self, c: &Coin, at: &At, tx: &UtxoTx, sh: Shape, exempt: bool) -> bool {
        let s = tx.txid.clone();
        let service = match self.verdicts.get(&s) {
            Some(&v) => {
                self.hit("verdict reused");
                v
            }
            None => {
                let at_start = exempt
                    || tx.inputs.iter().any(|i| {
                        i.address
                            .as_ref()
                            .is_some_and(|a| self.start_addrs.contains(a))
                    });
                let level = sh.level();
                let (holds, fail) =
                    if matches!(sh, Shape::Consolidation { .. }) && level >= self.stop {
                        self.one_owner(tx)
                    } else {
                        (false, None)
                    };
                let v = if at_start {
                    self.hit("shape at the start followed");
                    if fail.is_some() {
                        self.hit("start input check failed (forward)");
                        self.start_failed += 1;
                    }
                    false
                } else if let Some(f) = fail {
                    self.hit("sample failure stops the coin");
                    if self.sample_failed_at.contains(&s) {
                        self.hit("verdict worked out again after a sample failure");
                    }
                    self.sample_failed_at.insert(s.clone());
                    self.fail_lead(at, c.amount, f);
                    return true;
                } else {
                    if level < self.stop {
                        self.hit("shape below the stop level followed");
                    }
                    level >= self.stop && !holds
                };
                self.verdicts.insert(s.clone(), v);
                v
            }
        };
        if !service {
            return false;
        }
        let title = match sh {
            Shape::Consolidation { n, recipients, .. } => {
                self.hit(if recipients > 2 {
                    "lead service spend (forward)"
                } else {
                    "lead consolidation (forward)"
                });
                format!(
                    "Likely service: deposit swept together with {} other addresses",
                    n - 1
                )
            }
            Shape::Batch { n, .. } => {
                self.hit("lead batch payout (forward)");
                format!("Likely service: wallet paid out in a batch payout to {n} addresses")
            }
        };
        let mut path = c.route.path.clone();
        path.push(s.clone());
        self.lead(Part {
            kind: LeadKind::Endpoint,
            title,
            category: Some(EntityCategory::UnknownService),
            address: at.address.clone(),
            via: at.address.clone(),
            txid: s,
            vout: None,
            mixed: c.mixed.clone(),
            amount: c.amount,
            time: tx.block.as_ref().map(|b| b.time),
            path,
            claim: inference("service.tx_shape", sh.level()),
        });
        true
    }

    /// §6: a coin wholly made of traced funds never mixed.
    fn clean_coin(&self, prev: Option<&str>, vout: u32) -> bool {
        let Some(p) = prev else {
            return false;
        };
        (p == self.seed_txid && self.seed_coins.contains(&vout) && self.start_mixed.is_none())
            || self.clean_through.contains(p)
    }

    /// Counts the boundaries of the pure rules (§3) that decide this transaction: the rule
    /// read one step the other way (each boundary's mutation) would decide otherwise. Also the
    /// variants of a rule's input the text names.
    fn boundaries(&mut self, tx: &UtxoTx) {
        let m = *self.m;
        let alt = |f: fn(&mut Muts)| {
            let mut a = m;
            f(&mut a);
            a
        };
        let kind_of = |mm: &Muts| format!("{:?}", rules::kind(tx, mm));
        let real_kind = kind_of(&m);
        let kinds: [Alt; 8] = [
            ("WabiSabi: 25 input addresses decided", |a| {
                a.wabisabi_addrs ^= true
            }),
            ("WabiSabi: exactly 90% distinct decided", |a| {
                a.wabisabi_distinct ^= true
            }),
            ("Whirlpool: distinct outputs decided", |a| {
                a.whirlpool_places ^= true
            }),
            ("chip split: one other output decided", |a| {
                a.chip_others ^= true
            }),
            ("chip split: under a tenth decided", |a| {
                a.chip_tenth ^= true
            }),
            ("generic: 6 inputs per equal output decided", |a| {
                a.generic_per_input ^= true
            }),
            ("batch payout: fewer inputs decided", |a| a.batch_le ^= true),
            ("Tx0: the Samourai shutdown time decided", |a| {
                a.samourai_le ^= true
            }),
        ];
        for (key, f) in kinds {
            if kind_of(&alt(f)) != real_kind {
                self.hit(key);
            }
        }
        if let Kind::CoinJoin(cj) = rules::kind(tx, &m) {
            let other = alt(|a| a.cj_change_single ^= true);
            if rules::coinjoin_change(tx, &cj, &m) != rules::coinjoin_change(tx, &cj, &other) {
                self.hit("CoinJoin change: an output another input also matches decided");
            }
        }
        let real_change = rules::change(tx, &m);
        let changes: [Alt; 5] = [
            ("change guess: a Tx0 meeting a CoinJoin rule decided", |a| {
                a.change_tx0 ^= true
            }),
            (
                "change guess: an input of unknown script type decided",
                |a| a.script_unknown ^= true,
            ),
            ("change guess: 3 trailing zeros as round decided", |a| {
                a.round_three ^= true
            }),
            ("change guess: 3 trailing zeros as not round decided", |a| {
                a.not_round_three ^= true
            }),
            (
                "change guess: an output equal to the smallest input decided",
                |a| a.optimal_le ^= true,
            ),
        ];
        for (key, f) in changes {
            if rules::change(tx, &alt(f)) != real_change {
                self.hit(key);
            }
        }
        if rules::peel_step(tx, &alt(|a| a.peel_ratio ^= true)) != rules::peel_step(tx, &m) {
            self.hit("peel step: exactly 5 times decided");
        }
        let real_close = rules::channel_close(tx, &m);
        let closes: [Alt; 8] = [
            ("channel close: item 1 decided", |a| a.close_word1 ^= true),
            ("channel close: item 2 decided", |a| a.close_word2 ^= true),
            ("channel close: item 4 decided", |a| a.close_word4 ^= true),
            ("channel close: item 6 decided", |a| a.close_word6 ^= true),
            ("channel close: item 7 decided", |a| a.close_word7 ^= true),
            (
                "channel close: the locktime without the sequence decided",
                |a| a.force_lock ^= true,
            ),
            (
                "channel close: the sequence without the locktime decided",
                |a| a.force_seq ^= true,
            ),
            ("channel close: whitespace other than spaces decided", |a| {
                a.close_spaces ^= true
            }),
        ];
        for (key, f) in closes {
            if rules::channel_close(tx, &alt(f)) != real_close {
                self.hit(key);
            }
        }
        if real_close && let Some(ws) = &tx.inputs[0].witness_script {
            let items = rules::script_items(ws, &m);
            let key = |s: &str| s.len() == 66 && s.bytes().all(|b| b.is_ascii_hexdigit());
            if !(key(items[2]) && key(items[4])) {
                self.hit("channel-close key item not 66 hex characters");
            }
        }
        if let Some(t) = rules::tx0(tx, &m) {
            let premix: HashSet<&Address> = tx
                .outputs
                .iter()
                .filter(|o| o.value == t.premix)
                .filter_map(|o| o.address.as_ref())
                .collect();
            if tx.outputs.iter().any(|o| {
                o.value != t.premix && o.address.as_ref().is_some_and(|a| premix.contains(a))
            }) {
                self.hit("Tx0 premix address shared with another output");
            }
        }
    }

    /// The note of an ordinary transaction's edges (§2 "Flows": "the channel close, else the
    /// verdict's note, else its shape when it has one"): one for a channel close or a shape
    /// followed (a verdict or one-owner rule's note, or the shape), none for a transaction of
    /// the ordinary kind (§3.3), not compared for a Tx0 (the text gives it no shape or verdict).
    fn ordinary_note(&self, tx: &UtxoTx, kind: Kind) -> Option<&'static str> {
        if rules::channel_close(tx, self.m) {
            return Some(NOTE);
        }
        match kind {
            Kind::Shape(_) => Some(NOTE),
            Kind::Ordinary => None,
            Kind::Tx0(_) | Kind::Mined | Kind::CoinJoin(_) => Some(NOTE_ANY),
        }
    }

    /// Step 11.
    fn fwd_ordinary(&mut self, c: Coin, at: &At, tx: &UtxoTx, kind: Kind) {
        let s = tx.txid.clone();
        let high_tx0 = match kind {
            Kind::Tx0(t) if t.high => Some(t),
            _ => None,
        };
        let note = self.ordinary_note(tx, kind);
        let close = rules::channel_close(tx, self.m);
        if close {
            self.hit("channel close (forward)");
        }
        let all_clean = tx
            .inputs
            .iter()
            .all(|i| self.clean_coin(i.prev_txid.as_deref(), i.prev_vout));
        let mixed = c.mixed.clone().or_else(|| {
            if close || !all_clean {
                self.hit("mixed in an ordinary transaction (forward)");
                Some(s.clone())
            } else {
                None
            }
        });
        if mixed.is_none() {
            self.clean_through.insert(s.clone());
        }
        let peel = rules::peel_step(tx, self.m);
        let change = rules::change(tx, self.m);
        if let Some((_, level)) = change {
            self.hit(if level == Confidence::High {
                "change guess High"
            } else {
                "change guess Medium"
            });
        }
        if let Some(g) = rules::change_guess(tx, self.m) {
            if g.1 == Confidence::Low {
                self.hit("change guess Low (unused)");
                // Two signals that agree are at least Medium: two or more at Low conflict.
                if g.2.len() >= 2 {
                    self.hit("change signals in conflict");
                }
            }
            for sig in &g.2 {
                self.hit(match sig {
                    rules::Signal::Reuse => "change signal address reuse",
                    rules::Signal::Script => "change signal script type",
                    rules::Signal::Round => "change signal round payment",
                    rules::Signal::Optimal => "change signal optimal change",
                });
            }
        }
        if peel.is_some() {
            self.hit("peel step (forward)");
            self.peel_steps += 1;
        }
        let parts: Vec<&ct_core::TxOutput> = rules::spendable(tx);
        let weights: Vec<u64> = parts.iter().map(|o| o.value).collect();
        let incs = self.share(&s, &weights, tx.total_in(), c.amount);
        let hop = c.route.hops() + 1;
        let from = (at.address.clone(), c.key());
        let mut premix = 0u64;
        for (o, inc) in parts.iter().zip(incs) {
            if inc == 0 {
                continue;
            }
            if let Some(t) = high_tx0
                && o.value == t.premix
            {
                premix += inc;
                continue;
            }
            let pos = tx.outputs.iter().position(|x| x.index == o.index).unwrap();
            let on_chain = peel == Some(pos);
            let role = match change {
                Some((p, level)) if p == pos => FlowRole::Change {
                    confidence: level,
                    evidence: Vec::new(),
                },
                _ => FlowRole::Payment,
            };
            if on_chain {
                self.hit("peel change queued on the chain");
            }
            self.flow(
                &s,
                hop,
                from.clone(),
                (o.address.clone(), format!("{s}:{}", o.index)),
                mixed.clone(),
                inc,
                role,
                peel.is_some(),
                note,
            );
            let counted = c.route.counted + if on_chain { 0 } else { 1 };
            self.arrive_coin(Coin {
                txid: s.clone(),
                vout: o.index,
                amount: inc,
                route: c.route.then(&s, counted),
                mixed: mixed.clone(),
                peel: on_chain,
            });
        }
        if let Some(t) = high_tx0
            && premix > 0
        {
            self.hit("lead Tx0 (forward)");
            self.flow(
                &s,
                hop,
                from,
                (None, s.clone()),
                mixed.clone(),
                premix,
                FlowRole::Payment,
                false,
                Some(NOTE_ANY),
            );
            let mut path = c.route.path.clone();
            path.push(s.clone());
            self.lead(Part {
                kind: LeadKind::Endpoint,
                title: format!(
                    "Likely entering Whirlpool: {} premix outputs ({} BTC pool)",
                    t.n_premix,
                    rules::pool_btc(t.pool)
                ),
                category: Some(EntityCategory::Mixer),
                address: None,
                via: at.address.clone(),
                txid: s.clone(),
                vout: None,
                mixed,
                amount: premix,
                time: tx.block.as_ref().map(|b| b.time),
                path,
                claim: inference("coinjoin.whirlpool_tx0", Confidence::High),
            });
        }
    }

    // ---- backward ----

    fn arrive_branch(
        &mut self,
        txid: &str,
        out: Out,
        mut route: Route,
        mixed: Option<String>,
        peel: bool,
    ) {
        match self.routes.get(txid).cloned() {
            Some(r) if r.hops() <= route.hops() => {
                if r != route {
                    self.hit("part takes the remembered route");
                }
                route = r;
            }
            Some(_) => {
                self.hit("part brings a shorter route");
                self.routes.insert(txid.to_string(), route.clone());
            }
            None => {
                self.routes.insert(txid.to_string(), route.clone());
            }
        }
        if let Some(b) = self.bq.iter_mut().find(|b| b.txid == txid) {
            *self.cov.entry("part joins a queued branch").or_default() += 1;
            match b.outs.iter_mut().find(|o| o.vout == out.vout) {
                Some(o) => o.amount += out.amount,
                None => b.outs.push(out),
            }
            if b.mixed.is_none() && mixed.is_some() {
                b.mixed = mixed;
            }
            if route.hops() < b.route.hops() {
                b.route = route;
            }
            return;
        }
        self.bq.push(Branch {
            txid: txid.to_string(),
            outs: vec![out],
            route,
            mixed,
            peel,
        });
    }

    fn run_backward(&mut self) {
        loop {
            while !self.bq.is_empty() {
                let sum = |b: &Branch| b.outs.iter().map(|o| o.amount).sum::<u64>();
                let mut best = 0;
                for i in 1..self.bq.len() {
                    let (a, b) = (&self.bq[i], &self.bq[best]);
                    let (sa, sb) = (sum(a), sum(b));
                    if sa > sb || (sa == sb && a.txid < b.txid) {
                        best = i;
                    }
                }
                let b = self.bq.remove(best);
                self.bwd_branch(b);
            }
            if self.bheld.is_empty() {
                break;
            }
            let held = std::mem::take(&mut self.bheld);
            let mut again = false;
            for b in held {
                let r = self.routes.get(&b.txid).cloned();
                match r {
                    Some(r) if r.hops() < b.route.hops() && !self.at_limit(r.counted) => {
                        self.hit("held part queued again by a shorter route");
                        self.hit("held part queued again (backward)");
                        again = true;
                        for o in b.outs {
                            self.arrive_branch(&b.txid, o, r.clone(), b.mixed.clone(), b.peel);
                        }
                    }
                    _ => {
                        for o in &b.outs {
                            let at = self.out_at(&b, o, None);
                            self.unexplored(&at, o.amount, StopReason::HopLimit);
                        }
                    }
                }
            }
            if !again {
                break;
            }
        }
    }

    /// A lead at a branch's traced output.
    fn out_at(&self, b: &Branch, o: &Out, time: Option<u64>) -> At {
        At {
            address: o.address.clone(),
            via: o.address.clone(),
            txid: b.txid.clone(),
            vout: o.vout,
            mixed: b.mixed.clone(),
            time,
            path: b.route.path.clone(),
        }
    }

    fn bwd_branch(&mut self, b: Branch) {
        let sum: u64 = b.outs.iter().map(|o| o.amount).sum();
        // 1. Small.
        if self.small_amount(sum) {
            self.hit("small branch (backward)");
            for o in &b.outs {
                self.below += o.amount;
                self.small.push(SmallBranch {
                    txid: b.txid.clone(),
                    vout: o.vout,
                    address: o.address.clone(),
                    amount: o.amount,
                    hop: b.route.hops() as u32,
                    mixed_in: b.mixed.clone(),
                });
            }
            return;
        }
        // 2. Hop limit.
        if self.at_limit(b.route.counted) {
            self.hit("held at the hop limit");
            self.bheld.push(b);
            return;
        }
        // 3. Fetch.
        if !self.fetched.contains_key(&b.txid) {
            let chain = b.peel && self.chain_left();
            if !chain && self.budget_used() >= self.max_txs {
                self.hit("fetch without the budget");
                for o in &b.outs {
                    let at = self.out_at(&b, o, None);
                    self.unexplored(&at, o.amount, StopReason::Budget);
                }
                return;
            }
            if b.peel && !chain {
                self.hit("peel chain past its allowance");
            }
            if self.sampled.contains_key(&b.txid) {
                self.hit("sampled transaction fetched again");
            }
            if let Err(e) = self.fetch(&b.txid, chain) {
                self.hit("fetch failed");
                for o in &b.outs {
                    let at = self.out_at(&b, o, None);
                    self.unexplored(&at, o.amount, StopReason::Error(e.clone()));
                }
                return;
            }
        } else if b.route.hops() > 0 {
            self.hit("branch transaction already fetched");
        }
        let tx = self.fetched[&b.txid].clone();
        let time = tx.block.as_ref().map(|t| t.time);
        // 4. Inconsistent.
        if !tx.is_coinbase() && tx.total_out() > tx.total_in() {
            self.hit("inconsistent transaction");
            for o in &b.outs {
                let at = self.out_at(&b, o, None);
                self.unexplored(
                    &at,
                    o.amount,
                    StopReason::Error(format!(
                        "transaction {} pays out more than its inputs: inconsistent data",
                        b.txid
                    )),
                );
            }
            return;
        }
        self.boundaries(&tx);
        let kind = rules::kind(&tx, self.m);
        match kind {
            // 5. Newly mined.
            Kind::Mined => {
                self.hit("lead newly mined");
                let height = tx.block.as_ref().map(|b| b.height).unwrap_or(0);
                for o in &b.outs {
                    let at = self.out_at(&b, o, time);
                    self.at_lead(
                        &at,
                        o.amount,
                        LeadKind::Mined,
                        format!("Newly mined coins (block {height})"),
                        None,
                        Claim::Fact,
                    );
                }
            }
            // 6. CoinJoin.
            Kind::CoinJoin(cj) => self.bwd_coinjoin(b, &tx, cj),
            Kind::Shape(sh) => {
                if !self.bwd_service(&b, &tx, sh) {
                    self.bwd_ordinary(b, &tx, kind);
                }
            }
            Kind::Tx0(t) => {
                self.hit(if t.high {
                    "Tx0 High (backward, ordinary)"
                } else {
                    "Tx0 Medium (backward, ordinary)"
                });
                self.bwd_ordinary(b, &tx, kind);
            }
            Kind::Ordinary => self.bwd_ordinary(b, &tx, kind),
        }
    }

    /// An input's address as its share is passed back (§2 backward step 8). `true`: the share
    /// ended there.
    fn bwd_input(&mut self, inp: &ct_core::TxInput, share: u64, at: &At) -> bool {
        let Some(a) = &inp.address else {
            return false;
        };
        if self.start_addrs.contains(a) {
            self.hit("start address passed back unchecked");
            return false;
        }
        if !self.small_amount(share) {
            match self.check(a) {
                Check::Busy(level) => {
                    self.busy_lead(at, share, level);
                    true
                }
                Check::Failed(e) => {
                    self.unexplored(
                        at,
                        share,
                        StopReason::Error(format!("address check failed: {e}")),
                    );
                    true
                }
                Check::Plain => false,
            }
        } else if let Some(level) = self.known_endpoint(a) {
            self.hit("small share to a known endpoint");
            self.busy_lead(at, share, level);
            true
        } else {
            false
        }
    }

    fn input_at(
        &self,
        b: &Branch,
        inp: &ct_core::TxInput,
        mixed: Option<String>,
        time: Option<u64>,
    ) -> At {
        let prev = inp.prev_txid.clone().unwrap_or_default();
        At {
            address: inp.address.clone(),
            via: inp.address.clone(),
            txid: prev.clone(),
            vout: Some(inp.prev_vout),
            mixed,
            time,
            path: b.route.then(&prev, 0).path,
        }
    }

    /// The address of the largest of `outs` (of equal ones the last).
    fn largest_address(outs: &[&Out]) -> Option<Address> {
        let mut best: Option<&Out> = None;
        for o in outs {
            if best.is_none_or(|b| o.amount >= b.amount) {
                best = Some(o);
            }
        }
        best.and_then(|o| o.address.clone())
    }

    /// Step 6.
    fn bwd_coinjoin(&mut self, b: Branch, tx: &UtxoTx, cj: rules::Cj) {
        self.hit(match (cj.kind, cj.level) {
            (rules::CjKind::Whirlpool, _) => "CoinJoin Whirlpool",
            (rules::CjKind::WabiSabi, _) => "CoinJoin WabiSabi",
            (rules::CjKind::Chip, _) => "CoinJoin chip split",
            (rules::CjKind::Generic, Confidence::High) => "CoinJoin generic High",
            (rules::CjKind::Generic, _) => "CoinJoin generic Medium",
        });
        let s = tx.txid.clone();
        let time = tx.block.as_ref().map(|t| t.time);
        let hop = b.route.hops();
        let pairs = rules::coinjoin_change(tx, &cj, self.m);
        let mut others: Vec<&Out> = Vec::new();
        for o in &b.outs {
            let input = o.vout.and_then(|v| {
                let pos = tx.outputs.iter().position(|x| x.index == v)?;
                pairs.iter().position(|p| *p == Some(pos))
            });
            let Some(i) = input else {
                others.push(o);
                continue;
            };
            self.hit("CoinJoin change matched (backward)");
            let inp = tx.inputs[i].clone();
            let prev = inp.prev_txid.clone().unwrap_or_default();
            let mixed = b.mixed.clone().or_else(|| Some(s.clone()));
            self.flow(
                &s,
                hop,
                (inp.address.clone(), format!("{prev}:{}", inp.prev_vout)),
                (o.address.clone(), format!("{s}:{}", o.vout.unwrap())),
                mixed.clone(),
                o.amount,
                FlowRole::Source,
                false,
                Some(NOTE_ANY),
            );
            let at = self.input_at(&b, &inp, mixed.clone(), time);
            if self.bwd_input(&inp, o.amount, &at) {
                continue;
            }
            self.arrive_branch(
                &prev,
                Out {
                    vout: Some(inp.prev_vout),
                    address: inp.address.clone(),
                    amount: o.amount,
                },
                b.route.then(&prev, b.route.counted + 1),
                mixed,
                false,
            );
        }
        let rest: u64 = others.iter().map(|o| o.amount).sum();
        if rest > 0 {
            for o in &others {
                if let Some(v) = o.vout {
                    self.flow(
                        &s,
                        hop,
                        (None, s.clone()),
                        (o.address.clone(), format!("{s}:{v}")),
                        b.mixed.clone(),
                        o.amount,
                        FlowRole::Source,
                        false,
                        Some(NOTE_ANY),
                    );
                }
            }
            self.hit("lead CoinJoin (backward)");
            if others.iter().any(|o| o.vout.is_none()) {
                self.hit("backward CoinJoin at a whole-transaction seed");
            }
            self.lead(Part {
                kind: LeadKind::Endpoint,
                title: format!("Likely came out of {}", cj.kind.name()),
                category: Some(EntityCategory::Mixer),
                address: None,
                via: Self::largest_address(&others),
                txid: s.clone(),
                vout: None,
                mixed: b.mixed.clone(),
                amount: rest,
                time,
                path: b.route.path.clone(),
                claim: inference("coinjoin", cj.level),
            });
        }
    }

    /// Mining pool payout (§3.3): `Some(level)` when it is one.
    fn mining_payout(&mut self, tx: &UtxoTx) -> Option<Confidence> {
        let samples = rules::samples(tx);
        for s in &samples {
            match self.sample(s) {
                Ok(t) if t.is_coinbase() => {}
                Ok(_) => {
                    self.hit("mining sample not newly mined");
                    return None;
                }
                Err(_) => {
                    self.hit("mining sample unreadable");
                    return None;
                }
            }
        }
        if !(samples.len() >= 2 || samples.len() == tx.inputs.len()) {
            self.hit("mining samples too few");
            return None;
        }
        let covered: u128 = tx
            .inputs
            .iter()
            .filter(|i| i.prev_txid.as_ref().is_some_and(|p| samples.contains(p)))
            .map(|i| i.value as u128)
            .sum();
        let pct = covered * 100 / tx.total_in().max(1) as u128;
        if (pct > 50) != (pct >= 50) {
            self.hit("mining payout: exactly 50% decided");
        }
        let high = if self.m.mining_gt {
            pct > 50
        } else {
            pct >= 50
        };
        Some(if high {
            self.hit("mining payout High");
            Confidence::High
        } else {
            self.hit("mining payout Medium");
            Confidence::Medium
        })
    }

    /// Step 7. `true`: the branch ended here.
    fn bwd_service(&mut self, b: &Branch, tx: &UtxoTx, sh: Shape) -> bool {
        let level = sh.level();
        if level < self.stop {
            self.hit("shape below the stop level followed");
            return false;
        }
        let at_start = b.route.hops() == 0;
        if let Shape::Consolidation { .. } = sh {
            let (holds, fail) = self.one_owner(tx);
            if at_start {
                self.hit("shape at the start followed");
                if fail.is_some() {
                    self.hit("start input check failed (backward)");
                    self.start_failed += 1;
                }
                return false;
            }
            if let Some(f) = fail {
                self.hit("sample failure stops the branch");
                let (stop, _) = match f {
                    Fail::Budget => (StopReason::Budget, ()),
                    Fail::Error(e) => (StopReason::Error(e), ()),
                };
                for o in &b.outs {
                    let at = self.out_at(b, o, None);
                    self.unexplored(&at, o.amount, stop.clone());
                }
                return true;
            }
            if holds {
                return false;
            }
        } else if at_start {
            self.hit("batch payout at the start stops");
        }
        let s = tx.txid.clone();
        let mining = match sh {
            Shape::Batch { .. } => self.mining_payout(tx),
            _ => None,
        };
        for o in &b.outs {
            if let Some(v) = o.vout {
                self.flow(
                    &s,
                    b.route.hops(),
                    (None, s.clone()),
                    (o.address.clone(), format!("{s}:{v}")),
                    b.mixed.clone(),
                    o.amount,
                    FlowRole::Source,
                    false,
                    Some(NOTE_ANY),
                );
            }
        }
        let (title, category, claim) = match mining {
            Some(level) => (
                "Likely mining pool payout: newly mined coins".to_string(),
                EntityCategory::MiningPool,
                inference("service.mining_payout", level),
            ),
            None => {
                self.hit(match sh {
                    Shape::Batch { .. } => "lead batch payout (backward)",
                    Shape::Consolidation { recipients, .. } if recipients > 2 => {
                        "lead service spend (backward)"
                    }
                    _ => "lead consolidation (backward)",
                });
                (
                    format!("Likely service: funds sent in a {}", sh.describe()),
                    EntityCategory::UnknownService,
                    inference("service.tx_shape", level),
                )
            }
        };
        let outs: Vec<&Out> = b.outs.iter().collect();
        self.lead(Part {
            kind: LeadKind::Endpoint,
            title,
            category: Some(category),
            address: None,
            via: Self::largest_address(&outs),
            txid: s,
            vout: None,
            mixed: b.mixed.clone(),
            amount: b.outs.iter().map(|o| o.amount).sum(),
            time: tx.block.as_ref().map(|t| t.time),
            path: b.route.path.clone(),
            claim,
        });
        true
    }

    /// Step 8.
    fn bwd_ordinary(&mut self, b: Branch, tx: &UtxoTx, kind: Kind) {
        let s = tx.txid.clone();
        let time = tx.block.as_ref().map(|t| t.time);
        let hop = b.route.hops();
        let note = self.ordinary_note(tx, kind);
        let close = rules::channel_close(tx, self.m);
        if close {
            self.hit("channel close (backward)");
        }
        let whole = b.outs.iter().any(|o| o.vout.is_none());
        let all_traced = whole
            || rules::spendable(tx)
                .iter()
                .filter(|o| o.value > 0)
                .all(|o| b.outs.iter().any(|t| t.vout == Some(o.index)));
        let mixed = b.mixed.clone().or_else(|| {
            if close || !all_traced {
                self.hit("mixed in an ordinary transaction (backward)");
                Some(s.clone())
            } else {
                None
            }
        });
        let peel_back = !whole
            && rules::peel_step(tx, self.m).is_some_and(|c| {
                let v = tx.outputs[c].index;
                b.outs.iter().all(|o| o.vout == Some(v))
            });
        if peel_back {
            self.hit("back along a peel chain");
            self.peel_steps += 1;
        }
        let weights: Vec<u64> = tx.inputs.iter().map(|i| i.value).collect();
        let mut shares = vec![0u64; tx.inputs.len()];
        for o in &b.outs {
            let incs = self.share(&s, &weights, tx.total_in(), o.amount);
            let to = match o.vout {
                Some(v) => (o.address.clone(), format!("{s}:{v}")),
                None => (None, s.clone()),
            };
            for (i, inc) in incs.into_iter().enumerate() {
                if inc == 0 {
                    continue;
                }
                shares[i] += inc;
                let inp = &tx.inputs[i];
                self.flow(
                    &s,
                    hop,
                    (
                        inp.address.clone(),
                        format!(
                            "{}:{}",
                            inp.prev_txid.clone().unwrap_or_default(),
                            inp.prev_vout
                        ),
                    ),
                    to.clone(),
                    mixed.clone(),
                    inc,
                    FlowRole::Source,
                    peel_back,
                    note,
                );
            }
        }
        for (i, share) in shares.into_iter().enumerate() {
            if share == 0 {
                continue;
            }
            let inp = tx.inputs[i].clone();
            let at = self.input_at(&b, &inp, mixed.clone(), time);
            if self.bwd_input(&inp, share, &at) {
                continue;
            }
            let Some(prev) = inp.prev_txid.clone() else {
                continue;
            };
            let counted = b.route.counted + if peel_back { 0 } else { 1 };
            self.arrive_branch(
                &prev,
                Out {
                    vout: Some(inp.prev_vout),
                    address: inp.address.clone(),
                    amount: share,
                },
                b.route.then(&prev, counted),
                mixed.clone(),
                peel_back,
            );
        }
    }
}
