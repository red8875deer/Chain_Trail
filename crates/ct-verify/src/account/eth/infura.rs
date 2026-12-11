//! Infura (mainnet.infura.io, the user's free key, ADR-0023): token histories from
//! `eth_getLogs`, within the trace's block window only.
//!
//! The free plan (checked 2026-12-08, DATA_SOURCES.md) answers `eth_getLogs` over at most
//! 10,000 blocks and 10,000 results a query, at 255 credits each (3M a day, 500 a second).
//! A window holding more results is split in two until it fits. No transfer of a token can
//! come before its contract existed, so the search starts at the block its code appeared.
//! A window too wide to search within [`MAX_LOG_QUERIES`] is `Unsupported`: the check then
//! compares the history's sum with the token balance at the window's ends instead, and says
//! so. Never a short list.

use ct_providers::{ProviderError, Result};
use serde_json::{Value, json};

use super::super::facts::{HistoryFacts, Listed, Sees, Span};
use super::{DEPOSIT_TOPIC, EthRpc, TRANSFER_TOPIC, WITHDRAWAL_TOPIC, check_address, log_move};

/// Infura's Ethereum mainnet endpoint; the user's key follows the last slash.
pub const INFURA_API: &str = "https://mainnet.infura.io/v3/";
/// The widest block range Infura searches in one `eth_getLogs`.
const LOG_BLOCKS: u64 = 10_000;
/// The most `eth_getLogs` queries one history may take (about 200,000 credits, under a
/// fifteenth of the free plan's day; about 7 minutes at its rate).
pub(crate) const MAX_LOG_QUERIES: u64 = 800;

/// An address as an indexed topic (32 bytes).
fn topic(address: &str) -> String {
    format!("0x{:0>64}", address.trim_start_matches("0x"))
}

impl EthRpc {
    /// Every movement of `token` from or to `address` within `span`, from the token's logs.
    pub(super) async fn log_history(
        &self,
        address: &str,
        token: &str,
        span: Span,
    ) -> Result<HistoryFacts> {
        let address = check_address(address)?;
        let token = check_address(token)?;
        let born = self.code_since(&token, span.to_block).await?;
        let from = span.from_block.max(born);
        let mut moves = Vec::new();
        if from <= span.to_block {
            let mut filters = vec![
                json!([TRANSFER_TOPIC, topic(&address)]),
                json!([TRANSFER_TOPIC, null, topic(&address)]),
            ];
            if self.weth() == Some(token.as_str()) {
                filters.push(json!([DEPOSIT_TOPIC, topic(&address)]));
                filters.push(json!([WITHDRAWAL_TOPIC, topic(&address)]));
            }
            let windows = (span.to_block - from) / LOG_BLOCKS + 1;
            if windows * filters.len() as u64 > MAX_LOG_QUERIES {
                // Too wide to search: `check.rs` checks it by balance at the window's ends.
                return Err(ProviderError::Unsupported(format!(
                    "{}: token history of {address} in {token}, blocks {from} to {}, too wide to search ({windows} windows of {LOG_BLOCKS} blocks)",
                    self.name, span.to_block
                )));
            }
            let mut seen = std::collections::HashSet::new();
            for f in &filters {
                let mut lo = from;
                while lo <= span.to_block {
                    let hi = (lo + LOG_BLOCKS - 1).min(span.to_block);
                    for l in self.logs(&token, f, lo, hi).await? {
                        // A log matching two filters (a transfer to itself) counts once.
                        let id = (
                            l["transactionHash"]
                                .as_str()
                                .unwrap_or_default()
                                .to_string(),
                            l["logIndex"].as_str().unwrap_or_default().to_string(),
                        );
                        if l["removed"] == true || !seen.insert(id.clone()) {
                            continue;
                        }
                        let Some(m) = log_move(self.weth(), &l) else {
                            continue;
                        };
                        let block = l["blockNumber"]
                            .as_str()
                            .and_then(super::super::facts::hex_u128)
                            .ok_or_else(|| self.bad(format!("log without block: {l}")))?
                            as u64;
                        moves.push(Listed {
                            tx_hash: id.0.to_ascii_lowercase(),
                            block,
                            m,
                        });
                    }
                    lo = hi + 1;
                }
            }
        }
        Ok(HistoryFacts {
            unaddressed: Vec::new(),
            moves,
            fees: Vec::new(),
            sees: Sees {
                native: false,
                internal: false,
                token: true,
            },
            sees_fees: false,
        })
    }

    /// The logs of `token` matching `topics` in blocks `lo..=hi`, splitting the range while
    /// Infura says it holds too many.
    async fn logs(&self, token: &str, topics: &Value, lo: u64, hi: u64) -> Result<Vec<Value>> {
        let mut out = Vec::new();
        let mut todo = vec![(lo, hi)];
        while let Some((a, b)) = todo.pop() {
            let v = self
                .rpc(
                    "eth_getLogs",
                    json!([{
                        "address": token,
                        "fromBlock": format!("0x{a:x}"),
                        "toBlock": format!("0x{b:x}"),
                        "topics": topics,
                    }]),
                )
                .await?;
            if let Some(e) = v.get("error") {
                let msg = e["message"].as_str().unwrap_or("error");
                // "query returned more than 10000 results" (code -32005).
                if (e["code"] == -32005 || msg.contains("more than")) && a < b {
                    let mid = a + (b - a) / 2;
                    todo.push((mid + 1, b));
                    todo.push((a, mid));
                    continue;
                }
                return Err(ProviderError::Unavailable {
                    source_name: self.name.clone(),
                    detail: format!("eth_getLogs {a}–{b}: {}", self.redact(msg)),
                });
            }
            let rows = v["result"]
                .as_array()
                .ok_or_else(|| self.bad(format!("eth_getLogs {a}–{b}: no list")))?;
            out.extend(rows.iter().cloned());
        }
        Ok(out)
    }

    /// The first block at whose end `token` held code (searched up to `until`, which must
    /// hold it). Its transfers cannot be older.
    async fn code_since(&self, token: &str, until: u64) -> Result<u64> {
        let has_code = |b: u64| async move {
            let c = self
                .call("eth_getCode", json!([token, format!("0x{b:x}")]))
                .await?;
            Ok::<bool, ProviderError>(c.as_str().is_some_and(|c| c != "0x"))
        };
        if !has_code(until).await? {
            // Destroyed later, or not a contract: search the whole window.
            return Ok(0);
        }
        let (mut lo, mut hi) = (0u64, until);
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            if has_code(mid).await? {
                hi = mid;
            } else {
                lo = mid + 1;
            }
        }
        Ok(lo)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn address_topics_are_padded_words() {
        assert_eq!(
            topic("0xdac17f958d2ee523a2206206994597c13d831ec7"),
            "0x000000000000000000000000dac17f958d2ee523a2206206994597c13d831ec7"
        );
    }
}
