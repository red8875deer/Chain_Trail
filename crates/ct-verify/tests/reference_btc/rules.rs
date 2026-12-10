//! The pure decisions of a Bitcoin trace, written from `docs/TRACING.md` §3 (exact rules)
//! alone: transaction kind, CoinJoin kinds and their change, Whirlpool Tx0, change guess,
//! peel step, channel close, service shapes, busy address, the one-owner samples.
//!
//! Nothing here is taken from `ct-heuristics` or the engine; every rule quotes its section.

use std::collections::{BTreeMap, HashMap, HashSet};

use ct_core::{Address, AddressSummary, Confidence, ScriptType, TxOutput, UtxoTx};

/// The mutations of the reference (ADR-0035 A.8): each turns one documented rule around, so
/// the comparison can show it notices.
#[derive(Debug, Clone, Copy, Default)]
pub struct Muts {
    /// The rounding remainder of a pro-rata split on the largest part instead of fees (§5).
    pub remainder_largest: bool,
    /// Shares of T, not of min(T, W) (§5).
    pub uncapped: bool,
    /// The hop limit one later (`>` for `>=`).
    pub hop_off: bool,
    /// `<=` for `<` at the minimum.
    pub min_le: bool,
    /// A spend at the as-of block treated as later.
    pub asof_strict: bool,
    /// The generic CoinJoin's equal-output count one higher (4 for 3).
    pub cj_threshold: bool,
    /// Change detection without the address-reuse signal.
    pub change_no_reuse: bool,
    /// One more peel-chain step than the allowance.
    pub peel_allowance: bool,
}

impl Muts {
    pub const ALL: [(&'static str, Muts); 8] = [
        (
            "remainder on the largest part",
            Muts {
                remainder_largest: true,
                ..Muts::NONE
            },
        ),
        (
            "uncapped share",
            Muts {
                uncapped: true,
                ..Muts::NONE
            },
        ),
        (
            "hop limit off by one",
            Muts {
                hop_off: true,
                ..Muts::NONE
            },
        ),
        (
            "<= for < at the minimum",
            Muts {
                min_le: true,
                ..Muts::NONE
            },
        ),
        (
            "spend at the as-of block treated as later",
            Muts {
                asof_strict: true,
                ..Muts::NONE
            },
        ),
        (
            "CoinJoin threshold off by one",
            Muts {
                cj_threshold: true,
                ..Muts::NONE
            },
        ),
        (
            "change detection without address reuse",
            Muts {
                change_no_reuse: true,
                ..Muts::NONE
            },
        ),
        (
            "peel-chain allowance off by one",
            Muts {
                peel_allowance: true,
                ..Muts::NONE
            },
        ),
    ];

    pub const NONE: Muts = Muts {
        remainder_largest: false,
        uncapped: false,
        hop_off: false,
        min_le: false,
        asof_strict: false,
        cj_threshold: false,
        change_no_reuse: false,
        peel_allowance: false,
    };
}

/// §3.3 "Exact rules": the outputs that are not OP_RETURN, in output order.
pub fn spendable(tx: &UtxoTx) -> Vec<&TxOutput> {
    tx.outputs
        .iter()
        .filter(|o| o.script_type != ScriptType::OpReturn)
        .collect()
}

/// §3.3: "a value of at least 5,000 sats that is 2ⁿ, 3ⁿ, 2·3ⁿ, 10ⁿ, 2·10ⁿ or 5·10ⁿ".
pub fn standard_denomination(v: u64) -> bool {
    fn power_of(mut v: u64, b: u64) -> bool {
        if v == 0 {
            return false;
        }
        while v.is_multiple_of(b) {
            v /= b;
        }
        v == 1
    }
    v >= 5_000
        && (power_of(v, 2)
            || power_of(v, 3)
            || (v.is_multiple_of(2) && power_of(v / 2, 3))
            || power_of(v, 10)
            || (v.is_multiple_of(2) && power_of(v / 2, 10))
            || (v.is_multiple_of(5) && power_of(v / 5, 10)))
}

/// The value most of `values` have; of equally common values, the larger. With its count.
fn most_common(values: impl Iterator<Item = u64>) -> Option<(u64, usize)> {
    let mut counts: BTreeMap<u64, usize> = BTreeMap::new();
    for v in values {
        *counts.entry(v).or_default() += 1;
    }
    // BTreeMap iterates in increasing value: `>=` keeps the larger of equal counts.
    let mut best: Option<(u64, usize)> = None;
    for (v, n) in counts {
        if best.is_none_or(|(_, bn)| n >= bn) {
            best = Some((v, n));
        }
    }
    best
}

/// §3.3: "an input without an address counts as one of its own".
fn distinct_input_addresses(tx: &UtxoTx) -> usize {
    let set: HashSet<&Address> = tx
        .inputs
        .iter()
        .filter_map(|i| i.address.as_ref())
        .collect();
    set.len() + tx.inputs.iter().filter(|i| i.address.is_none()).count()
}

/// §3.3: "an output without an address is a place of its own".
fn distinct_places<'a>(outs: impl Iterator<Item = &'a TxOutput>) -> usize {
    let mut set = HashSet::new();
    let mut none = 0;
    for o in outs {
        match &o.address {
            Some(a) => {
                set.insert(a);
            }
            None => none += 1,
        }
    }
    set.len() + none
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CjKind {
    Whirlpool,
    WabiSabi,
    Chip,
    Generic,
}

impl CjKind {
    /// §2 exact rules, "‹kind›".
    pub fn name(self) -> &'static str {
        match self {
            CjKind::Whirlpool => "Whirlpool-style CoinJoin",
            CjKind::WabiSabi => "WabiSabi CoinJoin (Wasabi-style)",
            CjKind::Generic => "CoinJoin (equal-output pattern)",
            CjKind::Chip => "chip split (ChipMixer-style)",
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Cj {
    pub kind: CjKind,
    pub level: Confidence,
    pub e: u64,
}

/// §3.3 "Exact rules": the four kinds, tried in order, the first that matches decides.
pub fn coinjoin(tx: &UtxoTx, m: &Muts) -> Option<Cj> {
    let outs = spendable(tx);
    if tx.is_coinbase() || tx.inputs.len() < 2 || outs.len() < 2 {
        return None;
    }
    let (e, count) = most_common(outs.iter().map(|o| o.value))?;
    let n_in = tx.inputs.len();
    let n_out = outs.len();
    let din = distinct_input_addresses(tx);
    let e_outs = || outs.iter().copied().filter(|o| o.value == e);
    // 1. Whirlpool-style.
    if (5..=8).contains(&n_in)
        && n_out == n_in
        && count == n_out
        && din >= 2
        && distinct_places(outs.iter().copied()) == n_out
    {
        return Some(Cj {
            kind: CjKind::Whirlpool,
            level: Confidence::High,
            e,
        });
    }
    // 2. WabiSabi.
    let std = outs
        .iter()
        .filter(|o| standard_denomination(o.value))
        .count();
    if n_in >= 50
        && n_out >= 50
        && std * 2 >= n_out
        && din >= 25
        && distinct_places(outs.iter().copied()) * 10 >= n_out * 9
    {
        return Some(Cj {
            kind: CjKind::WabiSabi,
            level: Confidence::High,
            e,
        });
    }
    // 3. Chip split.
    let chip_value = (0..=13).any(|k| e == 100_000u64 << k);
    if count >= 5
        && chip_value
        && n_out - count <= 1
        && outs
            .iter()
            .filter(|o| o.value != e)
            .all(|o| o.value < e / 10)
        && din >= 2
        && distinct_places(e_outs()) * 10 >= count * 9
    {
        return Some(Cj {
            kind: CjKind::Chip,
            level: Confidence::Medium,
            e,
        });
    }
    // 4. Generic.
    let min_equal = if m.cj_threshold { 4 } else { 3 };
    let mut counts: HashMap<u64, usize> = HashMap::new();
    for o in &outs {
        *counts.entry(o.value).or_default() += 1;
    }
    let mixed: usize = counts.values().filter(|&&n| n >= 2).sum();
    let e_places = distinct_places(e_outs());
    if count >= min_equal
        && e > 0
        && n_in >= count
        && n_in <= 6 * count
        && din >= 2
        && n_out <= 2 * mixed + 1
        && e_places >= 3
        && e_places * 10 >= count * 9
    {
        return Some(Cj {
            kind: CjKind::Generic,
            level: if count >= 5 {
                Confidence::High
            } else {
                Confidence::Medium
            },
            e,
        });
    }
    None
}

/// §3.3 "Change in a CoinJoin", exactly: for each input, the position (in `tx.outputs`) of
/// the output paired with it as its change.
pub fn coinjoin_change(tx: &UtxoTx, cj: &Cj) -> Vec<Option<usize>> {
    let mut pairs = vec![None; tx.inputs.len()];
    if cj.kind != CjKind::Generic {
        return pairs;
    }
    let mut counts: HashMap<u64, usize> = HashMap::new();
    for o in spendable(tx) {
        *counts.entry(o.value).or_default() += 1;
    }
    // "exactly one value is repeated (every other output value is unique)"
    if counts.values().filter(|&&n| n >= 2).count() != 1 {
        return pairs;
    }
    let e = cj.e;
    let tol = (e / 100).max(10_000);
    let candidates: Vec<usize> = tx
        .outputs
        .iter()
        .enumerate()
        .filter(|(_, o)| o.script_type != ScriptType::OpReturn && counts[&o.value] == 1)
        .map(|(p, _)| p)
        .collect();
    let matches: Vec<Vec<usize>> = tx
        .inputs
        .iter()
        .map(|i| {
            if i.value <= e {
                return Vec::new();
            }
            let target = i.value - e;
            candidates
                .iter()
                .copied()
                .filter(|&p| tx.outputs[p].value.abs_diff(target) <= tol)
                .collect()
        })
        .collect();
    let mut listed: HashMap<usize, usize> = HashMap::new();
    for ms in &matches {
        for &p in ms {
            *listed.entry(p).or_default() += 1;
        }
    }
    for (i, ms) in matches.iter().enumerate() {
        if ms.len() == 1 && listed[&ms[0]] == 1 {
            pairs[i] = Some(ms[0]);
        }
    }
    pairs
}

#[derive(Debug, Clone, Copy)]
pub struct Tx0 {
    pub high: bool,
    pub pool: u64,
    pub premix: u64,
    pub n_premix: usize,
}

/// 24 April 2024, 00:00 UTC (§3.3).
const SAMOURAI_SHUT: u64 = 1_713_916_800;

/// §3.3 Whirlpool Tx0, "Exactly".
pub fn tx0(tx: &UtxoTx) -> Option<Tx0> {
    if tx.is_coinbase() || tx.inputs.is_empty() {
        return None;
    }
    let op_returns = tx
        .outputs
        .iter()
        .filter(|o| o.script_type == ScriptType::OpReturn)
        .count();
    if op_returns != 1 {
        return None;
    }
    let others = spendable(tx);
    let (premix, count) = most_common(others.iter().map(|o| o.value))?;
    if count < 2 || others.len() - count > 3 {
        return None;
    }
    let pool = [100_000u64, 1_000_000, 5_000_000, 50_000_000]
        .into_iter()
        .find(|&p| premix > p && premix <= p + p * 5 / 100)?;
    let mut seen = HashSet::new();
    for o in others.iter().filter(|o| o.value == premix) {
        let a = o.address.as_ref()?;
        if !seen.insert(a) {
            return None;
        }
    }
    let fee = tx
        .outputs
        .iter()
        .any(|o| o.value == pool / 20 || o.value == pool / 40);
    let before = tx.block.as_ref().is_some_and(|b| b.time < SAMOURAI_SHUT);
    Some(Tx0 {
        high: fee && before,
        pool,
        premix,
        n_premix: count,
    })
}

/// The pool in BTC without trailing zeros (§2 exact rules, Tx0 title).
pub fn pool_btc(pool: u64) -> String {
    let whole = pool / 100_000_000;
    let frac = pool % 100_000_000;
    if frac == 0 {
        return whole.to_string();
    }
    let f = format!("{frac:08}");
    format!("{whole}.{}", f.trim_end_matches('0'))
}

fn trailing_zeros(mut v: u64) -> u32 {
    if v == 0 {
        return 0;
    }
    let mut n = 0;
    while v.is_multiple_of(10) {
        v /= 10;
        n += 1;
    }
    n
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Signal {
    Reuse,
    Script,
    Round,
    Optimal,
}

/// §3.2 change guess: the output (its position in `tx.outputs`) and level, `None` when no
/// signal fires or the transaction gets no guess. The signals that fired come back too.
pub fn change_guess(tx: &UtxoTx, m: &Muts) -> Option<(usize, Confidence, Vec<Signal>)> {
    if tx.is_coinbase() || coinjoin(tx, m).is_some() {
        return None;
    }
    let outs: Vec<usize> = tx
        .outputs
        .iter()
        .enumerate()
        .filter(|(_, o)| o.script_type != ScriptType::OpReturn)
        .map(|(p, _)| p)
        .collect();
    if outs.len() < 2 {
        return None;
    }
    let mut votes: Vec<(Signal, usize)> = Vec::new();
    let only = |ps: Vec<usize>| (ps.len() == 1).then(|| ps[0]);
    // Address reuse.
    if !m.change_no_reuse {
        let ins: HashSet<&Address> = tx
            .inputs
            .iter()
            .filter_map(|i| i.address.as_ref())
            .collect();
        let hit: Vec<usize> = outs
            .iter()
            .copied()
            .filter(|&p| {
                tx.outputs[p]
                    .address
                    .as_ref()
                    .is_some_and(|a| ins.contains(a))
            })
            .collect();
        if let Some(p) = only(hit) {
            votes.push((Signal::Reuse, p));
        }
    }
    // Script type.
    let first = tx.inputs.first().and_then(|i| i.script_type.clone());
    if let Some(st) = first
        && tx
            .inputs
            .iter()
            .all(|i| i.script_type.as_ref() == Some(&st))
    {
        let hit: Vec<usize> = outs
            .iter()
            .copied()
            .filter(|&p| tx.outputs[p].script_type == st)
            .collect();
        if let Some(p) = only(hit) {
            votes.push((Signal::Script, p));
        }
    }
    // Round payment.
    let not_round: Vec<usize> = outs
        .iter()
        .copied()
        .filter(|&p| trailing_zeros(tx.outputs[p].value) <= 2)
        .collect();
    let round = |p: usize| tx.outputs[p].value > 0 && trailing_zeros(tx.outputs[p].value) >= 4;
    if not_round.len() == 1 && outs.iter().all(|&p| p == not_round[0] || round(p)) {
        votes.push((Signal::Round, not_round[0]));
    }
    // Optimal change.
    if tx.inputs.len() >= 2 {
        let smallest = tx.inputs.iter().map(|i| i.value).min().unwrap_or(0);
        let hit: Vec<usize> = outs
            .iter()
            .copied()
            .filter(|&p| tx.outputs[p].value < smallest)
            .collect();
        if let Some(p) = only(hit) {
            votes.push((Signal::Optimal, p));
        }
    }
    let (_, p) = *votes.first()?;
    let signals: Vec<Signal> = votes.iter().map(|v| v.0).collect();
    if votes.iter().any(|v| v.1 != p) {
        return Some((p, Confidence::Low, signals));
    }
    let has = |s: Signal| signals.contains(&s);
    let level = if has(Signal::Reuse)
        || (has(Signal::Script) && (has(Signal::Round) || has(Signal::Optimal)))
    {
        Confidence::High
    } else if has(Signal::Script) || has(Signal::Round) {
        Confidence::Medium
    } else {
        Confidence::Low
    };
    Some((p, level, signals))
}

/// The change guess used by a trace: Medium or more (§3.2).
pub fn change(tx: &UtxoTx, m: &Muts) -> Option<(usize, Confidence)> {
    change_guess(tx, m)
        .filter(|g| g.1 >= Confidence::Medium)
        .map(|g| (g.0, g.1))
}

/// §3.4 `is_peel_step`, exactly: the change output's position.
pub fn peel_step(tx: &UtxoTx, m: &Muts) -> Option<usize> {
    if tx.inputs.len() > 2 {
        return None;
    }
    let outs: Vec<usize> = tx
        .outputs
        .iter()
        .enumerate()
        .filter(|(_, o)| o.script_type != ScriptType::OpReturn)
        .map(|(p, _)| p)
        .collect();
    if outs.len() != 2 {
        return None;
    }
    let (c, _) = change(tx, m)?;
    let other = if outs[0] == c { outs[1] } else { outs[0] };
    (tx.outputs[c].value as u128 >= 5 * tx.outputs[other].value as u128).then_some(c)
}

/// The items of a witness script as §3.3 "Lightning channels" reads it: "seven items separated
/// by spaces". One or more spaces separate two items; an item is never empty (DISAGREEMENTS.md,
/// Interpretations).
pub fn script_items(ws: &str) -> Vec<&str> {
    ws.split(' ').filter(|s| !s.is_empty()).collect()
}

/// §3.3 Lightning channels, exactly: the first, second, fourth, sixth and seventh of the seven
/// items are exactly those words; "the two ‹key› items (the third and the fifth) are not
/// examined at all, whatever their length or characters".
pub fn channel_close(tx: &UtxoTx) -> bool {
    if tx.inputs.len() != 1 {
        return false;
    }
    let i = &tx.inputs[0];
    let Some(ws) = &i.witness_script else {
        return false;
    };
    let items = script_items(ws);
    let two_of_two = items.len() == 7
        && items[0] == "OP_PUSHNUM_2"
        && items[1] == "OP_PUSHBYTES_33"
        && items[3] == "OP_PUSHBYTES_33"
        && items[5] == "OP_PUSHNUM_2"
        && items[6] == "OP_CHECKMULTISIG";
    if !two_of_two {
        return false;
    }
    let force = tx.locktime >> 24 == 0x20 && i.sequence >> 24 == 0x80;
    force || spendable(tx).len() <= 2
}

#[derive(Debug, Clone, Copy)]
pub enum Shape {
    /// `n` distinct input addresses, `recipients` recipients.
    Consolidation {
        n: usize,
        recipients: usize,
        level: Confidence,
    },
    /// `n` distinct output addresses.
    Batch { n: usize, level: Confidence },
}

impl Shape {
    pub fn level(&self) -> Confidence {
        match self {
            Shape::Consolidation { level, .. } | Shape::Batch { level, .. } => *level,
        }
    }

    /// Backward title's ‹shape› (§2 exact rules).
    pub fn describe(&self) -> String {
        match *self {
            Shape::Consolidation { n, recipients, .. } if recipients > 2 => {
                format!("{n} addresses spent together to {recipients} recipients")
            }
            Shape::Consolidation { n, .. } => format!("consolidation of {n} addresses"),
            Shape::Batch { n, .. } => format!("batch payout to {n} addresses"),
        }
    }
}

/// §3.3a "Exact rules for the shapes".
pub fn shape(tx: &UtxoTx) -> Option<Shape> {
    let outs = spendable(tx);
    let out_addrs: HashSet<&Address> = outs.iter().filter_map(|o| o.address.as_ref()).collect();
    let recipients = out_addrs.len() + outs.iter().filter(|o| o.address.is_none()).count();
    let in_addrs: HashSet<&Address> = tx
        .inputs
        .iter()
        .filter_map(|i| i.address.as_ref())
        .collect();
    let n = in_addrs.len();
    if n >= 20 && (recipients <= 2 || recipients * 5 <= n) {
        return Some(Shape::Consolidation {
            n,
            recipients,
            level: if n >= 50 {
                Confidence::Medium
            } else {
                Confidence::Low
            },
        });
    }
    let n = out_addrs.len();
    if n >= 20 && tx.inputs.len() < n {
        return Some(Shape::Batch {
            n,
            level: if n >= 100 {
                Confidence::High
            } else if n >= 50 {
                Confidence::Medium
            } else {
                Confidence::Low
            },
        });
    }
    None
}

#[derive(Debug, Clone, Copy)]
pub enum Kind {
    Mined,
    Tx0(Tx0),
    CoinJoin(Cj),
    Shape(Shape),
    Ordinary,
}

/// §3.3 "The kind of a transaction is decided once, in this order".
pub fn kind(tx: &UtxoTx, m: &Muts) -> Kind {
    if tx.is_coinbase() {
        return Kind::Mined;
    }
    if let Some(t) = tx0(tx) {
        return Kind::Tx0(t);
    }
    if let Some(c) = coinjoin(tx, m) {
        return Kind::CoinJoin(c);
    }
    if let Some(s) = shape(tx) {
        return Kind::Shape(s);
    }
    Kind::Ordinary
}

/// §3.3a busy address: both counts.
pub fn busy(s: &AddressSummary) -> Option<Confidence> {
    if s.tx_count >= 10_000 && s.spent_outputs >= 1_000 {
        Some(Confidence::High)
    } else if s.tx_count >= 1_000 && s.spent_outputs >= 100 {
        Some(Confidence::Medium)
    } else {
        None
    }
}

/// §3.3a: "the transactions that created its largest inputs (inputs by value, largest first,
/// equal values in input order; up to five distinct transactions)".
pub fn samples(tx: &UtxoTx) -> Vec<String> {
    let mut order: Vec<usize> = (0..tx.inputs.len()).collect();
    order.sort_by(|&a, &b| tx.inputs[b].value.cmp(&tx.inputs[a].value).then(a.cmp(&b)));
    let mut out: Vec<String> = Vec::new();
    for i in order {
        let Some(p) = &tx.inputs[i].prev_txid else {
            continue;
        };
        if !out.contains(p) {
            out.push(p.clone());
        }
        if out.len() == 5 {
            break;
        }
    }
    out
}

/// Post-mix precondition (§3.3a): "at least 5 inputs, at least 80% of them by count at a
/// standard denomination".
pub fn postmix_applies(tx: &UtxoTx) -> bool {
    let n = tx.inputs.len();
    let std = tx
        .inputs
        .iter()
        .filter(|i| standard_denomination(i.value))
        .count();
    n >= 5 && std * 10 >= n * 8
}

/// Regathering precondition (§3.3a): "exactly two outputs that are not OP_RETURN, and exactly
/// one of them a positive multiple of 1,000,000 sats".
pub fn regather_applies(tx: &UtxoTx) -> bool {
    let outs = spendable(tx);
    outs.len() == 2
        && outs
            .iter()
            .filter(|o| o.value > 0 && o.value % 1_000_000 == 0)
            .count()
            == 1
}
