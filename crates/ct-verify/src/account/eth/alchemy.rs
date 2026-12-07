//! Alchemy's Transfers API (`alchemy_getAssetTransfers`, free with the user's key): the
//! internal transfers of a transaction, whole address histories and activity counts. Alchemy
//! indexes these itself, a different operator and index from Etherscan's (ADR-0019).
//!
//! What it lists (checked 2026-12-07, DATA_SOURCES.md): top-level ether transfers
//! (`external`), internal ether transfers without zero-value ones and `delegatecall`s
//! (`internal`), and ERC-20 `Transfer` events (`erc20`), 1,000 a page, continued by a page key
//! that lives 10 minutes. Not fees: its histories do not check fees (each transaction's fee is
//! checked from its receipt).

use std::collections::{BTreeMap, BTreeSet};

use ct_core::TransferKind;
use ct_providers::{ProviderError, Result};
use serde_json::{Value, json};

use super::{EthRpc, check_address};
use crate::account::facts::{Activity, HistoryFacts, Listed, Move, Sees, Span, hex_u128};

/// Rows a page holds at most.
const PAGE_ROWS: u64 = 1000;
/// Pages read for one list at most: past this, an error, never a short list.
const MAX_PAGES: usize = 100;

/// One row of `alchemy_getAssetTransfers`.
struct Row {
    unique_id: String,
    hash: String,
    block: u64,
    m: Move,
}

impl EthRpc {
    /// Every row of a transfers query (all pages), or an error.
    async fn transfers(&self, mut params: Value) -> Result<Vec<Row>> {
        params["maxCount"] = json!(format!("0x{PAGE_ROWS:x}"));
        let mut rows = Vec::new();
        for _ in 0..MAX_PAGES {
            let v = self
                .call("alchemy_getAssetTransfers", json!([params.clone()]))
                .await?;
            let Some(list) = v["transfers"].as_array() else {
                return Err(self.bad(format!("alchemy_getAssetTransfers: {v}")));
            };
            for r in list {
                rows.push(self.row(r)?);
            }
            match v["pageKey"].as_str() {
                Some(k) if !k.is_empty() => params["pageKey"] = json!(k),
                _ => return Ok(rows),
            }
        }
        Err(ProviderError::Unavailable {
            source_name: self.name.clone(),
            detail: format!(
                "more than {} transfers to list",
                PAGE_ROWS * MAX_PAGES as u64
            ),
        })
    }

    fn row(&self, r: &Value) -> Result<Row> {
        let bad = || self.bad(format!("alchemy_getAssetTransfers row: {r}"));
        let kind = match r["category"].as_str() {
            Some("external") => TransferKind::Native,
            Some("internal") => TransferKind::Internal,
            Some("erc20") => TransferKind::Token,
            _ => return Err(bad()),
        };
        let token = match kind {
            TransferKind::Token => Some(Self::addr(&r["rawContract"]["address"]).ok_or_else(bad)?),
            _ => None,
        };
        let hash = r["hash"]
            .as_str()
            .map(str::to_ascii_lowercase)
            .filter(|h| h.len() == 66)
            .ok_or_else(bad)?;
        Ok(Row {
            unique_id: r["uniqueId"].as_str().ok_or_else(bad)?.to_string(),
            block: r["blockNum"].as_str().and_then(hex_u128).ok_or_else(bad)? as u64,
            m: Move {
                kind,
                from: Self::addr(&r["from"]).ok_or_else(bad)?,
                // A contract creation's transfer has no `to` here; such rows are not used.
                to: Self::addr(&r["to"]).unwrap_or_default(),
                token,
                amount: r["rawContract"]["value"]
                    .as_str()
                    .and_then(hex_u128)
                    .ok_or_else(bad)?,
                optional: false,
            },
            hash,
        })
    }

    /// The internal transfers of a transaction: those of its block, kept for its hash.
    pub(super) async fn alchemy_internal(&self, hash: &str, block: u64) -> Result<Vec<Move>> {
        let rows = self
            .transfers(json!({
                "fromBlock": format!("0x{block:x}"),
                "toBlock": format!("0x{block:x}"),
                "category": ["internal"],
                "excludeZeroValue": true,
            }))
            .await?;
        Ok(rows
            .into_iter()
            .filter(|r| r.hash == hash && !r.m.to.is_empty())
            .map(|r| r.m)
            .collect())
    }

    /// The rows from and to `address` (each once: a transfer to itself is in both lists).
    async fn both_ways(&self, address: &str, query: Value) -> Result<Vec<Row>> {
        let mut seen = BTreeSet::new();
        let mut out = Vec::new();
        for side in ["fromAddress", "toAddress"] {
            let mut q = query.clone();
            q[side] = json!(address);
            for r in self.transfers(q).await? {
                if seen.insert(r.unique_id.clone()) {
                    out.push(r);
                }
            }
        }
        Ok(out)
    }

    pub(super) async fn alchemy_history(
        &self,
        address: &str,
        token: Option<&str>,
        span: Span,
    ) -> Result<HistoryFacts> {
        let address = check_address(address)?;
        let mut query = json!({
            "fromBlock": format!("0x{:x}", span.from_block),
            "toBlock": format!("0x{:x}", span.to_block),
            "excludeZeroValue": true,
        });
        let sees = match token {
            Some(t) => {
                query["category"] = json!(["erc20"]);
                query["contractAddresses"] = json!([check_address(t)?]);
                Sees {
                    native: false,
                    internal: false,
                    token: true,
                }
            }
            None => {
                query["category"] = json!(["external", "internal"]);
                Sees {
                    native: true,
                    internal: true,
                    token: false,
                }
            }
        };
        let rows = self.both_ways(&address, query).await?;
        let mut moves = Vec::with_capacity(rows.len());
        for r in rows {
            if r.block < span.from_block || r.block > span.to_block {
                return Err(self.bad(format!(
                    "{address}: a transfer in block {} listed for blocks {} to {}",
                    r.block, span.from_block, span.to_block
                )));
            }
            if r.m.to.is_empty() {
                continue;
            }
            moves.push(Listed {
                tx_hash: r.hash,
                block: r.block,
                m: r.m,
            });
        }
        Ok(HistoryFacts {
            moves,
            fees: Vec::new(),
            sees,
            sees_fees: false,
        })
    }

    /// Transactions: those it sent (its nonce at the block; none for a contract, whose nonce
    /// counts the contracts it created) and those sent to it by others (top-level transfers
    /// to it, zero-value ones included). Token transfers: ERC-20 transfers in or out, as the
    /// trace's reader counts them (ADR-0018).
    pub(super) async fn alchemy_activity_at_least(
        &self,
        address: &str,
        kind: Activity,
        n: u64,
        to_block: u64,
    ) -> Result<bool> {
        let a = check_address(address)?;
        if n == 0 {
            return Ok(true);
        }
        let tag = format!("0x{to_block:x}");
        let mut count = 0u64;
        let query = match kind {
            Activity::Transactions => {
                let code = self.call("eth_getCode", json!([a, tag])).await?;
                let code = code.as_str().unwrap_or("0x");
                let contract = code != "0x" && !(code.starts_with("0xef0100") && code.len() == 48);
                if !contract {
                    let nonce = self
                        .call("eth_getTransactionCount", json!([a, tag]))
                        .await?;
                    count = self.num(&nonce, "eth_getTransactionCount")? as u64;
                }
                if count >= n {
                    return Ok(true);
                }
                json!({"fromBlock": "0x0", "toBlock": tag, "category": ["external"],
                       "excludeZeroValue": false, "toAddress": a})
            }
            Activity::TokenTransfers => {
                json!({"fromBlock": "0x0", "toBlock": tag, "category": ["erc20"],
                       "excludeZeroValue": false})
            }
        };
        // Count page by page, and stop once there are enough.
        let sides: &[&str] = match kind {
            Activity::Transactions => &[],
            Activity::TokenTransfers => &["fromAddress", "toAddress"],
        };
        let mut seen: BTreeMap<String, ()> = BTreeMap::new();
        let queries: Vec<Value> = if sides.is_empty() {
            vec![query]
        } else {
            sides
                .iter()
                .map(|s| {
                    let mut q = query.clone();
                    q[*s] = json!(a);
                    q
                })
                .collect()
        };
        for mut q in queries {
            q["maxCount"] = json!(format!("0x{PAGE_ROWS:x}"));
            loop {
                let v = self
                    .call("alchemy_getAssetTransfers", json!([q.clone()]))
                    .await?;
                let Some(list) = v["transfers"].as_array() else {
                    return Err(self.bad(format!("alchemy_getAssetTransfers: {v}")));
                };
                for r in list {
                    let r = self.row(r)?;
                    let key = match kind {
                        // A transaction it sent to itself is counted by its nonce already.
                        Activity::Transactions if r.m.from == a => continue,
                        Activity::Transactions => r.hash,
                        Activity::TokenTransfers => r.unique_id,
                    };
                    if seen.insert(key, ()).is_none() {
                        count += 1;
                    }
                }
                if count >= n {
                    return Ok(true);
                }
                match v["pageKey"].as_str() {
                    Some(k) if !k.is_empty() => q["pageKey"] = json!(k),
                    _ => break,
                }
            }
        }
        Ok(false)
    }
}
