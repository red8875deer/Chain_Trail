//! The reference implementation of an account trace (ADR-0035 A.8), written from
//! `docs/TRACING.md` §4.5 (exact rules), §5.1 (allocation arithmetic) and §6 (claims) alone.
//!
//! Input: the seed, the settings and the data the trace read (a recording; for synthetic
//! graphs every history of the graph). Output: the report the trace must give, reduced to the
//! fields TRACING.md makes rules. It imports from `ct-trace` only the seed, settings,
//! recording and report types, and calls no engine function.
//!
//! Section references in comments are to TRACING.md.

#![allow(dead_code)]

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use ct_core::{AccountTx, Address, Asset, Chain, Confidence, EntityCategory, HistoryPage};
use ct_trace::account::testing::AccountRecording;
use ct_trace::account::{AccountSeed, AccountTraceConfig, AllocationRule};
use ct_trace::{Direction, LeadKind, StopReason};

// ---------------------------------------------------------------------------------------------
// Input data
// ---------------------------------------------------------------------------------------------

/// What the reference may read: transactions by hash and history pages by
/// `address|token|cursor` (the recording's own keys), and, for synthetic graphs only, the
/// addresses whose lookups fail with the source's message.
#[derive(Debug, Clone, Default)]
pub struct Data {
    pub chain: Option<Chain>,
    pub txs: BTreeMap<String, AccountTx>,
    pub history: BTreeMap<String, HistoryPage>,
    pub failing: BTreeMap<String, String>,
}

impl Data {
    pub fn from_recording(r: &AccountRecording) -> Data {
        Data {
            chain: r.chain,
            txs: r.txs.clone(),
            history: r.history.clone(),
            failing: BTreeMap::new(),
        }
    }
}

/// The key of a history page (the recording's documented form).
pub fn history_key(address: &Address, token: Option<&Address>, cursor: Option<&str>) -> String {
    format!(
        "{}|{}|{}",
        address,
        token.map(ToString::to_string).unwrap_or_default(),
        cursor.unwrap_or_default()
    )
}

// ---------------------------------------------------------------------------------------------
// Output: the report's rule fields
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RClaim {
    Fact,
    Inference {
        heuristic: String,
        confidence: Confidence,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RLead {
    pub kind: LeadKind,
    pub title: String,
    pub category: Option<EntityCategory>,
    pub address: Option<Address>,
    pub via: Option<Address>,
    pub tx_hash: Option<String>,
    pub asset: Asset,
    pub amount: u128,
    pub seed_equivalent: u128,
    pub certain: u128,
    pub first_time: Option<u64>,
    pub hops: u32,
    pub confidence: Confidence,
    pub claim: RClaim,
    pub path: Vec<String>,
    pub mixed_in: Option<String>,
    /// The claim's evidence where TRACING.md gives it exactly (§6 allocations, §4.5 rule 10
    /// credits); `None` where it does not (busy wallets) or the claim is a fact.
    pub evidence: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RFlow {
    pub tx_hash: String,
    pub hop: u32,
    pub time: Option<u64>,
    pub from: Address,
    pub to: Address,
    pub asset: Asset,
    pub amount: u128,
    pub transfer_amount: u128,
    pub seed_equivalent: u128,
    pub certain: u128,
    /// "payment" or "source".
    pub role: String,
    pub mixed_in: Option<String>,
    pub swap: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RSmall {
    pub tx_hash: String,
    pub from: Address,
    pub to: Address,
    pub asset: Asset,
    pub amount: u128,
    pub seed_equivalent: u128,
    pub hop: u32,
    pub mixed_in: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RStats {
    pub histories: u32,
    pub fees: u128,
    pub below_threshold: u128,
    pub shortfalls: u32,
    pub over_allocated: u128,
    pub budget_exhausted: bool,
    /// Outside the exact rules (§4.5's first paragraph): 0 in every trace they cover (no swap
    /// is recognised with address checks off, no unlisted ether, no address checked).
    pub swaps: u32,
    pub unlisted_placed: u32,
    pub addresses_checked: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RReport {
    pub seed_amount: u128,
    pub min_amount: u128,
    pub seed_from: Address,
    pub seed_transfer_amount: u128,
    pub leads: Vec<RLead>,
    pub flows: Vec<RFlow>,
    pub small_branches: Vec<RSmall>,
    pub stats: RStats,
    /// The rule conserves amounts (all but Poison): the accounting identity holds exactly.
    pub conserves: bool,
}

impl RReport {
    /// §4.5 rule 12: leads + fees + small branches = the traced amount + `over_allocated`.
    pub fn balances(&self) -> bool {
        !self.conserves
            || self.leads.iter().map(|l| l.seed_equivalent).sum::<u128>()
                + self.stats.fees
                + self.stats.below_threshold
                == self.seed_amount + self.stats.over_allocated
    }
}

/// The documented refusals of a seed or its settings (§4.5 rule 1; the minimum: DISAGREEMENTS.md
/// interpretation 1). TRACING.md gives the conditions, not the texts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum SeedRefusal {
    /// "The seed transaction must be confirmed (in a block …)": "a transaction in no block is
    /// refused also without an as-of block" (D2).
    Unconfirmed,
    /// "As of a block, at or below that block": in a block after the as-of block.
    NotConfirmedAsOf,
    /// "… and must have succeeded."
    Failed,
    /// "With none [no seed transfers] the trace is refused."
    NoTransfer,
    /// "The share to follow (more than 0 and at most the sum)."
    Share,
    /// "The one given (at most the traced amount …)."
    Minimum,
}

/// Why the reference gives no report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// A documented refusal of the seed or settings (§4.5 rule 1): the engine must refuse too,
    /// for the same reason.
    Seed(SeedRefusal),
    /// A trace outside the exact rules (§4.5's first paragraph): refused, not guessed.
    OutOfScope(String),
    /// The data lacks something the rules need (a recording made by a different trace).
    Missing(String),
}

// ---------------------------------------------------------------------------------------------
// Mutations (for the mutation tests) and coverage
// ---------------------------------------------------------------------------------------------

/// Deliberate errors the comparison must catch (ADR-0035 A.8).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Mutations {
    /// The remainder of a split (and of an apportioning) on the smallest part.
    pub remainder_smallest: bool,
    /// A traced inflow or outflow not cut to its transfer's amount.
    pub uncapped: bool,
    /// Hop limit off by one: at the limit only past `max_hops`.
    pub hop_off_by_one: bool,
    /// `<=` for `<` at the minimum branch.
    pub min_inclusive: bool,
    /// A movement at the as-of block treated as later.
    pub asof_later: bool,
    /// Busy at `max_history` movements, not more.
    pub busy_off_by_one: bool,
    /// FIFO takes the newest lot.
    pub fifo_newest: bool,
    /// The lower bound ignores other funds (only credits count as other).
    pub bound_ignores_other: bool,
    /// Rule 7: a payment's route from the first of equal largest parts (the rule: the latest).
    pub route_first_of_equal: bool,
    /// §5.1: a product past 128 bits wraps (the rule: exact 256-bit products).
    pub product_wraps: bool,
    /// §5.1: a product past 128 bits is divided first (a ÷ W × w).
    pub product_divides_first: bool,
    /// §5.1 Poison: other funds join the first of equal largest holdings (the rule: the
    /// latest).
    pub poison_first_of_equal: bool,
    /// Rule 5: the second matching pass ignores "of at least the traced inflow's amount".
    pub match_ignores_amount: bool,
    /// Rule 9: an ending key's part of `over_allocated` left at 0.
    pub end_over_zero: bool,
    /// §6: the funds-at-rest mixing point from the first traced inflow (key order), not the
    /// held one with the fewest hops.
    pub rest_mixing_first: bool,
    /// Rule 9 (D1): a recomputed ended key's lead keeps the time it had.
    pub ended_time_kept: bool,
    /// Rule 6 as it read before D3: the forward hop-limit lead keeps the route it was made
    /// with (the rule: at every update, the route of the inflow with the fewest hops among
    /// those it then holds).
    pub hop_route_kept: bool,
    /// Rule 8, the other reading: the funds-at-rest lead's route recomputed at every step the
    /// way it is when the lead is made (the rule: kept even when the inflow it came from no
    /// longer holds anything).
    pub rest_route_recomputed: bool,
    /// Rule 1 before D2: a seed in no block asked to be confirmed only as of a block, and
    /// traced from a stand-in block (height 0, time 0) without one.
    pub unconfirmed_traced: bool,
}

impl Mutations {
    pub fn all() -> Vec<(&'static str, Mutations)> {
        let base = Mutations::default();
        vec![
            (
                "remainder on the smallest part",
                Mutations {
                    remainder_smallest: true,
                    ..base
                },
            ),
            (
                "uncapped share",
                Mutations {
                    uncapped: true,
                    ..base
                },
            ),
            (
                "hop limit off by one",
                Mutations {
                    hop_off_by_one: true,
                    ..base
                },
            ),
            (
                "<= for < at the minimum",
                Mutations {
                    min_inclusive: true,
                    ..base
                },
            ),
            (
                "movement at the as-of block treated as later",
                Mutations {
                    asof_later: true,
                    ..base
                },
            ),
            (
                "busy threshold off by one",
                Mutations {
                    busy_off_by_one: true,
                    ..base
                },
            ),
            (
                "FIFO takes the newest lot",
                Mutations {
                    fifo_newest: true,
                    ..base
                },
            ),
            (
                "lower bound ignores other funds",
                Mutations {
                    bound_ignores_other: true,
                    ..base
                },
            ),
            (
                "payment route from the first of equal largest parts",
                Mutations {
                    route_first_of_equal: true,
                    ..base
                },
            ),
            (
                "products wrap at 128 bits",
                Mutations {
                    product_wraps: true,
                    ..base
                },
            ),
            (
                "wide products divided first",
                Mutations {
                    product_divides_first: true,
                    ..base
                },
            ),
            (
                "Poison: other funds join the first of equal holdings",
                Mutations {
                    poison_first_of_equal: true,
                    ..base
                },
            ),
            (
                "second matching pass ignores the amount",
                Mutations {
                    match_ignores_amount: true,
                    ..base
                },
            ),
            (
                "an ending key's over_allocated part left at 0",
                Mutations {
                    end_over_zero: true,
                    ..base
                },
            ),
            (
                "funds-at-rest mixing point from the first inflow",
                Mutations {
                    rest_mixing_first: true,
                    ..base
                },
            ),
            (
                "a recomputed ended lead keeps its time (D1)",
                Mutations {
                    ended_time_kept: true,
                    ..base
                },
            ),
            (
                "the hop-limit lead keeps the route it was made with (D3)",
                Mutations {
                    hop_route_kept: true,
                    ..base
                },
            ),
            (
                "the funds-at-rest lead's route recomputed at each step",
                Mutations {
                    rest_route_recomputed: true,
                    ..base
                },
            ),
            (
                "an unconfirmed seed traced without an as-of block (D2)",
                Mutations {
                    unconfirmed_traced: true,
                    ..base
                },
            ),
        ]
    }
}

/// Which documented rules a run reached, by name (the coverage tally).
pub type Coverage = BTreeMap<&'static str, u32>;

fn hit(cov: &mut Coverage, rule: &'static str) {
    *cov.entry(rule).or_default() += 1;
}

// ---------------------------------------------------------------------------------------------
// Integer arithmetic (§5.1): exact 256-bit products, rounding down
// ---------------------------------------------------------------------------------------------

fn mul_wide(a: u128, b: u128) -> (u128, u128) {
    let mask = u64::MAX as u128;
    let (a1, a0) = (a >> 64, a & mask);
    let (b1, b0) = (b >> 64, b & mask);
    let p00 = a0 * b0;
    let p01 = a0 * b1;
    let p10 = a1 * b0;
    let p11 = a1 * b1;
    let mid = (p00 >> 64) + (p01 & mask) + (p10 & mask);
    let lo = (p00 & mask) | ((mid & mask) << 64);
    let hi = p11 + (p01 >> 64) + (p10 >> 64) + (mid >> 64);
    (hi, lo)
}

/// floor(a × b ÷ d); the result fits (callers keep it at most max(a, b)).
fn mul_div(a: u128, b: u128, d: u128) -> u128 {
    assert!(d > 0);
    let (hi, lo) = mul_wide(a, b);
    if hi == 0 {
        return lo / d;
    }
    // Long division of the 256-bit (hi, lo) by d, bit by bit.
    let mut rem: u128 = 0;
    let mut q: u128 = 0;
    for i in (0..256).rev() {
        let bit = if i >= 128 {
            (hi >> (i - 128)) & 1
        } else {
            (lo >> i) & 1
        };
        let carry = rem >> 127;
        rem = (rem << 1) | bit;
        if carry == 1 || rem >= d {
            rem = rem.wrapping_sub(d);
            if i < 128 {
                q |= 1 << i;
            }
        }
    }
    q
}

/// What the arithmetic met in the current trace (read and cleared by [`run`]): a product past
/// 128 bits in a split or apportioning over two or more weights above 0, and an apportioning
/// of an amount above 0 over weights that are all 0.
#[derive(Debug, Clone, Copy, Default)]
struct ArithSeen {
    wide: bool,
    all_zero: bool,
}

thread_local! {
    static ARITH: std::cell::Cell<ArithSeen> = const {
        std::cell::Cell::new(ArithSeen {
            wide: false,
            all_zero: false,
        })
    };
}

fn arith_note(f: impl FnOnce(&mut ArithSeen)) {
    ARITH.with(|c| {
        let mut v = c.get();
        f(&mut v);
        c.set(v);
    });
}

/// Each part's floor(a × wᵢ ÷ W), exact (§5.1), or as a mutation computes it. `cap(i)` is what
/// part i may not pass (the mutations keep within it so the replay stays consistent).
fn floor_parts(
    a: u128,
    w: &[u128],
    total: u128,
    m: Mutations,
    cap: impl Fn(usize) -> u128,
) -> Vec<u128> {
    let nonzero = w.iter().filter(|&&x| x > 0).count();
    if nonzero >= 2 && w.iter().any(|&wi| mul_wide(a, wi).0 != 0) {
        arith_note(|s| s.wide = true);
    }
    let mut parts = vec![0u128; w.len()];
    let mut left = a;
    for (i, &wi) in w.iter().enumerate() {
        let (hi, lo) = mul_wide(a, wi);
        let p = if hi != 0 && m.product_wraps {
            (lo / total).min(cap(i)).min(left)
        } else if hi != 0 && m.product_divides_first {
            a / total * wi
        } else {
            mul_div(a, wi, total)
        };
        left -= p.min(left);
        parts[i] = p;
    }
    parts
}

/// §5.1 Split: `a` over weights `w` (a ≤ their total); remainder to the parts in order of
/// weight, largest first (of equal weights the first), none past its weight.
fn split(a: u128, w: &[u128], m: Mutations) -> Vec<u128> {
    let total: u128 = w.iter().sum();
    if total == 0 || a == 0 {
        return vec![0u128; w.len()];
    }
    let mut parts = floor_parts(a, w, total, m, |i| w[i]);
    let mut rem = a.saturating_sub(parts.iter().sum::<u128>());
    let mut order: Vec<usize> = (0..w.len()).collect();
    if m.remainder_smallest {
        order.sort_by(|&x, &y| w[x].cmp(&w[y]).then(x.cmp(&y)));
    } else {
        order.sort_by(|&x, &y| w[y].cmp(&w[x]).then(x.cmp(&y)));
    }
    for i in order {
        if rem == 0 {
            break;
        }
        let take = rem.min(w[i] - parts[i]);
        parts[i] += take;
        rem -= take;
    }
    parts
}

/// §5.1 Apportion: floor parts, the whole remainder to the largest weight (of equal ones the
/// first); every weight 0: all to the first part.
fn apportion(a: u128, w: &[u128], m: Mutations) -> Vec<u128> {
    let mut parts = vec![0u128; w.len()];
    if w.is_empty() {
        return parts;
    }
    let total: u128 = w.iter().sum();
    if total == 0 {
        if a > 0 {
            arith_note(|s| s.all_zero = true);
        }
        parts[0] = a;
        return parts;
    }
    parts = floor_parts(a, w, total, m, |_| a);
    let rem = a.saturating_sub(parts.iter().sum::<u128>());
    let j = if m.remainder_smallest {
        (0..w.len())
            .filter(|&i| w[i] > 0)
            .min_by(|&x, &y| w[x].cmp(&w[y]).then(x.cmp(&y)))
            .unwrap()
    } else {
        (0..w.len())
            .max_by(|&x, &y| w[x].cmp(&w[y]).then(y.cmp(&x)))
            .unwrap()
    };
    parts[j] += rem;
    parts
}

// ---------------------------------------------------------------------------------------------
// The replay (§5.1)
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ev {
    /// An inflow: a traced inflow (its number) or other funds.
    In(Option<usize>, u128),
    /// An outflow (transfer or fee).
    Out(u128),
}

struct Alloc {
    /// Per event: each traced inflow's part (empty for inflows).
    parts: Vec<Vec<u128>>,
    /// Per event: the outflow is mixed under the rule.
    mixed: Vec<bool>,
    /// Some outflow needed a credit.
    credited: bool,
    end: Vec<u128>,
    end_mixed: bool,
    /// Poison: other funds above 0 joined a traced holding while two or more were the largest
    /// (the rule's "of equal ones the latest" decided where they went).
    poison_tie: bool,
}

fn allocate(rule: AllocationRule, evs: &[Ev], n: usize, m: Mutations) -> Alloc {
    let mut out = Alloc {
        parts: Vec::with_capacity(evs.len()),
        mixed: Vec::with_capacity(evs.len()),
        credited: false,
        end: vec![0; n],
        end_mixed: false,
        poison_tie: false,
    };
    match rule {
        AllocationRule::ProRata | AllocationRule::Poison => {
            let poison = rule == AllocationRule::Poison;
            let mut h = vec![0u128; n];
            let mut o: u128 = 0;
            let mut poisoned = false;
            for ev in evs {
                match *ev {
                    Ev::In(Some(i), a) => {
                        if poison && o > 0 {
                            h[i] += o;
                            o = 0;
                            poisoned = true;
                        }
                        h[i] += a;
                        out.parts.push(Vec::new());
                        out.mixed.push(false);
                    }
                    Ev::In(None, a) => {
                        if poison && h.iter().any(|&x| x > 0) {
                            // Joins the largest traced holding (of equal ones the latest).
                            let top = *h.iter().max().unwrap();
                            let tied: Vec<usize> = (0..n).filter(|&x| h[x] == top).collect();
                            if tied.len() > 1 && a > 0 {
                                out.poison_tie = true;
                            }
                            let j = if m.poison_first_of_equal {
                                tied[0]
                            } else {
                                *tied.last().unwrap()
                            };
                            h[j] += a;
                            if a > 0 {
                                poisoned = true;
                            }
                        } else {
                            o += a;
                        }
                        out.parts.push(Vec::new());
                        out.mixed.push(false);
                    }
                    Ev::Out(a) => {
                        let held: u128 = h.iter().sum::<u128>() + o;
                        if a > held {
                            o += a - held;
                            out.credited = true;
                        }
                        let traced_held = h.iter().any(|&x| x > 0);
                        let mixed = (traced_held && o > 0) || (poisoned && traced_held);
                        let mut w = h.clone();
                        w.push(o);
                        let p = split(a, &w, m);
                        for i in 0..n {
                            h[i] -= p[i];
                        }
                        o -= p[n];
                        out.parts.push(p[..n].to_vec());
                        out.mixed.push(mixed);
                    }
                }
            }
            let traced_held = h.iter().any(|&x| x > 0);
            out.end_mixed = (traced_held && o > 0) || (poisoned && traced_held);
            out.end = h;
        }
        AllocationRule::Fifo | AllocationRule::Lifo => {
            let newest = rule == AllocationRule::Lifo || m.fifo_newest;
            let mut lots: VecDeque<(Option<usize>, u128)> = VecDeque::new();
            for ev in evs {
                match *ev {
                    Ev::In(t, a) => {
                        if a > 0 {
                            lots.push_back((t, a));
                        }
                        out.parts.push(Vec::new());
                        out.mixed.push(false);
                    }
                    Ev::Out(a) => {
                        let held: u128 = lots.iter().map(|l| l.1).sum();
                        if a > held {
                            lots.push_front((None, a - held));
                            out.credited = true;
                        }
                        let mixed = lots.iter().any(|l| l.0.is_some() && l.1 > 0)
                            && lots.iter().any(|l| l.0.is_none() && l.1 > 0);
                        let mut p = vec![0u128; n];
                        let mut rest = a;
                        while rest > 0 {
                            let lot = if newest {
                                lots.back_mut()
                            } else {
                                lots.front_mut()
                            }
                            .expect("enough held after the credit");
                            let take = lot.1.min(rest);
                            lot.1 -= take;
                            rest -= take;
                            if let Some(i) = lot.0 {
                                p[i] += take;
                            }
                            if lot.1 == 0 {
                                if newest {
                                    lots.pop_back();
                                } else {
                                    lots.pop_front();
                                }
                            }
                        }
                        out.parts.push(p);
                        out.mixed.push(mixed);
                    }
                }
            }
            for l in &lots {
                if let Some(i) = l.0 {
                    out.end[i] += l.1;
                }
            }
            out.end_mixed = lots.iter().any(|l| l.0.is_some() && l.1 > 0)
                && lots.iter().any(|l| l.0.is_none() && l.1 > 0);
        }
        AllocationRule::Libr => {
            let mut b: u128 = 0;
            let mut h = vec![0u128; n];
            for ev in evs {
                match *ev {
                    Ev::In(t, a) => {
                        b += a;
                        if let Some(i) = t {
                            h[i] += a;
                        }
                        out.parts.push(Vec::new());
                        out.mixed.push(false);
                    }
                    Ev::Out(a) => {
                        if a > b {
                            out.credited = true;
                            b = a;
                        }
                        let t: u128 = h.iter().sum();
                        let mixed = b > t && t > 0;
                        b -= a;
                        let mut p = vec![0u128; n];
                        if t > b {
                            p = split(t - b, &h, m);
                            for i in 0..n {
                                h[i] -= p[i];
                            }
                        }
                        out.parts.push(p);
                        out.mixed.push(mixed);
                    }
                }
            }
            let t: u128 = h.iter().sum();
            out.end_mixed = t > 0 && b > t;
            out.end = h;
        }
    }
    out
}

/// §5.1 lower bound: `sure[i]` is event i's sure part (inflows only). Returns each event's
/// bound (0 for inflows) and the end's bound.
fn lower_bound(evs: &[Ev], sure: &[u128], m: Mutations) -> (Vec<u128>, u128) {
    let (mut s, mut o) = (0u128, 0u128);
    let mut bounds = Vec::with_capacity(evs.len());
    for (i, ev) in evs.iter().enumerate() {
        match *ev {
            Ev::In(_, a) => {
                let sp = sure[i].min(a);
                s += sp;
                if !m.bound_ignores_other {
                    o += a - sp;
                }
                bounds.push(0);
            }
            Ev::Out(a) => {
                if a > s + o {
                    o += a - (s + o);
                }
                bounds.push(a.saturating_sub(o));
                let from_sure = s.min(a);
                s -= from_sure;
                o -= (a - from_sure).min(o);
            }
        }
    }
    (bounds, s)
}

// ---------------------------------------------------------------------------------------------
// Histories (§4.5 rule 2)
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    In,
    Out,
    Fee,
}

#[derive(Debug, Clone)]
struct Mv {
    kind: Kind,
    tx: String,
    block: u64,
    tx_index: u32,
    /// Transfer index (0 for a fee).
    index: u32,
    /// Place in the transaction: index + 1, a fee 0.
    place: u32,
    time: u64,
    /// The other side: sender of an inflow, recipient of an outflow; none for a fee.
    other: Option<Address>,
    amount: u128,
}

/// The order of a history (Ethereum: block, position, place, hash; Tron: block, kind, hash,
/// place), as one comparable tuple.
type Order = (u64, u32, u32, String, u32);

fn order_of(chain: Chain, kind: Kind, block: u64, tx_index: u32, place: u32, tx: &str) -> Order {
    if chain == Chain::Tron {
        let rank = match kind {
            Kind::In => 0,
            Kind::Fee => 1,
            Kind::Out => 2,
        };
        (block, rank, 0, tx.to_string(), place)
    } else {
        (block, tx_index, place, tx.to_string(), 0)
    }
}

fn mv_order(chain: Chain, mv: &Mv) -> Order {
    order_of(chain, mv.kind, mv.block, mv.tx_index, mv.place, &mv.tx)
}

enum Read {
    Ok(Vec<Mv>),
    Busy,
    Failed(String),
}

// ---------------------------------------------------------------------------------------------
// The trace state
// ---------------------------------------------------------------------------------------------

/// A traced inflow (forward) or traced outflow (backward), §4.5 Terms.
#[derive(Debug, Clone)]
struct Traced {
    block: u64,
    tx_index: u32,
    index: u32,
    tx: String,
    other: Address,
    time: u64,
    amount: u128,
    equiv: u128,
    certain: u128,
    hop: u32,
    path: Vec<String>,
    mixed: Option<String>,
    transfer_amount: u128,
    by_lookup: bool,
    /// Backward: what was traced back of it.
    back_a: u128,
    back_e: u128,
    back_c: u128,
}

impl Traced {
    fn target_order(&self) -> (u64, u32, u32, String, String) {
        (
            self.block,
            self.tx_index,
            self.index + 1,
            self.tx.clone(),
            self.other.to_string(),
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ending {
    Budget,
    Error,
    Busy,
    Zero,
    HopLimit,
}

#[derive(Debug, Clone, Default)]
struct Rec {
    sa: u128,
    se: u128,
    sc: u128,
}

type OutKey = (u64, u32, u32, String, Option<Address>);

struct Key {
    addr: Address,
    pending: u128,
    traced: Vec<Traced>,
    hist: Option<Vec<Mv>>,
    stepped: bool,
    ended: Option<(Ending, usize)>,
    rest: Option<usize>,
    hop_lead: Option<usize>,
    recs: Vec<(OutKey, Rec)>,
    over: u128,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Class {
    Rest,
    NotFollowed,
    Busy,
    Burned,
    Issued,
    Credit,
}

#[derive(Debug, Clone)]
struct LeadState {
    class: Class,
    kind: LeadKind,
    title: String,
    address: Address,
    via: Option<Address>,
    tx: Option<String>,
    time: Option<u64>,
    hops: u32,
    path: Vec<String>,
    amount: u128,
    equiv: u128,
    certain: u128,
    mixed: Option<String>,
    /// A credit lead's evidence (§4.5 rule 10).
    credit_evidence: Option<&'static str>,
}

/// Whether a lead has a traced inflow's (or outflow's) route: hop count, path, transaction,
/// other side and time (§4.5 Terms).
fn same_route(l: &LeadState, r: &Traced) -> bool {
    l.hops == r.hop
        && l.path == r.path
        && l.tx.as_ref() == Some(&r.tx)
        && l.via.as_ref() == Some(&r.other)
        && l.time == Some(r.time)
}

/// Gives a lead a traced inflow's (or outflow's) route (§4.5 Terms: all five).
fn take_route(l: &mut LeadState, r: &Traced) {
    l.via = Some(r.other.clone());
    l.tx = Some(r.tx.clone());
    l.time = Some(r.time);
    l.hops = r.hop;
    l.path = r.path.clone();
}

/// §4.5 rule 10: the evidence of a credit part's lead and of a lead for a traced outflow the
/// sender's history lacks.
const CREDIT_PART_EVIDENCE: &str =
    "credited without a transfer the history shows (rewards, withdrawals or other credits)";
const CREDIT_NO_OUTFLOW_EVIDENCE: &str = "the transfer is not in the sender's history";

struct Trace<'a> {
    data: &'a Data,
    cfg: &'a AccountTraceConfig,
    m: Mutations,
    cov: &'a mut Coverage,
    chain: Chain,
    asset: Asset,
    token: Option<Address>,
    seed_addr: Address,
    forward: bool,
    min: u128,
    keys: Vec<Key>,
    index: BTreeMap<Address, usize>,
    leads: Vec<LeadState>,
    flows: Vec<RFlow>,
    small: Vec<RSmall>,
    histories: u32,
    steps: u64,
    fees: u128,
    below: u128,
    shortfalls: u32,
    budget_exhausted: bool,
}

fn zero_address(chain: Chain) -> Address {
    match chain {
        Chain::Tron => Address::parse(Chain::Tron, "T9yD14Nj9j7xAB4dbGeiX9h8unkKHxuWwb").unwrap(),
        c => Address::parse(c, "0x0000000000000000000000000000000000000000").unwrap(),
    }
}

fn rule_name(r: AllocationRule) -> &'static str {
    match r {
        AllocationRule::ProRata => "pro-rata",
        AllocationRule::Fifo => "fifo",
        AllocationRule::Lifo => "lifo",
        AllocationRule::Libr => "libr",
        AllocationRule::Poison => "poison",
    }
}

/// Computes the report the trace must give.
pub fn run(
    seed: &AccountSeed,
    cfg: &AccountTraceConfig,
    data: &Data,
    m: Mutations,
    cov: &mut Coverage,
) -> Result<RReport, Refusal> {
    // §4.5: the exact rules cover labels off and address checks off on Ethereum and Tron.
    let chain = data.chain.unwrap_or(Chain::Ethereum);
    if !matches!(chain, Chain::Ethereum | Chain::Tron) {
        return Err(Refusal::OutOfScope(format!("chain {chain:?}")));
    }
    if cfg.check_addresses {
        return Err(Refusal::OutOfScope("address checks on".into()));
    }
    let tx = data
        .txs
        .get(&seed.tx_hash)
        .ok_or_else(|| Refusal::Missing(format!("transaction {}", seed.tx_hash)))?;
    if tx.internal_unlisted {
        return Err(Refusal::OutOfScope("ether the source does not list".into()));
    }
    ARITH.with(|c| c.set(ArithSeen::default()));
    // Rule 1: the seed, its conditions in rule 1's order: confirmed (in a block; as of a
    // block, at or below it), then succeeded.
    let block = match tx.block.clone() {
        Some(b) => b,
        // The mutation (rule 1 before D2): confirmation asked only as of a block.
        None if m.unconfirmed_traced && cfg.as_of_height.is_none() => ct_core::BlockRef {
            height: 0,
            hash: String::new(),
            time: 0,
        },
        None => {
            hit(cov, "seed.refused");
            if cfg.as_of_height.is_none() {
                // "A transaction in no block is refused also without an as-of block" (D2).
                hit(cov, "seed.unconfirmed_without_as_of");
            }
            return Err(Refusal::Seed(SeedRefusal::Unconfirmed));
        }
    };
    if let Some(h) = cfg.as_of_height
        && block.height > h
    {
        hit(cov, "seed.refused");
        return Err(Refusal::Seed(SeedRefusal::NotConfirmedAsOf));
    }
    if !tx.success {
        hit(cov, "seed.refused");
        return Err(Refusal::Seed(SeedRefusal::Failed));
    }
    if tx
        .transfers
        .iter()
        .any(|t| t.to == seed.to && t.from == seed.to && t.asset.contract == seed.token)
    {
        hit(cov, "seed.self_transfer");
    }
    if tx
        .transfers
        .iter()
        .any(|t| t.to == seed.to && t.asset.contract != seed.token)
    {
        hit(cov, "seed.other_assets");
    }
    let seeds: Vec<&ct_core::Transfer> = tx
        .transfers
        .iter()
        .filter(|t| t.to == seed.to && t.from != seed.to && t.asset.contract == seed.token)
        .collect();
    if seeds.is_empty() {
        hit(cov, "seed.no_transfer");
        return Err(Refusal::Seed(SeedRefusal::NoTransfer));
    }
    let sum: u128 = seeds.iter().map(|t| t.amount.raw).sum();
    let traced = match cfg.seed_share {
        Some(s) if s == 0 || s > sum => {
            hit(
                cov,
                if s == 0 {
                    "seed.share_zero"
                } else {
                    "seed.share_above"
                },
            );
            return Err(Refusal::Seed(SeedRefusal::Share));
        }
        Some(s) => {
            hit(cov, "seed.share");
            s
        }
        None => sum,
    };
    let min = match cfg.min_amount {
        Some(x) if x > traced => {
            hit(cov, "seed.refused");
            return Err(Refusal::Seed(SeedRefusal::Minimum));
        }
        Some(x) => x.max(1),
        None => (traced / 1000).max(1),
    };
    let asset = seeds[0].asset.clone();
    let forward = cfg.direction == Direction::Forward;
    let mut t = Trace {
        data,
        cfg,
        m,
        cov,
        chain,
        asset,
        token: seed.token.clone(),
        seed_addr: seed.to.clone(),
        forward,
        min,
        keys: Vec::new(),
        index: BTreeMap::new(),
        leads: Vec::new(),
        flows: Vec::new(),
        small: Vec::new(),
        histories: 0,
        steps: 0,
        fees: 0,
        below: 0,
        shortfalls: 0,
        budget_exhausted: false,
    };
    hit(
        t.cov,
        if forward {
            "direction.forward"
        } else {
            "direction.backward"
        },
    );
    hit(
        t.cov,
        match cfg.rule {
            AllocationRule::ProRata => "rule.pro_rata",
            AllocationRule::Fifo => "rule.fifo",
            AllocationRule::Lifo => "rule.lifo",
            AllocationRule::Libr => "rule.libr",
            AllocationRule::Poison => "rule.poison",
        },
    );
    if seeds.len() > 1 {
        hit(t.cov, "seed.several_transfers");
    }
    if cfg.mixed_in.is_some() {
        hit(t.cov, "seed.mixed_in");
    }
    let amounts: Vec<u128> = seeds.iter().map(|t| t.amount.raw).collect();
    let shares = apportion(traced, &amounts, m);
    for (s, share) in seeds.iter().zip(shares) {
        if share == 0 {
            hit(t.cov, "seed.zero_share");
            continue;
        }
        let item = Traced {
            block: block.height,
            tx_index: tx.tx_index,
            index: s.index,
            tx: tx.hash.clone(),
            other: if forward {
                s.from.clone()
            } else {
                seed.to.clone()
            },
            time: block.time,
            amount: share,
            equiv: share,
            certain: if cfg.mixed_in.is_some() { 0 } else { share },
            hop: 0,
            path: vec![tx.hash.clone()],
            mixed: cfg.mixed_in.clone(),
            transfer_amount: s.amount.raw,
            by_lookup: true,
            back_a: 0,
            back_e: 0,
            back_c: 0,
        };
        let at = if forward {
            seed.to.clone()
        } else {
            s.from.clone()
        };
        t.reach(&at, item);
    }
    t.work()?;
    let seen = ARITH.with(|c| c.get());
    if seen.wide {
        hit(t.cov, "split.wide");
    }
    if seen.all_zero {
        hit(t.cov, "apportion.all_zero");
    }
    let stats = RStats {
        histories: t.histories,
        fees: t.fees,
        below_threshold: t.below,
        shortfalls: t.shortfalls,
        over_allocated: t.keys.iter().map(|k| k.over).sum(),
        budget_exhausted: t.budget_exhausted,
        ..RStats::default()
    };
    let leads = t.finish();
    Ok(RReport {
        seed_amount: traced,
        min_amount: min,
        seed_from: seeds[0].from.clone(),
        seed_transfer_amount: sum,
        leads,
        flows: t.flows,
        small_branches: t.small,
        stats,
        conserves: cfg.rule != AllocationRule::Poison,
    })
}

impl Trace<'_> {
    fn at_limit(&self, hop: u32) -> bool {
        if self.m.hop_off_by_one {
            hop > self.cfg.max_hops
        } else {
            hop >= self.cfg.max_hops
        }
    }

    fn is_small(&self, e: u128) -> bool {
        if self.m.min_inclusive {
            e <= self.min
        } else {
            e < self.min
        }
    }

    fn after_as_of(&self, block: u64) -> bool {
        match self.cfg.as_of_height {
            Some(h) if self.m.asof_later => block >= h,
            Some(h) => block > h,
            None => false,
        }
    }

    fn cap(&self, v: u128, cap: u128) -> u128 {
        if self.m.uncapped { v } else { v.min(cap) }
    }

    // -- reaching keys (§4.5 Terms, "Reaching a key again"; rule 3 pending) --

    fn key(&mut self, addr: &Address) -> usize {
        if let Some(&k) = self.index.get(addr) {
            return k;
        }
        self.keys.push(Key {
            addr: addr.clone(),
            pending: 0,
            traced: Vec::new(),
            hist: None,
            stepped: false,
            ended: None,
            rest: None,
            hop_lead: None,
            recs: Vec::new(),
            over: 0,
        });
        self.index.insert(addr.clone(), self.keys.len() - 1);
        self.keys.len() - 1
    }

    fn reach(&mut self, addr: &Address, mut item: Traced) {
        let k = self.key(addr);
        if item.amount > item.transfer_amount {
            hit(self.cov, "cap.transfer");
        }
        item.amount = self.cap(item.amount, item.transfer_amount);
        item.certain = item.certain.min(item.amount);
        self.keys[k].pending += item.equiv.max(1);
        let same_exact = |x: &Traced| {
            x.tx == item.tx
                && x.block == item.block
                && x.index == item.index
                && x.other == item.other
        };
        let same_cross = |x: &Traced| {
            x.by_lookup != item.by_lookup
                && x.tx == item.tx
                && x.block == item.block
                && x.other == item.other
                && x.transfer_amount == item.transfer_amount
        };
        // Forward: key order; backward: target order (the list is kept in it).
        let found = self.keys[k]
            .traced
            .iter()
            .position(same_exact)
            .or_else(|| self.keys[k].traced.iter().position(same_cross));
        if let Some(j) = found {
            hit(self.cov, "transfer.joined");
            if self.keys[k].traced[j].index != item.index {
                hit(self.cov, "transfer.joined_renumbered");
            }
            let uncapped = self.m.uncapped;
            let x = &mut self.keys[k].traced[j];
            let sum = x.amount + item.amount;
            if sum > x.transfer_amount {
                hit(self.cov, "cap.transfer");
            }
            x.amount = if uncapped {
                sum
            } else {
                sum.min(x.transfer_amount)
            };
            x.certain = (x.certain + item.certain).min(x.amount);
            x.equiv += item.equiv;
            if item.hop < x.hop {
                x.hop = item.hop;
                x.path = item.path;
            }
            if x.mixed.is_none() {
                x.mixed = item.mixed;
            }
            return;
        }
        if !self.keys[k].traced.is_empty() {
            hit(self.cov, "key.reached_twice");
        }
        if self.forward {
            self.keys[k].traced.push(item);
        } else {
            let o = item.target_order();
            let pos = self.keys[k]
                .traced
                .iter()
                .position(|x| x.target_order() > o)
                .unwrap_or(self.keys[k].traced.len());
            self.keys[k].traced.insert(pos, item);
        }
    }

    // -- order of work and budgets (rule 3) --

    fn work(&mut self) -> Result<(), Refusal> {
        let budget = self.cfg.max_addresses as u64 * 8;
        loop {
            let mut best: Option<usize> = None;
            let mut tie = false;
            for (i, k) in self.keys.iter().enumerate() {
                if k.pending == 0 {
                    continue;
                }
                match best {
                    None => best = Some(i),
                    Some(b) => {
                        let p = self.keys[b].pending;
                        if k.pending > p {
                            best = Some(i);
                            tie = false;
                        } else if k.pending == p {
                            best = Some(i);
                            tie = true;
                        }
                    }
                }
            }
            let Some(k) = best else { break };
            if tie {
                hit(self.cov, "work.tie");
            }
            self.keys[k].pending = 0;
            if self.steps >= budget {
                if self.keys[k].ended.is_some() {
                    hit(self.cov, "budget.steps_ended_key");
                    self.recompute(k);
                } else {
                    hit(self.cov, "budget.steps");
                    self.end(
                        k,
                        Ending::Budget,
                        "Not followed: budget used up".into(),
                        None,
                    );
                    self.budget_exhausted = true;
                }
                continue;
            }
            self.steps += 1;
            self.step(k)?;
        }
        if !self.forward {
            self.backward_hop_leads();
        }
        Ok(())
    }

    fn step(&mut self, k: usize) -> Result<(), Refusal> {
        // Rule 4 / 10 step 1.
        if self.keys[k].ended.is_some() {
            self.recompute(k);
            return Ok(());
        }
        // Step 2: the zero address, at the first step only.
        let first = !self.keys[k].stepped;
        self.keys[k].stepped = true;
        if first && self.keys[k].addr == zero_address(self.chain) {
            let sym = self.asset.symbol.clone();
            if self.forward {
                hit(self.cov, "zero.destroyed");
                self.end(
                    k,
                    Ending::Zero,
                    format!("Destroyed: {sym} sent to the zero address (burned)"),
                    None,
                );
            } else {
                hit(self.cov, "zero.issued");
                self.end(k, Ending::Zero, format!("Newly issued {sym}"), None);
            }
            return Ok(());
        }
        // Step 3: everything at the hop limit.
        let all_at_limit = self.keys[k].traced.iter().all(|x| self.at_limit(x.hop));
        if all_at_limit {
            if self.forward {
                hit(self.cov, "hop.only_step");
                self.update_hop_lead(k);
            } else {
                hit(self.cov, "hop.backward_ended");
                self.end(
                    k,
                    Ending::HopLimit,
                    "Not followed: hop limit reached".into(),
                    None,
                );
            }
            return Ok(());
        }
        // Step 4: the history.
        if self.keys[k].hist.is_none() {
            if self.histories >= self.cfg.max_addresses {
                hit(self.cov, "budget.histories");
                self.end(
                    k,
                    Ending::Budget,
                    "Not followed: budget used up".into(),
                    None,
                );
                self.budget_exhausted = true;
                return Ok(());
            }
            self.histories += 1;
            let addr = self.keys[k].addr.clone();
            match self.read(&addr)? {
                Read::Failed(msg) => {
                    hit(self.cov, "data_error");
                    self.end(
                        k,
                        Ending::Error,
                        format!("Not followed: data error ({msg})"),
                        Some(msg),
                    );
                    return Ok(());
                }
                Read::Busy => {
                    if self.forward && addr == self.seed_addr {
                        hit(self.cov, "busy.seed_forward");
                        let msg = format!(
                            "the address has more than {} movements of {}; raise the history limit",
                            self.cfg.max_history, self.asset.symbol
                        );
                        self.end(
                            k,
                            Ending::Error,
                            format!("Not followed: data error ({msg})"),
                            Some(msg),
                        );
                    } else {
                        if self.forward {
                            hit(self.cov, "busy.address");
                        } else if self.keys[k].traced.iter().any(|x| x.by_lookup) {
                            hit(self.cov, "busy.seed_backward");
                        } else {
                            hit(self.cov, "busy.address");
                        }
                        self.end(k, Ending::Busy, "Likely service (busy wallet)".into(), None);
                    }
                    return Ok(());
                }
                Read::Ok(h) => self.keys[k].hist = Some(h),
            }
        }
        if self.forward {
            self.forward_replay(k);
        } else {
            self.backward_replay(k);
        }
        Ok(())
    }

    /// Rule 2: reads an address's history of the asset, oldest first.
    fn read(&mut self, addr: &Address) -> Result<Read, Refusal> {
        if let Some(msg) = self.data.failing.get(addr.as_str()) {
            return Ok(Read::Failed(msg.clone()));
        }
        let mut cursor: Option<String> = None;
        let mut seen: BTreeSet<String> = BTreeSet::new();
        let mut kept: Vec<Mv> = Vec::new();
        loop {
            let key = history_key(addr, self.token.as_ref(), cursor.as_deref());
            let page = self
                .data
                .history
                .get(&key)
                .ok_or_else(|| Refusal::Missing(format!("history page {key}")))?;
            if !page.unlisted.is_empty() {
                return Err(Refusal::OutOfScope("ether the source does not list".into()));
            }
            if !page.unaddressed.is_empty() {
                return Err(Refusal::OutOfScope(
                    "TRX moved through a Bancor exchange".into(),
                ));
            }
            let mut later = false;
            for x in &page.transfers {
                if self.after_as_of(x.block_height) {
                    later = true;
                    hit(self.cov, "asof.after");
                    continue;
                }
                if x.from == x.to || (&x.from != addr && &x.to != addr) {
                    continue;
                }
                if self.cfg.as_of_height == Some(x.block_height) {
                    hit(self.cov, "asof.at");
                }
                let inflow = &x.to == addr;
                kept.push(Mv {
                    kind: if inflow { Kind::In } else { Kind::Out },
                    tx: x.tx_hash.clone(),
                    block: x.block_height,
                    tx_index: x.tx_index,
                    index: x.index,
                    place: x.index + 1,
                    time: x.time,
                    other: Some(if inflow { x.from.clone() } else { x.to.clone() }),
                    amount: x.amount.raw,
                });
            }
            if self.token.is_none() {
                for f in &page.fees {
                    if self.after_as_of(f.block_height) {
                        later = true;
                        hit(self.cov, "asof.after");
                        continue;
                    }
                    if f.amount == 0 || &f.payer != addr {
                        continue;
                    }
                    if self.cfg.as_of_height == Some(f.block_height) {
                        hit(self.cov, "asof.at");
                    }
                    kept.push(Mv {
                        kind: Kind::Fee,
                        tx: f.tx_hash.clone(),
                        block: f.block_height,
                        tx_index: f.tx_index,
                        index: 0,
                        place: 0,
                        time: f.time,
                        other: None,
                        amount: f.amount,
                    });
                }
            }
            let busy = if self.m.busy_off_by_one {
                kept.len() >= self.cfg.max_history as usize
            } else {
                kept.len() > self.cfg.max_history as usize
            };
            if busy {
                return Ok(Read::Busy);
            }
            if later {
                break;
            }
            match &page.next {
                None => break,
                Some(c) => {
                    if !seen.insert(c.clone()) {
                        return Err(Refusal::OutOfScope(
                            "a page cursor given twice (data error text not documented)".into(),
                        ));
                    }
                    cursor = Some(c.clone());
                }
            }
        }
        let chain = self.chain;
        kept.sort_by_key(|mv| mv_order(chain, mv));
        self.history_coverage(&kept);
        Ok(Read::Ok(kept))
    }

    fn history_coverage(&mut self, h: &[Mv]) {
        for w in h.windows(2) {
            let (a, b) = (&w[0], &w[1]);
            if a.block != b.block || a.tx == b.tx {
                continue;
            }
            match self.chain {
                Chain::Tron => {
                    if a.index == b.index && a.kind != Kind::Fee && b.kind != Kind::Fee {
                        hit(self.cov, "tron.shared_index");
                    }
                }
                _ => {
                    if self.token.is_none() && a.tx_index != b.tx_index {
                        hit(self.cov, "ethereum.native_positions");
                    }
                    if self.token.is_some() && a.tx_index == 0 && b.tx_index == 0 {
                        hit(self.cov, "ethereum.token_log_index");
                    }
                }
            }
        }
        if self.chain == Chain::Tron {
            let blocks: BTreeSet<u64> = h.iter().map(|x| x.block).collect();
            for b in blocks {
                let ins = h.iter().any(|x| x.block == b && x.kind == Kind::In);
                let outs = h.iter().any(|x| x.block == b && x.kind != Kind::In);
                if ins && outs {
                    hit(self.cov, "tron.block_order");
                }
            }
        }
        if self.token.is_none() && h.iter().any(|x| x.kind == Kind::Fee) {
            hit(self.cov, "fees.in_history");
        }
    }

    // -- forward (rules 5 to 8) --

    fn forward_replay(&mut self, k: usize) {
        let chain = self.chain;
        let hist = self.keys[k].hist.clone().expect("read");
        let active: Vec<usize> = (0..self.keys[k].traced.len())
            .filter(|&i| !self.at_limit(self.keys[k].traced[i].hop))
            .collect();
        let tr: Vec<Traced> = active
            .iter()
            .map(|&i| self.keys[k].traced[i].clone())
            .collect();
        // Rule 5: matching.
        let mut mv_match: Vec<Option<usize>> = vec![None; hist.len()];
        let mut in_match: Vec<Option<usize>> = vec![None; tr.len()];
        for (ai, t) in tr.iter().enumerate() {
            if let Some(m) = (0..hist.len()).find(|&m| {
                let mv = &hist[m];
                mv.kind == Kind::In
                    && mv_match[m].is_none()
                    && mv.tx == t.tx
                    && mv.block == t.block
                    && mv.index == t.index
                    && mv.other.as_ref() == Some(&t.other)
            }) {
                mv_match[m] = Some(ai);
                in_match[ai] = Some(m);
            }
        }
        for (ai, t) in tr.iter().enumerate() {
            if in_match[ai].is_some() {
                continue;
            }
            let candidate = |m: usize| {
                let mv = &hist[m];
                mv.kind == Kind::In
                    && mv_match[m].is_none()
                    && mv.tx == t.tx
                    && mv.other.as_ref() == Some(&t.other)
            };
            let ignore_amount = self.m.match_ignores_amount;
            let found = (0..hist.len())
                .find(|&m| candidate(m) && (ignore_amount || hist[m].amount >= t.amount));
            if found != (0..hist.len()).find(|&m| candidate(m)) {
                // "Of at least the traced inflow's amount" decided the match.
                hit(self.cov, "match.amount_decides");
            }
            if let Some(m) = found {
                mv_match[m] = Some(ai);
                in_match[ai] = Some(m);
                hit(self.cov, "match.second_pass");
                if t.by_lookup {
                    hit(self.cov, "seed.renumbered");
                }
            }
        }
        // The slots: each history movement (a matched inflow: its traced part, then the rest).
        struct Slot {
            ev: Ev,
            mv: Option<usize>,
            traced: Option<usize>,
            order: Order,
        }
        let mut slots: Vec<Slot> = Vec::new();
        for (mi, mv) in hist.iter().enumerate() {
            let order = mv_order(chain, mv);
            match mv.kind {
                Kind::In => {
                    if let Some(ai) = mv_match[mi] {
                        let part = tr[ai].amount.min(mv.amount);
                        slots.push(Slot {
                            ev: Ev::In(Some(ai), part),
                            mv: Some(mi),
                            traced: Some(ai),
                            order: order.clone(),
                        });
                        if mv.amount > part {
                            slots.push(Slot {
                                ev: Ev::In(None, mv.amount - part),
                                mv: Some(mi),
                                traced: None,
                                order,
                            });
                        }
                    } else {
                        slots.push(Slot {
                            ev: Ev::In(None, mv.amount),
                            mv: Some(mi),
                            traced: None,
                            order,
                        });
                    }
                }
                Kind::Out | Kind::Fee => slots.push(Slot {
                    ev: Ev::Out(mv.amount),
                    mv: Some(mi),
                    traced: None,
                    order,
                }),
            }
        }
        // Unmatched traced inflows: at their own position, after what orders the same.
        for (ai, t) in tr.iter().enumerate() {
            if in_match[ai].is_some() {
                continue;
            }
            hit(self.cov, "match.unmatched_added");
            let order = order_of(chain, Kind::In, t.block, t.tx_index, t.index + 1, &t.tx);
            let pos = slots
                .iter()
                .rposition(|s| s.order <= order)
                .map_or(0, |p| p + 1);
            slots.insert(
                pos,
                Slot {
                    ev: Ev::In(Some(ai), t.amount),
                    mv: None,
                    traced: Some(ai),
                    order,
                },
            );
        }
        // Route order (Terms): a traced part goes right after the last movement of an
        // earlier transaction of its route, where that is later.
        let mut anchor: Vec<Option<usize>> = vec![None; slots.len()];
        for (si, s) in slots.iter().enumerate() {
            let Some(ai) = s.traced else { continue };
            let t = &tr[ai];
            let on_path: BTreeSet<&String> = t.path.iter().filter(|p| **p != t.tx).collect();
            if on_path.is_empty() {
                continue;
            }
            let last = (0..slots.len())
                .rev()
                .find(|&j| slots[j].mv.is_some_and(|mi| on_path.contains(&hist[mi].tx)));
            if let Some(j) = last
                && j > si
            {
                anchor[si] = slots[j].mv;
            }
        }
        let mut order: Vec<usize> = Vec::with_capacity(slots.len());
        for si in 0..slots.len() {
            if anchor[si].is_none() {
                order.push(si);
            }
            if let Some(mi) = slots[si].mv {
                let last_of_mv = slots[si + 1..].iter().all(|s| s.mv != Some(mi));
                if last_of_mv {
                    for (sj, a) in anchor.iter().enumerate() {
                        if *a == Some(mi) {
                            order.push(sj);
                        }
                    }
                }
            }
        }
        if anchor.iter().any(Option::is_some) {
            hit(self.cov, "route.order_forward");
        }
        let evs: Vec<Ev> = order.iter().map(|&si| slots[si].ev).collect();
        let ev_mv: Vec<Option<usize>> = order.iter().map(|&si| slots[si].mv).collect();
        let sure: Vec<u128> = order
            .iter()
            .map(|&si| match slots[si].ev {
                Ev::In(Some(ai), a) => tr[ai].certain.min(a),
                _ => 0,
            })
            .collect();
        let n = tr.len();
        let al = allocate(self.cfg.rule, &evs, n, self.m);
        if al.poison_tie {
            hit(self.cov, "poison.equal_holdings");
        }
        let (bounds, end_bound) = lower_bound(&evs, &sure, self.m);
        if al.credited {
            hit(self.cov, "credit.forward");
            self.shortfalls += 1;
        }
        // Rule 7: each traced inflow's equivalent over its parts, then what it holds.
        let mut eq_at: Vec<Vec<u128>> = vec![vec![0; n]; evs.len()];
        let mut eq_end: Vec<u128> = vec![0; n];
        for ai in 0..n {
            let mut idx: Vec<usize> = Vec::new();
            let mut w: Vec<u128> = Vec::new();
            for (ei, p) in al.parts.iter().enumerate() {
                if matches!(evs[ei], Ev::Out(_)) && p[ai] > 0 {
                    idx.push(ei);
                    w.push(p[ai]);
                }
            }
            w.push(al.end[ai]);
            let e = apportion(tr[ai].equiv, &w, self.m);
            for (j, &ei) in idx.iter().enumerate() {
                eq_at[ei][ai] = e[j];
            }
            eq_end[ai] = e[idx.len()];
        }
        let addr = self.keys[k].addr.clone();
        let mut now_e: BTreeMap<OutKey, u128> = BTreeMap::new();
        for ei in 0..evs.len() {
            let Ev::Out(_) = evs[ei] else { continue };
            let a: u128 = al.parts[ei].iter().sum();
            if a == 0 {
                continue;
            }
            let mv = hist[ev_mv[ei].expect("an outflow is a movement")].clone();
            let e: u128 = eq_at[ei].iter().sum();
            let okey: OutKey = (
                mv.block,
                mv.tx_index,
                mv.place,
                mv.tx.clone(),
                mv.other.clone(),
            );
            now_e.insert(okey.clone(), e);
            let ri = match self.keys[k].recs.iter().position(|r| r.0 == okey) {
                Some(i) => i,
                None => {
                    self.keys[k].recs.push((okey, Rec::default()));
                    self.keys[k].recs.len() - 1
                }
            };
            let rec = self.keys[k].recs[ri].1.clone();
            let da = a.saturating_sub(rec.sa);
            let de = e.saturating_sub(rec.se);
            if da == 0 && de == 0 {
                continue;
            }
            if rec.sa > 0 || rec.se > 0 {
                hit(self.cov, "increase.later_step");
            }
            let sure_part = a.min(bounds[ei]);
            let dc = sure_part.saturating_sub(rec.sc).min(da);
            {
                let r = &mut self.keys[k].recs[ri].1;
                r.sa = r.sa.max(a);
                r.se = r.se.max(e);
                r.sc += dc;
            }
            // The inflow with the largest part (of equal ones the latest in key order).
            let top = *al.parts[ei].iter().max().unwrap();
            let tied: Vec<usize> = (0..n).filter(|&x| al.parts[ei][x] == top).collect();
            let (first, latest) = (tied[0], *tied.last().unwrap());
            if tr[first].hop != tr[latest].hop || tr[first].path != tr[latest].path {
                hit(self.cov, "route.equal_largest");
            }
            let big = if self.m.route_first_of_equal {
                first
            } else {
                latest
            };
            let hop = tr[big].hop + 1;
            let mut path = tr[big].path.clone();
            if path.last() != Some(&mv.tx) {
                path.push(mv.tx.clone());
            }
            // §6 payment mixing point.
            let mixed = (0..n)
                .filter(|&ai| al.parts[ei][ai] > 0)
                .find_map(|ai| tr[ai].mixed.clone())
                .or_else(|| (al.mixed[ei] || sure_part < a).then(|| mv.tx.clone()));
            if mixed.is_some() && dc == da && da > 0 {
                hit(self.cov, "dust.fact_flow");
            }
            if dc < da {
                hit(self.cov, "bound.uncovered");
            }
            match mv.kind {
                Kind::Fee => {
                    hit(self.cov, "fees.traced");
                    self.fees += de;
                }
                _ => {
                    let to = mv.other.clone().expect("a recipient");
                    if self.is_small(de) {
                        hit(self.cov, "min.small_forward");
                        self.below += de;
                        self.small.push(RSmall {
                            tx_hash: mv.tx.clone(),
                            from: addr.clone(),
                            to,
                            asset: self.asset.clone(),
                            amount: da,
                            seed_equivalent: de,
                            hop,
                            mixed_in: mixed,
                        });
                    } else {
                        if de == self.min {
                            hit(self.cov, "min.equal");
                        }
                        self.flows.push(RFlow {
                            tx_hash: mv.tx.clone(),
                            hop,
                            time: Some(mv.time),
                            from: addr.clone(),
                            to: to.clone(),
                            asset: self.asset.clone(),
                            amount: da,
                            transfer_amount: mv.amount,
                            seed_equivalent: de,
                            certain: dc,
                            role: "payment".into(),
                            mixed_in: mixed.clone(),
                            swap: false,
                        });
                        let item = Traced {
                            block: mv.block,
                            tx_index: mv.tx_index,
                            index: mv.index,
                            tx: mv.tx.clone(),
                            other: addr.clone(),
                            time: mv.time,
                            amount: da,
                            equiv: de,
                            certain: dc,
                            hop,
                            path,
                            mixed,
                            transfer_amount: mv.amount,
                            by_lookup: false,
                            back_a: 0,
                            back_e: 0,
                            back_c: 0,
                        };
                        self.reach(&to, item);
                    }
                }
            }
        }
        // Rule 7: the key's part of over_allocated.
        let over: u128 = self.keys[k]
            .recs
            .iter()
            .filter(|(_, r)| r.sa > 0 || r.se > 0)
            .map(|(ok, r)| r.se.saturating_sub(*now_e.get(ok).unwrap_or(&0)))
            .sum();
        if over > 0 {
            hit(self.cov, "over_allocated");
        }
        self.keys[k].over = over;
        // Rule 8: funds at rest.
        let held_a: u128 = al.end.iter().sum();
        let held_e: u128 = eq_end.iter().sum();
        let held_c = end_bound.min(held_a);
        let any_mixed = al.end_mixed
            || evs
                .iter()
                .enumerate()
                .any(|(ei, ev)| matches!(ev, Ev::Out(_)) && al.mixed[ei]);
        // The held inflow with the fewest hops (of equal ones the first), else the first.
        let held_route = (0..n)
            .filter(|&ai| al.end[ai] > 0)
            .min_by(|&x, &y| tr[x].hop.cmp(&tr[y].hop).then(x.cmp(&y)));
        let route_of = held_route.or(if n > 0 { Some(0) } else { None });
        let mix_from = if self.m.rest_mixing_first {
            if n > 0 { Some(0) } else { None }
        } else {
            route_of
        };
        let held_mixing = (0..n)
            .filter(|&ai| al.end[ai] > 0)
            .find_map(|ai| tr[ai].mixed.clone());
        let own_mixing = (held_mixing.is_none() && (any_mixed || held_c < held_a))
            .then(|| mix_from.map(|ai| tr[ai].tx.clone()))
            .flatten();
        let mixing = held_mixing.or(own_mixing.clone());
        let takes_mixing = match self.keys[k].rest {
            None => held_a > 0 || held_e > 0,
            Some(id) => self.leads[id].mixed.is_none(),
        };
        if takes_mixing && own_mixing.is_some() {
            if route_of.is_some_and(|ai| tr[ai].tx != tr[0].tx) {
                // The fewest hops, not the first inflow, named the mixing point.
                hit(self.cov, "rest.mixing_fewest_hops");
            }
            if held_route.is_none() {
                hit(self.cov, "rest.none_held");
            }
        }
        match self.keys[k].rest {
            None => {
                if held_a > 0 || held_e > 0 {
                    if held_route.is_none() {
                        hit(self.cov, "rest.none_held");
                    }
                    let r = &tr[route_of.expect("an inflow")];
                    let title = match self.cfg.as_of_height {
                        Some(h) => format!("Funds at rest (still held as of block {h})"),
                        None => "Funds at rest (still held)".to_string(),
                    };
                    let id = self.new_lead(LeadState {
                        class: Class::Rest,
                        kind: LeadKind::AtRest,
                        title,
                        address: addr.clone(),
                        via: Some(r.other.clone()),
                        tx: Some(r.tx.clone()),
                        time: Some(r.time),
                        hops: r.hop,
                        path: r.path.clone(),
                        amount: held_a,
                        equiv: held_e,
                        certain: held_c,
                        mixed: mixing,
                        credit_evidence: None,
                    });
                    self.keys[k].rest = Some(id);
                }
            }
            Some(id) => {
                // Rule 8: later steps keep its route, even when the inflow it came from holds
                // nothing now (that inflow's funds stay in what every replay here pools).
                let made_now = route_of.map(|ai| &tr[ai]);
                if (held_a > 0 || held_e > 0)
                    && let Some(r) = made_now
                    && !same_route(&self.leads[id], r)
                {
                    hit(self.cov, "rest.route_kept");
                }
                let recompute = self.m.rest_route_recomputed;
                let l = &mut self.leads[id];
                if recompute && let Some(r) = made_now {
                    take_route(l, r);
                }
                l.amount = held_a;
                l.equiv = held_e;
                l.certain = held_c;
                if l.mixed.is_none() {
                    l.mixed = mixing;
                }
            }
        }
        self.update_hop_lead(k);
    }

    /// Rule 6: the key's hop-limit lead holds exactly its traced inflows at the limit; when it
    /// is made and at every update its route is that of the one with the fewest hops among
    /// them (of equal ones the first in key order), so that it never names a transfer whose
    /// funds were followed; holding none, it keeps the route it had. Its mixing point is the
    /// first one's that has one, kept once it has one (§6).
    fn update_hop_lead(&mut self, k: usize) {
        let at: Vec<usize> = (0..self.keys[k].traced.len())
            .filter(|&i| self.at_limit(self.keys[k].traced[i].hop))
            .collect();
        let tr = &self.keys[k].traced;
        let a: u128 = at.iter().map(|&i| tr[i].amount).sum();
        let e: u128 = at.iter().map(|&i| tr[i].equiv).sum();
        let c: u128 = at.iter().map(|&i| tr[i].certain).sum();
        let mixing = at.iter().find_map(|&i| tr[i].mixed.clone());
        let fewest = at
            .iter()
            .copied()
            .min_by(|&x, &y| tr[x].hop.cmp(&tr[y].hop).then(x.cmp(&y)))
            .map(|r| tr[r].clone());
        match self.keys[k].hop_lead {
            Some(id) => {
                if a == 0 && e == 0 && self.leads[id].equiv > 0 {
                    hit(self.cov, "hop.lead_dropped");
                }
                if let Some(r) = &fewest
                    && !same_route(&self.leads[id], r)
                {
                    // The route it had is no longer that of its fewest-hops inflow: it takes
                    // the route of one it still holds (D3).
                    hit(self.cov, "hop.lead_route_retaken");
                }
                let retake = !self.m.hop_route_kept;
                let l = &mut self.leads[id];
                if retake && let Some(r) = &fewest {
                    take_route(l, r);
                }
                l.amount = a;
                l.equiv = e;
                l.certain = c;
                if l.mixed.is_none() {
                    l.mixed = mixing;
                }
            }
            None => {
                if at.is_empty() {
                    return;
                }
                hit(self.cov, "hop.forward_lead");
                let r = fewest.expect("an inflow at the limit");
                let addr = self.keys[k].addr.clone();
                let id = self.new_lead(LeadState {
                    class: Class::NotFollowed,
                    kind: LeadKind::Unexplored {
                        stop: StopReason::HopLimit,
                    },
                    title: "Not followed: hop limit reached".into(),
                    address: addr,
                    via: Some(r.other.clone()),
                    tx: Some(r.tx.clone()),
                    time: Some(r.time),
                    hops: r.hop,
                    path: r.path.clone(),
                    amount: a,
                    equiv: e,
                    certain: c,
                    mixed: mixing,
                    credit_evidence: None,
                });
                self.keys[k].hop_lead = Some(id);
            }
        }
    }

    // -- backward (rule 10) --

    fn backward_replay(&mut self, k: usize) {
        let chain = self.chain;
        let hist = self.keys[k].hist.clone().expect("read");
        // Sources: every incoming transfer, numbered in history order.
        let mut src_of: Vec<Option<usize>> = vec![None; hist.len()];
        let mut n = 0;
        for (mi, mv) in hist.iter().enumerate() {
            if mv.kind == Kind::In {
                src_of[mi] = Some(n);
                n += 1;
            }
        }
        let ev_of = |mi: usize| -> Ev {
            match hist[mi].kind {
                Kind::In => Ev::In(src_of[mi], hist[mi].amount),
                _ => Ev::Out(hist[mi].amount),
            }
        };
        let shared_order: Vec<usize> = (0..hist.len()).collect();
        let shared_evs: Vec<Ev> = shared_order.iter().map(|&mi| ev_of(mi)).collect();
        let shared = allocate(self.cfg.rule, &shared_evs, n, self.m);
        if shared.poison_tie {
            hit(self.cov, "poison.equal_holdings");
        }
        let addr = self.keys[k].addr.clone();
        let count = self.keys[k].traced.len();
        for ti in 0..count {
            let t = self.keys[k].traced[ti].clone();
            if self.at_limit(t.hop) {
                continue;
            }
            // Its outflow.
            let out_mi = (0..hist.len())
                .find(|&mi| {
                    let mv = &hist[mi];
                    mv.kind == Kind::Out
                        && mv.tx == t.tx
                        && mv.block == t.block
                        && mv.index == t.index
                        && mv.other.as_ref() == Some(&t.other)
                })
                .or_else(|| {
                    (0..hist.len()).find(|&mi| {
                        let mv = &hist[mi];
                        mv.kind == Kind::Out && mv.tx == t.tx && mv.other.as_ref() == Some(&t.other)
                    })
                });
            if let Some(mi) = out_mi
                && (hist[mi].index != t.index || hist[mi].block != t.block)
            {
                hit(self.cov, "match.second_pass");
                if t.by_lookup {
                    hit(self.cov, "seed.renumbered");
                }
            }
            let (da, de, dc) = match out_mi {
                Some(mi) => {
                    let oa = hist[mi].amount;
                    let da = t.amount.min(oa).saturating_sub(t.back_a.min(oa));
                    let de = t.equiv.saturating_sub(t.back_e);
                    let dc = t.certain.min(oa).saturating_sub(t.back_c).min(da);
                    (da, de, dc)
                }
                None => {
                    let da = t.amount.saturating_sub(t.back_a);
                    let de = t.equiv.saturating_sub(t.back_e);
                    let dc = t.certain.saturating_sub(t.back_c).min(da);
                    (da, de, dc)
                }
            };
            if da == 0 && de == 0 {
                continue;
            }
            {
                let x = &mut self.keys[k].traced[ti];
                x.back_a = x.amount;
                x.back_e = x.equiv;
                x.back_c += dc;
            }
            let Some(out_mi) = out_mi else {
                hit(self.cov, "credit.backward_no_outflow");
                self.credit_lead(k, &t, da, de, false);
                continue;
            };
            let out = hist[out_mi].clone();
            // Route order: incoming transfers before it, of an earlier transaction of its route.
            let on_path: BTreeSet<&String> = t.path.iter().filter(|p| **p != t.tx).collect();
            let moved: Vec<usize> = (0..out_mi)
                .filter(|&mi| hist[mi].kind == Kind::In && on_path.contains(&hist[mi].tx))
                .collect();
            let own_order: Vec<usize>;
            let own_alloc;
            let (ord, al): (&Vec<usize>, &Alloc) = if moved.is_empty() {
                (&shared_order, &shared)
            } else {
                hit(self.cov, "route.order_backward");
                let mut o: Vec<usize> = Vec::new();
                for mi in 0..hist.len() {
                    if moved.contains(&mi) {
                        continue;
                    }
                    o.push(mi);
                    if mi == out_mi {
                        o.extend(moved.iter().copied());
                    }
                }
                own_order = o;
                let evs: Vec<Ev> = own_order.iter().map(|&mi| ev_of(mi)).collect();
                own_alloc = allocate(self.cfg.rule, &evs, n, self.m);
                if own_alloc.poison_tie {
                    hit(self.cov, "poison.equal_holdings");
                }
                (&own_order, &own_alloc)
            };
            let evs: Vec<Ev> = ord.iter().map(|&mi| ev_of(mi)).collect();
            let oe = ord.iter().position(|&mi| mi == out_mi).unwrap();
            let src_parts = al.parts[oe].clone();
            let paid: u128 = src_parts.iter().sum();
            let credit = out.amount - paid;
            let mut w = src_parts.clone();
            w.push(credit);
            let pa = split(da, &w, self.m);
            let pe = apportion(de, &w, self.m);
            let sources_paying = src_parts.iter().filter(|&&p| p > 0).count();
            // Each source, in source order.
            for (mi, mv) in hist.iter().enumerate() {
                let Some(j) = src_of[mi] else { continue };
                let (aj, ej) = (pa[j], pe[j]);
                if aj == 0 && ej == 0 {
                    continue;
                }
                // least: the bound with only this source sure, in the same replay.
                let sure: Vec<u128> = ord
                    .iter()
                    .map(|&x| if x == mi { hist[x].amount } else { 0 })
                    .collect();
                let (bounds, _) = lower_bound(&evs, &sure, self.m);
                let least = bounds[oe];
                let cj = (dc + least).saturating_sub(out.amount).min(aj);
                if cj < aj {
                    hit(self.cov, "bound.uncovered");
                }
                let hop = t.hop + 1;
                let mut path = t.path.clone();
                if path.last() != Some(&mv.tx) {
                    path.push(mv.tx.clone());
                }
                let mixed = t.mixed.clone().or_else(|| {
                    (al.mixed[oe] || sources_paying > 1 || cj < aj).then(|| t.tx.clone())
                });
                if mixed.is_some() && cj == aj && aj > 0 {
                    hit(self.cov, "dust.fact_flow");
                }
                let from = mv.other.clone().expect("a sender");
                if self.is_small(ej) {
                    hit(self.cov, "min.small_backward");
                    self.below += ej;
                    self.small.push(RSmall {
                        tx_hash: mv.tx.clone(),
                        from,
                        to: addr.clone(),
                        asset: self.asset.clone(),
                        amount: aj,
                        seed_equivalent: ej,
                        hop,
                        mixed_in: mixed,
                    });
                } else {
                    if ej == self.min {
                        hit(self.cov, "min.equal");
                    }
                    self.flows.push(RFlow {
                        tx_hash: mv.tx.clone(),
                        hop,
                        time: Some(mv.time),
                        from: from.clone(),
                        to: addr.clone(),
                        asset: self.asset.clone(),
                        amount: aj,
                        transfer_amount: mv.amount,
                        seed_equivalent: ej,
                        certain: cj,
                        role: "source".into(),
                        mixed_in: mixed.clone(),
                        swap: false,
                    });
                    let item = Traced {
                        block: mv.block,
                        tx_index: mv.tx_index,
                        index: mv.index,
                        tx: mv.tx.clone(),
                        other: addr.clone(),
                        time: mv.time,
                        amount: aj,
                        equiv: ej,
                        certain: cj,
                        hop,
                        path,
                        mixed,
                        transfer_amount: mv.amount,
                        by_lookup: false,
                        back_a: 0,
                        back_e: 0,
                        back_c: 0,
                    };
                    self.reach(&from, item);
                }
            }
            let _ = chain;
            let (an, en) = (pa[n], pe[n]);
            if an > 0 || en > 0 {
                hit(self.cov, "credit.backward_part");
                self.credit_lead(k, &t, an, en, true);
                self.shortfalls += 1;
            }
        }
    }

    fn credit_lead(&mut self, k: usize, t: &Traced, a: u128, e: u128, part: bool) {
        let addr = self.keys[k].addr.clone();
        self.new_lead(LeadState {
            class: Class::Credit,
            kind: LeadKind::Mined,
            title: "Credited without a transfer".into(),
            address: addr,
            via: Some(t.other.clone()),
            tx: Some(t.tx.clone()),
            time: Some(t.time),
            hops: t.hop,
            path: t.path.clone(),
            amount: a,
            equiv: e,
            certain: 0,
            mixed: t.mixed.clone(),
            credit_evidence: Some(if part {
                CREDIT_PART_EVIDENCE
            } else {
                CREDIT_NO_OUTFLOW_EVIDENCE
            }),
        });
    }

    /// Rule 10's end: keys that did not end, with traced outflows at the hop limit.
    fn backward_hop_leads(&mut self) {
        for k in 0..self.keys.len() {
            if self.keys[k].ended.is_some() {
                continue;
            }
            let at: Vec<usize> = (0..self.keys[k].traced.len())
                .filter(|&i| self.at_limit(self.keys[k].traced[i].hop))
                .collect();
            if at.is_empty() {
                continue;
            }
            hit(self.cov, "hop.backward_end_lead");
            let tr = &self.keys[k].traced;
            let a: u128 = at.iter().map(|&i| tr[i].amount).sum();
            let e: u128 = at.iter().map(|&i| tr[i].equiv).sum();
            let c: u128 = at.iter().map(|&i| tr[i].certain).sum();
            let mixing = at.iter().find_map(|&i| tr[i].mixed.clone());
            let r = at
                .iter()
                .copied()
                .min_by(|&x, &y| tr[x].hop.cmp(&tr[y].hop).then(x.cmp(&y)))
                .unwrap();
            let r = tr[r].clone();
            let addr = self.keys[k].addr.clone();
            self.new_lead(LeadState {
                class: Class::NotFollowed,
                kind: LeadKind::Unexplored {
                    stop: StopReason::HopLimit,
                },
                title: "Not followed: hop limit reached".into(),
                address: addr,
                via: Some(r.other.clone()),
                tx: Some(r.tx.clone()),
                time: Some(r.time),
                hops: r.hop,
                path: r.path.clone(),
                amount: a,
                equiv: e,
                certain: c,
                mixed: mixing,
                credit_evidence: None,
            });
        }
    }

    // -- ending a key (rule 9) --

    fn end_amounts(&self, k: usize) -> (u128, u128, u128, u128) {
        let key = &self.keys[k];
        let tot_a: u128 = key.traced.iter().map(|x| x.amount).sum();
        let tot_e: u128 = key.traced.iter().map(|x| x.equiv).sum();
        let tot_c: u128 = key.traced.iter().map(|x| x.certain).sum();
        let (sent_a, sent_e) = if self.forward {
            (
                key.recs.iter().map(|r| r.1.sa).sum::<u128>(),
                key.recs.iter().map(|r| r.1.se).sum::<u128>(),
            )
        } else {
            (
                key.traced.iter().map(|x| x.back_a).sum::<u128>(),
                key.traced.iter().map(|x| x.back_e).sum::<u128>(),
            )
        };
        let (rest_a, rest_e) = key
            .rest
            .map_or((0, 0), |id| (self.leads[id].amount, self.leads[id].equiv));
        let a = tot_a.saturating_sub(sent_a + rest_a);
        let e = tot_e.saturating_sub(sent_e + rest_e);
        let c = tot_c.saturating_sub(sent_a + rest_a).min(a);
        let over = (sent_e + rest_e).saturating_sub(tot_e);
        (a, e, c, over)
    }

    fn end(&mut self, k: usize, how: Ending, title: String, error: Option<String>) {
        let (a, e, c, over) = self.end_amounts(k);
        let tr = &self.keys[k].traced;
        let r = (0..tr.len())
            .min_by(|&x, &y| tr[x].hop.cmp(&tr[y].hop).then(x.cmp(&y)))
            .expect("a key holds traced funds");
        let r = tr[r].clone();
        let time = tr.iter().map(|x| x.time).min();
        let mixing = tr.iter().find_map(|x| x.mixed.clone());
        let (class, kind, category) = match how {
            Ending::Budget => (
                Class::NotFollowed,
                LeadKind::Unexplored {
                    stop: StopReason::Budget,
                },
                None,
            ),
            Ending::Error => (
                Class::NotFollowed,
                LeadKind::Unexplored {
                    stop: StopReason::Error(error.unwrap_or_default()),
                },
                None,
            ),
            Ending::HopLimit => (
                Class::NotFollowed,
                LeadKind::Unexplored {
                    stop: StopReason::HopLimit,
                },
                None,
            ),
            Ending::Busy => (
                Class::Busy,
                LeadKind::Endpoint,
                Some(EntityCategory::UnknownService),
            ),
            Ending::Zero if self.forward => (Class::Burned, LeadKind::Burned, None),
            Ending::Zero => (Class::Issued, LeadKind::Mined, None),
        };
        let _ = category;
        let addr = self.keys[k].addr.clone();
        let id = self.new_lead(LeadState {
            class,
            kind,
            title,
            address: addr,
            via: Some(r.other.clone()),
            tx: Some(r.tx.clone()),
            time,
            hops: r.hop,
            path: r.path.clone(),
            amount: a,
            equiv: e,
            certain: c,
            mixed: mixing,
            credit_evidence: None,
        });
        if let Some(h) = self.keys[k].hop_lead {
            if self.leads[h].equiv > 0 {
                hit(self.cov, "hop.lead_emptied");
            }
            let l = &mut self.leads[h];
            l.amount = 0;
            l.equiv = 0;
            l.certain = 0;
        }
        self.keys[k].ended = Some((how, id));
        self.set_end_over(k, over);
    }

    /// Rule 9: the ending key's part of `over_allocated`.
    fn set_end_over(&mut self, k: usize, over: u128) {
        if over > 0 {
            hit(self.cov, "ended.over_allocated");
        }
        self.keys[k].over = if self.m.end_over_zero { 0 } else { over };
    }

    fn recompute(&mut self, k: usize) {
        hit(self.cov, "ended.recomputed");
        let (a, e, c, over) = self.end_amounts(k);
        let mixing = self.keys[k].traced.iter().find_map(|x| x.mixed.clone());
        let time = self.keys[k].traced.iter().map(|x| x.time).min();
        let (_, id) = self.keys[k].ended.expect("ended");
        let keep_time = self.m.ended_time_kept;
        let l = &mut self.leads[id];
        l.amount = a;
        l.equiv = e;
        l.certain = c;
        if time != l.time && !keep_time {
            hit(self.cov, "ended.earlier_time");
        }
        if !keep_time {
            l.time = time;
        }
        if l.mixed.is_none() {
            l.mixed = mixing;
        }
        self.set_end_over(k, over);
    }

    fn new_lead(&mut self, l: LeadState) -> usize {
        self.leads.push(l);
        self.leads.len() - 1
    }

    // -- the report (rule 12, §6 claims) --

    fn finish(&mut self) -> Vec<RLead> {
        let rule = format!("allocation.{}", rule_name(self.cfg.rule));
        let mut out: Vec<(usize, RLead)> = Vec::new();
        for (i, l) in self.leads.iter().enumerate() {
            if l.amount == 0 && l.equiv == 0 {
                continue;
            }
            let certain = l.certain.min(l.amount);
            let (claim, category, evidence) = match l.class {
                Class::Rest | Class::NotFollowed => {
                    let fact = l.mixed.is_none() || (l.amount > 0 && certain == l.amount);
                    if l.mixed.is_some() && fact {
                        hit(self.cov, "dust.fact_lead");
                    }
                    if fact {
                        (RClaim::Fact, None, None)
                    } else {
                        // §6: the evidence names the mixing point; funds at rest say what is
                        // still held, every other lead what amounts are.
                        let m = l
                            .mixed
                            .as_deref()
                            .expect("an allocation has a mixing point");
                        let tail = if l.class == Class::Rest {
                            "the amount still held is their share"
                        } else {
                            "amounts are their share"
                        };
                        let text = format!(
                            "the traced funds were mixed with other funds (mixing point: transaction {m}); {tail} under the {} rule",
                            rule_name(self.cfg.rule)
                        );
                        hit(
                            self.cov,
                            if l.class == Class::Rest {
                                "evidence.at_rest"
                            } else {
                                "evidence.not_followed"
                            },
                        );
                        (
                            RClaim::Inference {
                                heuristic: rule.clone(),
                                confidence: Confidence::Medium,
                            },
                            None,
                            Some(vec![text]),
                        )
                    }
                }
                Class::Busy => (
                    RClaim::Inference {
                        heuristic: "service.busy_wallet".into(),
                        confidence: Confidence::Medium,
                    },
                    Some(EntityCategory::UnknownService),
                    None,
                ),
                Class::Burned | Class::Issued => (RClaim::Fact, None, None),
                Class::Credit => (
                    RClaim::Inference {
                        heuristic: "account.unexplained_credit".into(),
                        confidence: Confidence::Medium,
                    },
                    None,
                    l.credit_evidence.map(|e| vec![e.to_string()]),
                ),
            };
            let confidence = match &claim {
                RClaim::Fact => Confidence::Certain,
                RClaim::Inference { confidence, .. } => *confidence,
            };
            out.push((
                i,
                RLead {
                    kind: l.kind.clone(),
                    title: l.title.clone(),
                    category,
                    address: Some(l.address.clone()),
                    via: l.via.clone(),
                    tx_hash: l.tx.clone(),
                    asset: self.asset.clone(),
                    amount: l.amount,
                    seed_equivalent: l.equiv,
                    certain,
                    first_time: l.time,
                    hops: l.hops,
                    confidence,
                    claim,
                    path: l.path.clone(),
                    mixed_in: l.mixed.clone(),
                    evidence,
                },
            ));
        }
        out.sort_by(|(i, a), (j, b)| {
            b.seed_equivalent
                .cmp(&a.seed_equivalent)
                .then(a.hops.cmp(&b.hops))
                .then(i.cmp(j))
        });
        out.into_iter().map(|(_, l)| l).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn integer_splits() {
        let m = Mutations::default();
        assert_eq!(split(10, &[4, 4, 4], m), vec![4, 3, 3]);
        assert_eq!(split(10, &[2, 5, 5], m), vec![1, 5, 4]);
        // No part passes its weight: the remainder moves on to the next largest.
        assert_eq!(split(3, &[1, 1, 1], m), vec![1, 1, 1]);
        let smallest = Mutations {
            remainder_smallest: true,
            ..m
        };
        assert_eq!(split(10, &[2, 5, 5], smallest), vec![2, 4, 4]);
        assert_eq!(apportion(10, &[1, 1, 1], m), vec![4, 3, 3]);
        assert_eq!(apportion(7, &[0, 0], m), vec![7, 0]);
        assert_eq!(apportion(10, &[3, 0, 2], m), vec![6, 0, 4]);
        // 14/5, 14/5, 7/5 rounded down: 2, 2, 1; the remainder 2 to the first largest.
        assert_eq!(apportion(7, &[2, 2, 1], m), vec![4, 2, 1]);
        assert_eq!(mul_div(u128::MAX, u128::MAX, u128::MAX), u128::MAX);
        assert_eq!(mul_div(1 << 100, 1 << 100, 1 << 101), 1 << 99);
        // Products past 2^128: 10^30 × 3·10^30 ÷ 4·10^30 = 7.5·10^29.
        let e30: u128 = 1_000_000_000_000_000_000_000_000_000_000;
        assert_eq!(
            mul_div(e30, 3 * e30, 4 * e30),
            750_000_000_000_000_000_000_000_000_000
        );
        // (10^30 + 1) over 3·10^30 and 10^30: 7.5·10^29 + 3/4 and 2.5·10^29 + 1/4 rounded
        // down, the remainder 1 to the larger weight.
        let wide = [3 * e30, e30];
        assert_eq!(
            split(e30 + 1, &wide, m),
            vec![
                750_000_000_000_000_000_000_000_000_001,
                250_000_000_000_000_000_000_000_000_000
            ]
        );
        // The mutations of the wide product differ there.
        let divide_first = Mutations {
            product_divides_first: true,
            ..m
        };
        assert_eq!(split(e30 + 1, &wide, divide_first), vec![e30 + 1, 0]);
        let wraps = Mutations {
            product_wraps: true,
            ..m
        };
        assert_ne!(split(e30 + 1, &wide, wraps), split(e30 + 1, &wide, m));
        every_rule_on_one_history();
    }

    /// One small history under every rule (§5.1), worked by hand. Events: other funds 20; an
    /// outflow of 30 (a credit of 10); traced inflow 0 of 60; other funds 30; an outflow of 50;
    /// traced inflow 1 of 40; other funds 10; an outflow of 70.
    fn every_rule_on_one_history() {
        let m = Mutations::default();
        let evs = [
            Ev::In(None, 20),
            Ev::Out(30),
            Ev::In(Some(0), 60),
            Ev::In(None, 30),
            Ev::Out(50),
            Ev::In(Some(1), 40),
            Ev::In(None, 10),
            Ev::Out(70),
        ];
        // Each outflow's traced parts and mixing, then the end and its mixing.
        let outcome = |a: &Alloc| {
            let outs: Vec<(Vec<u128>, bool)> = [1, 4, 7]
                .iter()
                .map(|&i| (a.parts[i].clone(), a.mixed[i]))
                .collect();
            (outs, a.end.clone(), a.end_mixed, a.credited)
        };
        // Pro rata: 30 needs a credit of 10 (nothing traced held: not mixed); 50 over 60, 0
        // and 30 other: 33, 0, 16 and the remainder 1 to the largest, 34; then 26 and 40
        // traced, 24 other: 70 over them is 20, 31, 18 and the remainder to 40's part, 32.
        assert_eq!(
            outcome(&allocate(AllocationRule::ProRata, &evs, 2, m)),
            (
                vec![
                    (vec![0, 0], false),
                    (vec![34, 0], true),
                    (vec![20, 32], true)
                ],
                vec![6, 8],
                true,
                true
            )
        );
        // Poison: the 30 other funds join inflow 0 (90), which pays all 50; the 10 other
        // funds find 40 and 40 and join the latest (40, 50); 70 over 40 and 50: 31 and 38,
        // the remainder to 50's part, 39.
        let poison = allocate(AllocationRule::Poison, &evs, 2, m);
        assert!(poison.poison_tie);
        assert_eq!(
            outcome(&poison),
            (
                vec![
                    (vec![0, 0], false),
                    (vec![50, 0], true),
                    (vec![31, 39], true)
                ],
                vec![9, 11],
                true,
                true
            )
        );
        let first_of_equal = Mutations {
            poison_first_of_equal: true,
            ..m
        };
        assert_eq!(
            allocate(AllocationRule::Poison, &evs, 2, first_of_equal).end,
            vec![11, 9]
        );
        // FIFO: the credit of 10 is the oldest lot; 50 comes from inflow 0's lot; 70 from the
        // rest of it (10), the other 30 and 30 of inflow 1's lot.
        assert_eq!(
            outcome(&allocate(AllocationRule::Fifo, &evs, 2, m)),
            (
                vec![
                    (vec![0, 0], false),
                    (vec![50, 0], true),
                    (vec![10, 30], true)
                ],
                vec![0, 10],
                true,
                true
            )
        );
        // LIFO: 50 takes the other 30 and 20 of inflow 0; 70 the other 10, all of inflow 1
        // and 20 of inflow 0, leaving only traced funds (not mixed).
        assert_eq!(
            outcome(&allocate(AllocationRule::Lifo, &evs, 2, m)),
            (
                vec![
                    (vec![0, 0], false),
                    (vec![20, 0], true),
                    (vec![20, 40], true)
                ],
                vec![20, 0],
                false,
                true
            )
        );
        // LIBR: the credit raises the balance to 30; 50 leaves a balance of 40 under 60
        // traced: 20 leaves; 70 leaves 20 under 80 traced: 60 leaves, split 30 and 30. The end
        // holds 20 traced in a balance of 20: not mixed.
        assert_eq!(
            outcome(&allocate(AllocationRule::Libr, &evs, 2, m)),
            (
                vec![
                    (vec![0, 0], false),
                    (vec![20, 0], true),
                    (vec![30, 30], true)
                ],
                vec![10, 10],
                false,
                true
            )
        );
        // The lower bound with inflow 0 sure for 45 of its 60 and inflow 1 for all 40: other
        // funds 20, a credit of 10 (bound 0); then sure 45, other 15 + 30: 50 is at least
        // 50 − 45 = 5 traced; then sure 40, other 40 + 10: 70 at least 20; nothing sure is
        // left.
        let sure = [0, 0, 45, 0, 0, 40, 0, 0];
        assert_eq!(
            lower_bound(&evs, &sure, m),
            (vec![0, 0, 0, 0, 5, 0, 0, 20], 0)
        );
        // Backward, for inflow 1 alone (sure for all of it): 70 is at least 20 of it.
        let one = [0, 0, 0, 0, 0, 40, 0, 0];
        assert_eq!(
            lower_bound(&evs, &one, m),
            (vec![0, 0, 0, 0, 0, 0, 0, 20], 0)
        );
    }
}
