//! Rows from blocks the network replaced (ADR-0029).
//!
//! Alchemy's Transfers API can keep rows it indexed from a block that a reorganization later
//! replaced. Seen 2026-12-09: block 26,022,196 was first a block of the 00:05:23 slot, then the
//! block of the 00:05:35 slot; for transaction `0xb508ead…`, which both held, the API lists its
//! WETH transfer twice (log 831, in the receipt, with 00:05:35; log 1526, which the receipt
//! does not have, with 00:05:23) and its own row with 00:05:23. A token history read from it
//! counts the transfer twice.
//!
//! Such a copy contradicts the other rows (two times for one transaction or one block) or a
//! receipt already read (its logs carry the block's time). Only then is the block read from the
//! chain: its header gives its time and the transactions it holds. In it:
//! - a row with the block's time stays;
//! - a copy of a transaction's own row (its ether value is the transaction's, whatever block
//!   held it) stays, with the block's time;
//! - a copy of a token transfer stays only if the transaction's receipt has that log (same
//!   token, sender, recipient and amount), with the block's time; then every token transfer
//!   of the address the receipt records must be listed;
//! - a copy of an internal transfer is an error: what the calls moved in the block that stayed
//!   is in no receipt, so it is not known;
//! - a row of a transaction the block does not hold is an error: where it went is not listed.
//!
//! A copy that contradicts nothing (a lone row without logs) is not found here; "Verify facts"
//! finds its time (ADR-0015).

use std::collections::{BTreeMap, BTreeSet, HashMap};

use ct_core::Address;
use serde_json::{Value, json};

use super::{Alchemy, Cat, Row};
use crate::error::Result;
use crate::evm::{self, hex_u64};

impl Alchemy {
    /// `rows` (from and to `address`) with copies from replaced blocks settled (see the
    /// module). `receipts`: receipts already read, by hash; those it reads are added.
    pub(super) async fn settle(
        &self,
        rows: Vec<Row>,
        address: &Address,
        receipts: &mut HashMap<String, Value>,
    ) -> Result<Vec<Row>> {
        let suspect = suspect_blocks(&rows, receipts);
        if suspect.is_empty() {
            return Ok(rows);
        }
        let calls: Vec<(&str, Value)> = suspect
            .iter()
            .map(|b| ("eth_getBlockByNumber", json!([format!("0x{b:x}"), false])))
            .collect();
        let answers = self.batch(&calls).await?;
        // Each block as the chain has it: its time and the transactions it holds.
        let mut blocks: HashMap<u64, (u64, BTreeSet<String>)> = HashMap::new();
        for (b, v) in suspect.iter().zip(answers) {
            if hex_u64(&v["number"]) != Some(*b) {
                return Err(self.bad(format!("block {b}: answered with {}", v["number"])));
            }
            let time = hex_u64(&v["timestamp"])
                .ok_or_else(|| self.bad(format!("block {b}: time {}", v["timestamp"])))?;
            let txs = v["transactions"]
                .as_array()
                .ok_or_else(|| self.bad(format!("block {b}: no transactions")))?
                .iter()
                .map(|h| {
                    h.as_str()
                        .map(str::to_ascii_lowercase)
                        .ok_or_else(|| self.bad(format!("block {b}: transaction {h}")))
                })
                .collect::<Result<_>>()?;
            blocks.insert(*b, (time, txs));
        }
        let copy = |r: &Row| blocks.get(&r.block).is_some_and(|(t, _)| *t != r.time);
        let need: BTreeSet<String> = rows
            .iter()
            .filter(|r| r.cat == Cat::Erc20 && copy(r) && !receipts.contains_key(&r.hash))
            .map(|r| r.hash.clone())
            .collect();
        if !need.is_empty() {
            receipts.extend(self.receipts(&need).await?);
        }
        let mut out = Vec::with_capacity(rows.len());
        // Transactions a token copy was dropped from: the tokens it listed.
        let mut dropped: BTreeMap<String, BTreeSet<Address>> = BTreeMap::new();
        for mut r in rows {
            let Some((time, txs)) = blocks.get(&r.block) else {
                out.push(r);
                continue;
            };
            if !txs.contains(&r.hash) {
                return Err(self.unavailable(format!(
                    "Alchemy lists transaction {} in block {}, which does not hold it: the row is from a block the network replaced, and where the transaction went is not listed",
                    r.hash, r.block
                )));
            }
            if r.time == *time {
                out.push(r);
                continue;
            }
            match r.cat {
                Cat::External => {
                    r.time = *time;
                    out.push(r);
                }
                Cat::Internal => {
                    return Err(self.unavailable(format!(
                        "Alchemy lists an internal transfer of transaction {} from a block the network replaced (block {} at time {}; the block that stayed is at {time}): what its calls moved in the block that stayed is not known",
                        r.hash, r.block, r.time
                    )));
                }
                Cat::Erc20 => {
                    let receipt = &receipts[&r.hash];
                    if hex_u64(&receipt["blockNumber"]) != Some(r.block) {
                        return Err(self.bad(format!(
                            "{}: in block {} by the block, {} by its receipt",
                            r.hash, r.block, receipt["blockNumber"]
                        )));
                    }
                    if in_receipt(self.chain_id(), &r, receipt) {
                        r.time = *time;
                        out.push(r);
                    } else if let Some(t) = r.token.clone() {
                        dropped.entry(r.hash.clone()).or_default().insert(t);
                    }
                }
            }
        }
        for (hash, tokens) in &dropped {
            let listed: BTreeSet<u32> = out
                .iter()
                .filter(|r| &r.hash == hash && r.cat == Cat::Erc20)
                .filter_map(|r| r.log_index)
                .collect();
            let logs = receipts[hash]["logs"]
                .as_array()
                .cloned()
                .unwrap_or_default();
            for l in &logs {
                let Some(Ok((token, from, to, raw))) = evm::transfer_log(self.chain_id(), l) else {
                    continue;
                };
                if raw == 0 || !tokens.contains(&token) || (&from != address && &to != address) {
                    continue;
                }
                let index = hex_u64(&l["logIndex"]).and_then(|i| u32::try_from(i).ok());
                if !index.is_some_and(|i| listed.contains(&i)) {
                    return Err(self.unavailable(format!(
                        "the receipt of transaction {hash} records a transfer of {token} (log {}) that Alchemy lists only from a block the network replaced",
                        l["logIndex"]
                    )));
                }
            }
        }
        Ok(out)
    }
}

/// Blocks whose rows contradict each other or a receipt: two times in one block, two blocks or
/// times for one transaction, a receipt in another block or whose logs carry another time.
pub(super) fn suspect_blocks(rows: &[Row], receipts: &HashMap<String, Value>) -> BTreeSet<u64> {
    let mut by_block: BTreeMap<u64, BTreeSet<u64>> = BTreeMap::new();
    let mut by_tx: BTreeMap<&str, BTreeSet<(u64, u64)>> = BTreeMap::new();
    for r in rows {
        by_block.entry(r.block).or_default().insert(r.time);
        by_tx
            .entry(r.hash.as_str())
            .or_default()
            .insert((r.block, r.time));
    }
    let mut out: BTreeSet<u64> = by_block
        .iter()
        .filter(|(_, times)| times.len() > 1)
        .map(|(b, _)| *b)
        .collect();
    for seen in by_tx.values().filter(|s| s.len() > 1) {
        out.extend(seen.iter().map(|(b, _)| *b));
    }
    for r in rows {
        let Some(receipt) = receipts.get(&r.hash) else {
            continue;
        };
        let time = receipt["logs"]
            .as_array()
            .and_then(|logs| logs.iter().find_map(|l| hex_u64(&l["blockTimestamp"])));
        if hex_u64(&receipt["blockNumber"]) != Some(r.block) || time.is_some_and(|t| t != r.time) {
            out.insert(r.block);
        }
    }
    out
}

/// Whether the receipt has the token row's transfer at its log index.
fn in_receipt(chain: ct_core::Chain, r: &Row, receipt: &Value) -> bool {
    let (Some(index), Some(raw), Some(token)) = (r.log_index, r.raw, &r.token) else {
        return false;
    };
    let Some(logs) = receipt["logs"].as_array() else {
        return false;
    };
    logs.iter()
        .filter(|l| hex_u64(&l["logIndex"]) == Some(u64::from(index)))
        .any(|l| {
            matches!(evm::transfer_log(chain, l), Some(Ok((t, f, to, v)))
                if &t == token && f == r.from && r.to.as_ref() == Some(&to) && v == raw)
        })
}
