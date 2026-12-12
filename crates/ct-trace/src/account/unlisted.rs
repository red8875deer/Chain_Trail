//! Placing ether an address's source does not list (ADR-0026) by the address's balance.
//!
//! On Arbitrum and OP Mainnet the reader does not list ether paid by contracts; each history
//! page says how much of it the balance shows in the page's blocks
//! ([`UnlistedNative`]). Where in those blocks it arrived matters only relative to the
//! address's own outflows and fees and to the traced inflows: between two of them every
//! untraced inflow is alike. So a window is split at those blocks (the markers), reading the
//! balance after a block on each side, until every piece of unlisted ether either
//!
//! - is exactly the traced inflows the history lacks that arrive in it (a bridge arrival paid
//!   by a contract: already added where it happened),
//! - lies between markers: an untraced inflow, placed at the end of its piece, or
//! - cannot be placed: it shares a block with a marker (the order within a block is not
//!   shown by balances), it left the address, or reading balances failed or would take too
//!   many reads. The trace stops there.
//!
//! Every balance used is read from the source at a block, never derived, so "Verify facts"
//! can check each one against a second source.

use std::collections::HashMap;

use ct_core::{Address, UnlistedNative};
use ct_providers::AccountProvider;

/// Most balance reads spent placing one address's unlisted ether. Each piece takes two
/// reads per split; a piece between `n` markers is isolated in about `2 log2 n` reads.
pub const MAX_BALANCE_READS: u32 = 200;

/// One listed movement of the address: its block, its effect on the balance, and whether it
/// is a marker (an outflow or fee: unlisted ether cannot be placed across it).
#[derive(Debug, Clone, Copy)]
pub(super) struct Listed {
    pub block: u64,
    pub net: i128,
    pub marker: bool,
}

/// A traced inflow: its block, and its amount when the history lacks it (else 0).
#[derive(Debug, Clone, Copy)]
pub(super) struct Arrival {
    pub block: u64,
    pub unlisted: u128,
}

/// Why unlisted ether could not be placed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Why {
    /// It reached the address in a block where the address also moved ether or traced funds
    /// arrived.
    SameBlock,
    /// Ether left the address unlisted (a contract).
    Left,
    /// A balance could not be read, while placing the piece in blocks `.1` to `.2`.
    Unread(String, u64, u64),
    /// Placing it in blocks `.0` to `.1` would take more than [`MAX_BALANCE_READS`] reads.
    TooMany(u64, u64),
}

/// The outcome of placing: the pieces that are none of the traced inflows (each arrived
/// between two markers) and all pieces as split (to start from next time).
#[derive(Debug, Default)]
pub(super) struct Placement {
    pub other: Vec<UnlistedNative>,
    pub pieces: Vec<UnlistedNative>,
}

pub(super) struct Placer<'a> {
    pub provider: &'a dyn AccountProvider,
    pub address: &'a Address,
    /// Balances read, after each block.
    pub balances: &'a mut HashMap<u64, u128>,
    pub reads: &'a mut u32,
}

impl Placer<'_> {
    /// The balance after block `block` (`None`: before the first block, 0).
    async fn balance(&mut self, block: Option<u64>) -> Result<u128, Why> {
        let Some(b) = block else { return Ok(0) };
        if let Some(v) = self.balances.get(&b) {
            return Ok(*v);
        }
        if *self.reads >= MAX_BALANCE_READS {
            return Err(Why::TooMany(0, 0));
        }
        *self.reads += 1;
        let v = self
            .provider
            .balance_at(self.address, b)
            .await
            .map_err(|e| Why::Unread(e.to_string(), 0, 0))?;
        self.balances.insert(b, v);
        Ok(v)
    }

    /// Unlisted ether in blocks `from..=to`: what the balance gained there beyond the listed
    /// movements (negative: it lost more).
    async fn unlisted(&mut self, from: u64, to: u64, listed: &[Listed]) -> Result<i128, Why> {
        // Which run the reads were for, if one fails.
        let run = |w: Why| match w {
            Why::Unread(e, _, _) => Why::Unread(e, from, to),
            Why::TooMany(_, _) => Why::TooMany(from, to),
            w => w,
        };
        let before = self.balance(from.checked_sub(1)).await.map_err(run)?;
        let after = self.balance(Some(to)).await.map_err(run)?;
        // Saturating (TRACING.md §5.1): balances past 2^127 − 1 stop there.
        let net: i128 = listed
            .iter()
            .filter(|l| (from..=to).contains(&l.block))
            .fold(0i128, |acc, l| acc.saturating_add(l.net));
        let signed = |v: u128| i128::try_from(v).unwrap_or(i128::MAX);
        Ok(signed(after)
            .saturating_sub(signed(before))
            .saturating_sub(net))
    }

    /// Place `pieces` (as of block `as_of`, if set). `Err`: the piece that cannot be placed
    /// and why.
    pub async fn place(
        &mut self,
        pieces: &[UnlistedNative],
        listed: &[Listed],
        arrivals: &[Arrival],
        as_of: Option<u64>,
    ) -> Result<Placement, (UnlistedNative, Why)> {
        let mut markers: Vec<u64> = listed
            .iter()
            .filter(|l| l.marker)
            .map(|l| l.block)
            .chain(arrivals.iter().map(|a| a.block))
            .collect();
        markers.sort_unstable();
        markers.dedup();
        let mut out = Placement::default();
        // Blocks still to look at, the first ones last (so pieces come out in block order),
        // each with the piece it is part of (named if a balance cannot be read).
        let mut todo: Vec<(u64, u64, UnlistedNative)> = pieces
            .iter()
            .rev()
            .map(|p| (p.from_block, p.to_block, p.clone()))
            .collect();
        // Each run carries the piece it is part of (the piece being placed): a read that fails
        // names it, with the run (`Why`), since the run's own amount is then not known.
        while let Some((from, to, whole)) = todo.pop() {
            // Blocks after the as-of block had not happened: only the part up to it counts.
            let to = as_of.map_or(to, |a| to.min(a));
            if from > to {
                continue;
            }
            // Every amount placed is from balances read at blocks (a page's window too;
            // balances read before are reused).
            let p = match self.unlisted(from, to, listed).await {
                Ok(0) => continue,
                Ok(d) => piece(from, to, d),
                Err(why) => return Err((whole, why)),
            };
            let stop = |why: Why| (p.clone(), why);
            if !p.inflow {
                return Err(stop(Why::Left));
            }
            let range = p.from_block..=p.to_block;
            let traced = arrivals
                .iter()
                .filter(|a| range.contains(&a.block))
                .fold(0u128, |acc, a| acc.saturating_add(a.unlisted));
            if traced == p.amount {
                out.pieces.push(p);
                continue;
            }
            let inside: Vec<u64> = markers
                .iter()
                .copied()
                .filter(|b| range.contains(b))
                .collect();
            if inside.is_empty() {
                out.other.push(p.clone());
                out.pieces.push(p);
                continue;
            }
            if p.from_block == p.to_block {
                return Err(stop(Why::SameBlock));
            }
            // Split at the middle marker: before it, the marker's block, after it (each
            // piece's amount is read when it is looked at).
            let m = inside[inside.len() / 2];
            let parts = [
                (m > p.from_block).then(|| (p.from_block, m - 1)),
                Some((m, m)),
                (m < p.to_block).then(|| (m + 1, p.to_block)),
            ];
            todo.extend(
                parts
                    .into_iter()
                    .flatten()
                    .rev()
                    .map(|(a, b)| (a, b, p.clone())),
            );
        }
        Ok(out)
    }
}

fn piece(from_block: u64, to_block: u64, d: i128) -> UnlistedNative {
    UnlistedNative {
        from_block,
        to_block,
        inflow: d > 0,
        amount: d.unsigned_abs(),
    }
}
