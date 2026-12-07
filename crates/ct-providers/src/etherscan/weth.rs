//! Wrapped ether (WETH9): its `Deposit` and `Withdrawal` events as moves of WETH.
//!
//! Wrapping and unwrapping emit no `Transfer` event, so Etherscan's token lists (`tokentx`)
//! and the `Transfer` logs leave them out, and a WETH balance replay would miss them. They are
//! read as moves to and from the WETH contract, the way the ether moves the other way:
//! `Deposit(dst, wad)` is `wad` WETH from the contract to `dst` (which sent it the ether),
//! `Withdrawal(src, wad)` is `wad` WETH from `src` to the contract (which pays the ether back
//! in an internal transfer). The trace then follows ether into WETH and back like a swap at a
//! contract (a move to the zero address would read as destroyed).
//!
//! A WETH history is read from the contract's event logs (`module=logs&action=getLogs`), not
//! from `tokentx`: `Transfer` from the address, `Transfer` to it, `Deposit` to it and
//! `Withdrawal` from it, each windowed like the other lists ([`Etherscan::list_window`]'s
//! rules). Logs carry the transaction's position and the log index, so every move is numbered
//! as the transaction reader numbers it (by log index).

use std::collections::BTreeMap;

use ct_core::{Address, Amount, Asset, Chain, HistoryPage, Transfer, TransferKind};
use serde_json::Value;

use super::reads::{TRANSFER_TOPIC, hex_u64, hex_u128, word_address};
use super::{Etherscan, sort};
use crate::error::Result;
use crate::window::{self, Dir, Reach};

/// The canonical wrapped-ether contract (WETH9) on Ethereum mainnet.
pub const WETH: &str = "0xc02aaa39b223fe8d0a0e5c4f27ead9083c756cc2";
/// WETH9 `Deposit(address indexed dst, uint wad)`.
pub(crate) const DEPOSIT_TOPIC: &str =
    "0xe1fffcc4923d04b559f4d29a8bfc6cda04eb5b0d3c460751c2402c5c5cc9109c";
/// WETH9 `Withdrawal(address indexed src, uint wad)`.
pub(crate) const WITHDRAWAL_TOPIC: &str =
    "0x7fcf532c15f0a6db0bd6d0e038bea71d30d808c7d98cb3bf7268a95bf5081b65";

/// Whether `a` is the WETH contract.
pub(crate) fn is_weth(a: &Address) -> bool {
    a.as_str().eq_ignore_ascii_case(WETH)
}

/// The WETH asset, as Etherscan's token lists name it (symbol `WETH`, 18 decimals).
pub(crate) fn weth_asset() -> Asset {
    let contract = Address::parse(Chain::Ethereum, WETH).expect("valid address");
    Asset::token(Chain::Ethereum, contract, "WETH", 18)
}

/// What a WETH `Deposit` or `Withdrawal` log moves: (from, to, amount); `None` for any other
/// log (another contract's event of the same signature included).
pub(crate) fn wrap_move(log: &Value) -> Option<(Address, Address, u128)> {
    let contract = log["address"].as_str()?;
    if !contract.eq_ignore_ascii_case(WETH) || log["removed"].as_bool() == Some(true) {
        return None;
    }
    let topics: Vec<&str> = log["topics"]
        .as_array()?
        .iter()
        .filter_map(Value::as_str)
        .collect();
    let data = log["data"].as_str().filter(|d| d.len() == 66)?;
    let amount = hex_u128(&Value::String(data.to_string()))?;
    let weth = Address::parse(Chain::Ethereum, WETH).ok()?;
    match topics.as_slice() {
        [t, dst] if t.eq_ignore_ascii_case(DEPOSIT_TOPIC) => {
            Some((weth, word_address(dst)?, amount))
        }
        [t, src] if t.eq_ignore_ascii_case(WITHDRAWAL_TOPIC) => {
            Some((word_address(src)?, weth, amount))
        }
        _ => None,
    }
}

/// The 32-byte topic word of an address.
fn topic_word(a: &Address) -> String {
    format!("0x{:0>64}", a.as_str().trim_start_matches("0x"))
}

impl Etherscan {
    /// One window of WETH logs with `topic0` and the address as topic `n` (1 or 2), oldest
    /// first, from block `from` to `to` (`None`: the end).
    async fn weth_logs(
        &self,
        topic0: &str,
        n: u8,
        address: &Address,
        from: u64,
        to: Option<u64>,
    ) -> Result<(Vec<Value>, Reach)> {
        let start = from;
        let end = to.unwrap_or(super::END_BLOCK);
        let q = format!(
            "module=logs&action=getLogs&address={WETH}&topic0={topic0}&topic{n}={}&topic0_{n}_opr=and&fromBlock={start}&toBlock={end}",
            topic_word(address)
        );
        self.window_rows("getLogs", address, &q, "", Dir::Asc, start, end, to)
            .await
    }

    /// Oldest-first page of an address's WETH history from block `b` (`from`: the cursor's).
    pub(super) async fn weth_page(
        &self,
        address: &Address,
        from: Option<u64>,
    ) -> Result<HistoryPage> {
        let dir = Dir::Asc;
        let b = from.unwrap_or(0);
        let lists = [
            (TRANSFER_TOPIC, 1u8),
            (TRANSFER_TOPIC, 2),
            (DEPOSIT_TOPIC, 1),
            (WITHDRAWAL_TOPIC, 1),
        ];
        let mut hi: Option<u64> = None;
        let mut reaches = Vec::with_capacity(lists.len());
        let mut rows = Vec::new();
        for (k, (topic, n)) in lists.into_iter().enumerate() {
            let (r, reach) = self.weth_logs(topic, n, address, b, hi).await?;
            if k == 0 {
                hi = match reach {
                    Reach::End => None,
                    Reach::Through(Some(x)) => Some(x),
                    Reach::Through(None) => {
                        return Err(self.bad(format!("WETH logs for {address}: nothing complete")));
                    }
                };
            }
            reaches.push(reach);
            rows.extend(r);
        }
        let h = window::horizon(dir, reaches);
        let asset = weth_asset();
        // A transfer to itself is listed twice (from and to it): kept once.
        let mut moves: BTreeMap<(String, u32), Transfer> = BTreeMap::new();
        for l in &rows {
            let hash = super::normalize_tx_hash(
                Chain::Ethereum,
                l["transactionHash"].as_str().unwrap_or_default(),
            )
            .map_err(|_| {
                self.bad(format!(
                    "getLogs: transaction hash {}",
                    l["transactionHash"]
                ))
            })?;
            let block = hex_u64(&l["blockNumber"])
                .ok_or_else(|| self.bad(format!("getLogs: {hash}: block {}", l["blockNumber"])))?;
            if !window::on_page(dir, block, h) {
                continue;
            }
            let num = |f: &str| {
                hex_u64(&l[f])
                    .and_then(|x| u32::try_from(x).ok())
                    .ok_or_else(|| self.bad(format!("getLogs: {hash}: {f} {}", l[f])))
            };
            let (tx_index, index) = (num("transactionIndex")?, num("logIndex")?);
            let time = hex_u64(&l["timeStamp"])
                .ok_or_else(|| self.bad(format!("getLogs: {hash}: time {}", l["timeStamp"])))?;
            let Some((from, to, raw)) = wrap_move(l).or_else(|| transfer_move(l)) else {
                return Err(self.bad(format!(
                    "getLogs: {hash}: log {index} is no WETH transfer, deposit or withdrawal"
                )));
            };
            if &from != address && &to != address {
                return Err(self.bad(format!(
                    "getLogs for {address}: {hash} log {index} does not touch it"
                )));
            }
            if raw == 0 {
                // Moves nothing (zero-value transfers are a common address-poisoning trick).
                continue;
            }
            moves.insert(
                (hash.clone(), index),
                Transfer {
                    tx_hash: hash,
                    index,
                    block_height: block,
                    tx_index,
                    time,
                    from,
                    to,
                    amount: Amount::new(raw, asset.decimals),
                    asset: asset.clone(),
                    kind: TransferKind::Token,
                },
            );
        }
        let mut transfers: Vec<Transfer> = moves.into_values().collect();
        sort(&mut transfers);
        let blocks: Vec<u64> = rows
            .iter()
            .filter_map(|l| hex_u64(&l["blockNumber"]))
            .collect();
        Ok(HistoryPage {
            transfers,
            fees: Vec::new(),
            next: super::next_of_blocks(dir, from, &blocks, h),
        })
    }
}

/// What a WETH `Transfer` log moves (three topics, a 32-byte amount).
fn transfer_move(log: &Value) -> Option<(Address, Address, u128)> {
    if !log["address"].as_str()?.eq_ignore_ascii_case(WETH) {
        return None;
    }
    let topics: Vec<&str> = log["topics"]
        .as_array()?
        .iter()
        .filter_map(Value::as_str)
        .collect();
    let data = log["data"].as_str().filter(|d| d.len() == 66)?;
    match topics.as_slice() {
        [t, f, to] if t.eq_ignore_ascii_case(TRANSFER_TOPIC) => Some((
            word_address(f)?,
            word_address(to)?,
            hex_u128(&Value::String(data.to_string()))?,
        )),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn log(topics: &[&str], data: &str) -> Value {
        serde_json::json!({"address": WETH, "topics": topics, "data": data})
    }

    #[test]
    fn deposits_come_from_the_contract_and_withdrawals_go_to_it() {
        let who = "0x0000000000000000000000006462149ea1322246a0a0d92cadcea01b36fb30f9";
        let wad = "0x000000000000000000000000000000000000000000000000039bb49f599a0000";
        let me = Address::parse(
            Chain::Ethereum,
            "0x6462149ea1322246a0a0d92cadcea01b36fb30f9",
        )
        .unwrap();
        let weth = Address::parse(Chain::Ethereum, WETH).unwrap();
        let d = wrap_move(&log(&[DEPOSIT_TOPIC, who], wad)).unwrap();
        assert_eq!(d, (weth.clone(), me.clone(), 260_000_000_000_000_000));
        let w = wrap_move(&log(&[WITHDRAWAL_TOPIC, who], wad)).unwrap();
        assert_eq!(w, (me, weth, 260_000_000_000_000_000));
        // Another contract's event of the same signature is not WETH.
        let mut other = log(&[DEPOSIT_TOPIC, who], wad);
        other["address"] = "0xdac17f958d2ee523a2206206994597c13d831ec7".into();
        assert!(wrap_move(&other).is_none());
        // A Transfer log is not a wrap.
        assert!(wrap_move(&log(&[TRANSFER_TOPIC, who, who], wad)).is_none());
    }
}
