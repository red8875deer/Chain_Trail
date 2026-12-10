//! The pure decisions of a Bitcoin trace, written from `docs/TRACING.md` §3 (exact rules)
//! alone: transaction kind, CoinJoin kinds and their change, Whirlpool Tx0, change guess,
//! peel step, channel close, service shapes, busy address, the one-owner samples.
//!
//! Nothing here is taken from `ct-heuristics` or the engine; every rule quotes its section.

use std::collections::{BTreeMap, HashMap, HashSet};

use ct_core::{Address, AddressSummary, Confidence, ScriptType, TxOutput, UtxoTx};

/// Defines [`Muts`]: one flag per mutation, `NONE`, and `ALL` with each flag alone and its name.
macro_rules! mutations {
    ($( $(#[doc = $doc:literal])* $field:ident => $name:literal, )*) => {
        /// The mutations of the reference (ADR-0035 A.8): each turns one documented rule around
        /// (most at a boundary: one step past it, or a comparison made inclusive), so the
        /// comparison can show it notices.
        #[derive(Debug, Clone, Copy, Default)]
        pub struct Muts {
            $( $(#[doc = $doc])* pub $field: bool, )*
        }

        impl Muts {
            pub const NONE: Muts = Muts { $( $field: false, )* };
            pub const ALL: &'static [(&'static str, Muts)] = &[
                $( ($name, Muts { $field: true, ..Muts::NONE }), )*
            ];
        }
    };
}

mutations! {
    /// The rounding remainder of a pro-rata split on the largest part instead of fees (§5).
    remainder_largest => "remainder on the largest part",
    /// Shares of T, not of min(T, W) (§5).
    uncapped => "uncapped share",
    /// The hop limit one later (`>` for `>=`).
    hop_off => "hop limit off by one",
    /// `<=` for `<` at the minimum.
    min_le => "<= for < at the minimum",
    /// A spend at the as-of block treated as later.
    asof_strict => "spend at the as-of block treated as later",
    /// The generic CoinJoin's equal-output count one higher (4 for 3).
    cj_threshold => "CoinJoin threshold off by one",
    /// Change detection without the address-reuse signal.
    change_no_reuse => "change detection without address reuse",
    /// One more peel-chain step than the allowance.
    peel_allowance => "peel-chain allowance off by one",
    /// §3.3a dormancy: an age of 90 days dormant (`>=` for `>`).
    dormant_ge => "dormancy at exactly 90 days",
    /// §3.3a dormancy: the age in seconds, not whole days rounded down.
    dormant_seconds => "dormancy age not rounded down to days",
    /// §3.3a dormancy: exactly half dormant holds (`>=` for "more than half").
    dormant_half => "dormancy at exactly half",
    /// §3.3a post-mix: one sample read is enough.
    postmix_one => "post-mix with one sample read",
    /// §3.3a post-mix: a Whirlpool Tx0 that meets a CoinJoin kind's rule counts.
    postmix_tx0 => "post-mix counting a Tx0",
    /// §3.3a post-mix: more than 60% (`>` for `>=`).
    postmix_gt => "post-mix above 60%",
    /// §3.3a regathering: the consolidation's own input addresses count as funders.
    regather_own => "regathering counting the consolidation's own addresses",
    /// §3.3a regathering: at least 4 funded (4 for 3).
    regather_four => "regathering needing 4",
    /// §3.3a regathering: at least 2 funded (2 for 3).
    regather_two => "regathering needing 2",
    /// §3.3 WabiSabi: 26 distinct input addresses (26 for 25).
    wabisabi_addrs => "WabiSabi needing 26 input addresses",
    /// §3.3 WabiSabi: more than 90% distinct (`>` for `>=`).
    wabisabi_distinct => "WabiSabi above 90% distinct",
    /// §3.3 Whirlpool-style: the outputs' places not compared.
    whirlpool_places => "Whirlpool without distinct outputs",
    /// §3.3 chip split: at most two other outputs (2 for 1).
    chip_others => "chip split with two other outputs",
    /// §3.3 chip split: another output at e ÷ 10 allowed (`<=` for `<`).
    chip_tenth => "chip split remainder at a tenth",
    /// §3.3 generic: fewer than 6 inputs per equal output (`<` for `<=`).
    generic_per_input => "generic below 6 inputs per equal output",
    /// §3.3 CoinJoin change: only another input whose single match it is blocks an output.
    cj_change_single => "CoinJoin change blocked only by single matches",
    /// §3.4 peel step: the change more than 5 times the payment (`>` for `>=`).
    peel_ratio => "peel step above 5 times",
    /// §3.2: a Tx0 that meets a CoinJoin kind's rule gets a change guess.
    change_tx0 => "change guess on a Tx0 meeting a CoinJoin rule",
    /// §3.2 script type: inputs of unknown type left out instead of ruling it out.
    script_unknown => "script type ignoring unknown inputs",
    /// §3.2 round payment: 3 trailing zeros are round (3 for 4).
    round_three => "round from 3 trailing zeros",
    /// §3.2 round payment: 3 trailing zeros are not round (3 for 2).
    not_round_three => "not round up to 3 trailing zeros",
    /// §3.2 optimal change: an output equal to the smallest input (`<=` for `<`).
    optimal_le => "optimal change at the smallest input",
    /// §3.3 channel close: the first item not compared.
    close_word1 => "channel close without item 1",
    /// §3.3 channel close: the second item not compared.
    close_word2 => "channel close without item 2",
    /// §3.3 channel close: the fourth item not compared.
    close_word4 => "channel close without item 4",
    /// §3.3 channel close: the sixth item not compared.
    close_word6 => "channel close without item 6",
    /// §3.3 channel close: the seventh item not compared.
    close_word7 => "channel close without item 7",
    /// §3.3 force close by the locktime alone.
    force_lock => "force close by the locktime alone",
    /// §3.3 force close by the sequence alone.
    force_seq => "force close by the sequence alone",
    /// §3.3 witness items split at single spaces only (one or more spaces as a separator).
    close_spaces => "witness items split at spaces only",
    /// §3.3a batch payout: as many inputs as output addresses (`<=` for `<`).
    batch_le => "batch payout with as many inputs",
    /// §2 the start: a whole transaction's outputs of 0 sats are seed outputs.
    whole_zero => "whole transaction with 0-sat seed outputs",
    /// §3.3 mining payout: High above 50% (`>` for `>=`).
    mining_gt => "mining payout High above 50%",
    /// §2 the default minimum one sat higher.
    default_min_up => "default minimum one sat higher",
    /// §3.3 Tx0: High at the Samourai shutdown time (`<=` for `<`).
    samourai_le => "Tx0 High at the shutdown time",
    /// §2 the start: a burn traced back with the seed outputs' amount (0), not all outputs'.
    burn_zero => "burn traced back with amount 0",
    /// §2 "Two passes at the end": the last transaction not confirmed on the path named, not
    /// the first.
    unconf_last => "last unconfirmed transaction on the path named",
    /// §2 "Two passes at the end": every transaction not confirmed on the path named, not only
    /// the first (and, for an unconfirmed coin, its own).
    unconf_every => "every unconfirmed transaction on the path named",
    /// §2 "Two passes at the end": an unconfirmed coin's own transaction, the first not
    /// confirmed, named again by the pass (twice, not once).
    own_twice => "unconfirmed coin's own transaction named twice",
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
        && (m.whirlpool_places || distinct_places(outs.iter().copied()) == n_out)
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
    let places = distinct_places(outs.iter().copied());
    if n_in >= 50
        && n_out >= 50
        && std * 2 >= n_out
        && din >= if m.wabisabi_addrs { 26 } else { 25 }
        && if m.wabisabi_distinct {
            places * 10 > n_out * 9
        } else {
            places * 10 >= n_out * 9
        }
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
        && n_out - count <= if m.chip_others { 2 } else { 1 }
        && outs.iter().filter(|o| o.value != e).all(|o| {
            if m.chip_tenth {
                o.value <= e / 10
            } else {
                o.value < e / 10
            }
        })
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
        && if m.generic_per_input {
            n_in < 6 * count
        } else {
            n_in <= 6 * count
        }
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
pub fn coinjoin_change(tx: &UtxoTx, cj: &Cj, m: &Muts) -> Vec<Option<usize>> {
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
    // How many inputs list each output among their matches ("whether or not it was that
    // input's only one").
    let mut listed: HashMap<usize, usize> = HashMap::new();
    for ms in matches
        .iter()
        .filter(|ms| !m.cj_change_single || ms.len() == 1)
    {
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
pub const SAMOURAI_SHUT: u64 = 1_713_916_800;

/// §3.3 Whirlpool Tx0, "Exactly".
pub fn tx0(tx: &UtxoTx, m: &Muts) -> Option<Tx0> {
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
    let before = tx.block.as_ref().is_some_and(|b| {
        if m.samourai_le {
            b.time <= SAMOURAI_SHUT
        } else {
            b.time < SAMOURAI_SHUT
        }
    });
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
    // "a Tx0 that also meets a CoinJoin kind's rule gets no guess"
    let exempt_tx0 = m.change_tx0 && tx0(tx, m).is_some();
    if tx.is_coinbase() || (coinjoin(tx, m).is_some() && !exempt_tx0) {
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
    // Script type: "every input's script type is known and the same".
    let typed: Vec<&ct_core::TxInput> = tx
        .inputs
        .iter()
        .filter(|i| !m.script_unknown || i.script_type.is_some())
        .collect();
    let first = typed.first().and_then(|i| i.script_type.clone());
    if let Some(st) = first
        && typed.iter().all(|i| i.script_type.as_ref() == Some(&st))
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
    let not_round_max = if m.not_round_three { 3 } else { 2 };
    let round_min = if m.round_three { 3 } else { 4 };
    let not_round: Vec<usize> = outs
        .iter()
        .copied()
        .filter(|&p| trailing_zeros(tx.outputs[p].value) <= not_round_max)
        .collect();
    let round =
        |p: usize| tx.outputs[p].value > 0 && trailing_zeros(tx.outputs[p].value) >= round_min;
    if not_round.len() == 1 && outs.iter().all(|&p| p == not_round[0] || round(p)) {
        votes.push((Signal::Round, not_round[0]));
    }
    // Optimal change.
    if tx.inputs.len() >= 2 {
        let smallest = tx.inputs.iter().map(|i| i.value).min().unwrap_or(0);
        let hit: Vec<usize> = outs
            .iter()
            .copied()
            .filter(|&p| {
                if m.optimal_le {
                    tx.outputs[p].value <= smallest
                } else {
                    tx.outputs[p].value < smallest
                }
            })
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
    let (change, pay) = (tx.outputs[c].value as u128, tx.outputs[other].value as u128);
    let peel = if m.peel_ratio {
        change > 5 * pay
    } else {
        change >= 5 * pay
    };
    peel.then_some(c)
}

/// The items of a witness script as §3.3 "Lightning channels" reads it: "separated by runs of
/// whitespace (one or more whitespace characters in a row, as Unicode counts them ... make one
/// separator; whitespace at the start or the end is ignored, so no item is ever empty)".
pub fn script_items<'a>(ws: &'a str, m: &Muts) -> Vec<&'a str> {
    if m.close_spaces {
        ws.split(' ').filter(|s| !s.is_empty()).collect()
    } else {
        ws.split_whitespace().collect()
    }
}

/// §3.3 Lightning channels, exactly: the first, second, fourth, sixth and seventh of the seven
/// items are exactly those words; "the two ‹key› items (the third and the fifth) are not
/// examined at all, whatever their length or characters".
pub fn channel_close(tx: &UtxoTx, m: &Muts) -> bool {
    if tx.inputs.len() != 1 {
        return false;
    }
    let i = &tx.inputs[0];
    let Some(ws) = &i.witness_script else {
        return false;
    };
    let items = script_items(ws, m);
    let two_of_two = items.len() == 7
        && (m.close_word1 || items[0] == "OP_PUSHNUM_2")
        && (m.close_word2 || items[1] == "OP_PUSHBYTES_33")
        && (m.close_word4 || items[3] == "OP_PUSHBYTES_33")
        && (m.close_word6 || items[5] == "OP_PUSHNUM_2")
        && (m.close_word7 || items[6] == "OP_CHECKMULTISIG");
    if !two_of_two {
        return false;
    }
    let (lock, seq) = (tx.locktime >> 24 == 0x20, i.sequence >> 24 == 0x80);
    let force = if m.force_lock {
        lock
    } else if m.force_seq {
        seq
    } else {
        lock && seq
    };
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
pub fn shape(tx: &UtxoTx, m: &Muts) -> Option<Shape> {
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
    let fewer = if m.batch_le {
        tx.inputs.len() <= n
    } else {
        tx.inputs.len() < n
    };
    if n >= 20 && fewer {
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
    if let Some(t) = tx0(tx, m) {
        return Kind::Tx0(t);
    }
    if let Some(c) = coinjoin(tx, m) {
        return Kind::CoinJoin(c);
    }
    if let Some(s) = shape(tx, m) {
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
