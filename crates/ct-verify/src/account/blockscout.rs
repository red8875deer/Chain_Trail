//! eth.blockscout.com as the second index for Ethereum traces read from Etherscan (ADR-0018):
//! another operator's index, read with this crate's own requests and parsing (REST API v2,
//! no key, 180 requests a minute in Nov 2026), never the trace's cache.
//!
//! Blockscout is known to be wrong on some facts (DATA_SOURCES.md, "Found by these checks"):
//! it lacks the logs of some 2020 transactions, reports wrong gas used (so wrong fees) for
//! others, and has not processed the internal transfers of blocks before 4,000,000 and of
//! block 23,397,594. So:
//! - its contradiction alone leaves a fact "not verified", never "wrong"
//!   ([`FactSource::may_be_wrong`]);
//! - it does not claim to see internal transfers in unprocessed blocks;
//! - WETH deposits and withdrawals, which it lists as token mints and burns (they are no
//!   `Transfer` events), are optional moves.
//!
//! Whole histories come from its Etherscan-compatible lists ([`EthRpc::blockscout_lists`]).

use std::sync::Arc;

use async_trait::async_trait;
use ct_core::{Chain, TransferKind};
use ct_providers::{HttpClient, ProviderError, Result, Transport};
use serde_json::Value;

use super::eth::{BLOCKSCOUT_EARLY_END, EthRpc};
use super::facts::{Activity, FactSource, HistoryFacts, Move, Sees, Span, TxFacts};

/// eth.blockscout.com's REST API.
pub const BLOCKSCOUT_API: &str = "https://eth.blockscout.com";
/// Single later blocks whose internal transfers Blockscout had not processed (December 2026).
const UNPROCESSED_BLOCKS: [u64; 1] = [23_397_594];
const WETH: &str = "0xc02aaa39b223fe8d0a0e5c4f27ead9083c756cc2";
const ZERO: &str = "0x0000000000000000000000000000000000000000";
/// Every transaction uses at least this much gas: Blockscout reports less for some 2020
/// transactions, whose fee it then does not know.
const MIN_TX_GAS: u128 = 21_000;
/// Pages read of one transaction's token or internal transfers (50 rows each).
const MAX_TX_PAGES: usize = 40;
/// Activity is counted row by row up to this many (Blockscout's counters are only lower
/// bounds above 50): enough for the first busy-wallet band.
const MAX_COUNTED: u64 = 1_000;
/// Calls that move no ether of their own.
const NOT_TRANSFERS: [&str; 3] = ["delegatecall", "staticcall", "callcode"];

pub struct Blockscout {
    base: String,
    transport: Arc<dyn Transport>,
    lists: EthRpc,
}

impl Blockscout {
    /// `base`: the REST API's root; `lists`: its Etherscan-compatible API (`…/api`).
    pub fn with(
        base: impl Into<String>,
        lists: impl Into<String>,
        transport: Arc<dyn Transport>,
    ) -> Self {
        Blockscout {
            base: base.into(),
            lists: EthRpc::blockscout_lists_with(lists, transport.clone()),
            transport,
        }
    }

    pub fn mainnet(http: HttpClient) -> Self {
        Self::with(BLOCKSCOUT_API, super::eth::BLOCKSCOUT_LISTS, Arc::new(http))
    }

    fn bad(&self, detail: impl Into<String>) -> ProviderError {
        ProviderError::BadResponse {
            source_name: self.name().to_string(),
            detail: detail.into(),
        }
    }

    /// GET a path; `None` when Blockscout does not know it (HTTP 404).
    async fn get(&self, path: &str) -> Result<Option<Value>> {
        let url = format!("{}{path}", self.base);
        match self.transport.get_text(self.name(), &url).await {
            Ok(t) => serde_json::from_str(&t)
                .map(Some)
                .map_err(|e| self.bad(format!("{path}: {e}"))),
            Err(ProviderError::NotFound(_)) => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// Every row of a paged list (`items`, continued by `next_page_params`), at most `pages`
    /// pages; more is an error, never a short list.
    async fn paged(&self, path: &str, pages: usize) -> Result<Vec<Value>> {
        let mut rows = Vec::new();
        let mut next: Option<String> = None;
        for _ in 0..pages {
            let p = match &next {
                None => path.to_string(),
                Some(q) => format!("{path}{}{q}", if path.contains('?') { '&' } else { '?' }),
            };
            let Some(mut v) = self.get(&p).await? else {
                return Ok(rows);
            };
            match v["items"].take() {
                Value::Array(items) => rows.extend(items),
                other => return Err(self.bad(format!("{p}: no items: {other}"))),
            }
            match v["next_page_params"].as_object() {
                Some(m) if !m.is_empty() => next = Some(query_string(m)),
                _ => return Ok(rows),
            }
        }
        Err(ProviderError::Unavailable {
            source_name: self.name().to_string(),
            detail: format!("{path}: more than {pages} pages"),
        })
    }

    /// Rows of a newest-first list up to block `to_block`, counted up to `n`: the first page
    /// starts at that block (`start`: the keyset that does), so later rows are never read.
    /// `None` when [`MAX_COUNTED`] rows cannot tell.
    async fn count_to(
        &self,
        path: &str,
        start: &str,
        n: u64,
        to_block: u64,
    ) -> Result<Option<u64>> {
        let mut counted = 0u64;
        let mut seen = 0u64;
        let mut next: Option<String> = Some(start.to_string());
        loop {
            let p = match &next {
                None => path.to_string(),
                Some(q) => format!("{path}{}{q}", if path.contains('?') { '&' } else { '?' }),
            };
            let Some(mut v) = self.get(&p).await? else {
                return Ok(Some(counted));
            };
            let Value::Array(items) = v["items"].take() else {
                return Err(self.bad(format!("{p}: no items")));
            };
            for r in &items {
                seen += 1;
                // Pending transactions have no block yet: not counted.
                let b = r["block_number"].as_u64().or_else(|| r["block"].as_u64());
                if b.is_some_and(|b| b <= to_block) {
                    counted += 1;
                }
            }
            if counted >= n {
                return Ok(Some(counted));
            }
            match v["next_page_params"].as_object() {
                Some(m) if !m.is_empty() => next = Some(query_string(m)),
                _ => return Ok(Some(counted)),
            }
            if seen >= MAX_COUNTED {
                return Ok(None);
            }
        }
    }

    fn address(v: &Value) -> Option<String> {
        v["hash"]
            .as_str()
            .filter(|s| s.len() == 42 && s.starts_with("0x"))
            .map(str::to_ascii_lowercase)
    }

    fn dec(&self, v: &Value, what: &str) -> Result<u128> {
        v.as_str()
            .filter(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
            .and_then(|s| s.parse().ok())
            .ok_or_else(|| self.bad(format!("{what}: {v}")))
    }
}

#[async_trait]
impl FactSource for Blockscout {
    fn name(&self) -> &str {
        "eth.blockscout.com"
    }

    fn chain(&self) -> Chain {
        Chain::Ethereum
    }

    fn may_be_wrong(&self) -> bool {
        true
    }

    async fn tx(&self, hash: &str, _block: Option<u64>) -> Result<Option<TxFacts>> {
        let hash = hash.trim().to_ascii_lowercase();
        let Some(t) = self.get(&format!("/api/v2/transactions/{hash}")).await? else {
            // An index that lacks a transaction says nothing about the chain.
            return Err(ProviderError::Unavailable {
                source_name: self.name().to_string(),
                detail: format!("{hash}: not in Blockscout's index"),
            });
        };
        let Some(height) = t["block_number"].as_u64().or_else(|| t["block"].as_u64()) else {
            return Err(ProviderError::Unavailable {
                source_name: self.name().to_string(),
                detail: format!("{hash}: not in a block here"),
            });
        };
        let success = match t["status"].as_str() {
            Some("ok") => true,
            Some("error") => false,
            other => {
                return Err(ProviderError::Unavailable {
                    source_name: self.name().to_string(),
                    detail: format!("{hash}: status {other:?}"),
                });
            }
        };
        let gas_used = t["gas_used"].as_str().and_then(|g| g.parse::<u128>().ok());
        // Its fee, unless its gas used is impossible (then it does not know the fee).
        let fee = match (gas_used, t["fee"]["value"].as_str()) {
            (Some(g), Some(_)) if g >= MIN_TX_GAS => Some(self.dec(&t["fee"]["value"], "fee")?),
            _ => None,
        };
        let from = Self::address(&t["from"]);
        let mut moves = Vec::new();
        if success {
            let value = self.dec(&t["value"], "value")?;
            let to = Self::address(&t["to"]).or_else(|| Self::address(&t["created_contract"]));
            if let (true, Some(f), Some(to)) = (value > 0, from.clone(), to) {
                moves.push(Move {
                    kind: TransferKind::Native,
                    from: f,
                    to,
                    token: None,
                    amount: value,
                    optional: false,
                });
            }
            let tokens = self
                .paged(
                    &format!("/api/v2/transactions/{hash}/token-transfers"),
                    MAX_TX_PAGES,
                )
                .await?;
            for r in tokens {
                if r["token"]["type"].as_str() != Some("ERC-20") {
                    continue;
                }
                let token = r["token"]["address_hash"]
                    .as_str()
                    .or_else(|| r["token"]["address"].as_str())
                    .map(str::to_ascii_lowercase);
                let (Some(f), Some(to), Some(token)) =
                    (Self::address(&r["from"]), Self::address(&r["to"]), token)
                else {
                    continue;
                };
                let Ok(amount) = self.dec(&r["total"]["value"], "token amount") else {
                    continue;
                };
                // WETH deposits and withdrawals: no `Transfer` event.
                let optional = token == WETH && (f == ZERO || to == ZERO);
                moves.push(Move {
                    kind: TransferKind::Token,
                    from: f,
                    to,
                    token: Some(token),
                    amount,
                    optional,
                });
            }
            let internals = self
                .paged(
                    &format!("/api/v2/transactions/{hash}/internal-transactions"),
                    MAX_TX_PAGES,
                )
                .await?;
            for r in internals {
                // Index 0 is the transaction's own call, reported above.
                if r["index"].as_u64() == Some(0) || r["success"].as_bool() != Some(true) {
                    continue;
                }
                let kind = |f: &str| r[f].as_str().unwrap_or_default().to_ascii_lowercase();
                if NOT_TRANSFERS.contains(&kind("call_type").as_str())
                    || NOT_TRANSFERS.contains(&kind("type").as_str())
                {
                    continue;
                }
                let amount = self.dec(&r["value"], "internal value")?;
                let to = Self::address(&r["to"]).or_else(|| Self::address(&r["created_contract"]));
                if let (true, Some(f), Some(to)) = (amount > 0, Self::address(&r["from"]), to) {
                    moves.push(Move {
                        kind: TransferKind::Internal,
                        from: f,
                        to,
                        token: None,
                        amount,
                        optional: false,
                    });
                }
            }
        }
        let processed = height >= BLOCKSCOUT_EARLY_END && !UNPROCESSED_BLOCKS.contains(&height);
        Ok(Some(TxFacts {
            block_height: height,
            time: t["timestamp"].as_str().and_then(parse_utc),
            tx_index: t["position"].as_u64().and_then(|p| u32::try_from(p).ok()),
            success,
            from,
            fee,
            moves,
            sees: Sees {
                native: true,
                internal: processed,
                token: true,
            },
        }))
    }

    async fn is_contract(&self, address: &str) -> Result<bool> {
        let a = address.trim().to_ascii_lowercase();
        let Some(v) = self.get(&format!("/api/v2/addresses/{a}")).await? else {
            // Never seen: no code.
            return Ok(false);
        };
        // An EIP-7702 delegation is still a key holder's account.
        let delegated = v["proxy_type"].as_str() == Some("eip7702");
        Ok(v["is_contract"].as_bool() == Some(true) && !delegated)
    }

    async fn history(
        &self,
        address: &str,
        token: Option<&str>,
        span: Span,
    ) -> Result<HistoryFacts> {
        self.lists.history(address, token, span).await
    }

    /// Exact when Blockscout's tab counter says 50 or fewer; otherwise counted row by row up
    /// to [`MAX_COUNTED`] (rows after `to_block` left out); beyond that only its counters'
    /// lower bound can say "at least" (they count to now, not to `to_block`).
    async fn activity_at_least(
        &self,
        address: &str,
        kind: Activity,
        n: u64,
        to_block: u64,
    ) -> Result<bool> {
        let a = address.trim().to_ascii_lowercase();
        // Keysets that start a newest-first list at `to_block` (rows before position 0 of the
        // next block).
        let next = to_block.saturating_add(1);
        let (field, list, start) = match kind {
            Activity::Transactions => (
                "transactions_count",
                format!("/api/v2/addresses/{a}/transactions"),
                format!(
                    "block_number={next}&index=0&hash=0x{}&inserted_at=1970-01-01T00%3A00%3A00Z&value=0&fee=0",
                    "0".repeat(64)
                ),
            ),
            Activity::TokenTransfers => (
                "token_transfers_count",
                format!("/api/v2/addresses/{a}/token-transfers?type=ERC-20"),
                format!("block_number={next}&index=0"),
            ),
        };
        let num = |v: &Value| {
            v.as_u64()
                .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
        };
        let tabs = self
            .get(&format!("/api/v2/addresses/{a}/tabs-counters"))
            .await?
            .and_then(|v| num(&v[field]))
            .unwrap_or(0);
        if tabs <= 50 && tabs < n {
            // Exact, and token transfers of every kind: no more ERC-20 ones than this.
            return Ok(false);
        }
        if n <= MAX_COUNTED
            && let Some(c) = self.count_to(&list, &start, n, to_block).await?
        {
            return Ok(c >= n);
        }
        // Above what rows are counted: its Etherscan-compatible lists give row `n` alone (the
        // busy-wallet bands, 10,000, checked 2026-12-06). Fewer ERC-20 transfers says nothing
        // of the other kinds, so only "at least" is taken from that list.
        let action = match kind {
            Activity::Transactions => "txlist",
            Activity::TokenTransfers => "tokentx",
        };
        match self.lists.row_exists(action, &a, n, to_block).await {
            Ok(true) => return Ok(true),
            Ok(false) if kind == Activity::Transactions => return Ok(false),
            _ => {}
        }
        // Token transfers of every kind: no lower bound of the ERC-20 ones.
        if kind == Activity::Transactions {
            let counters = self
                .get(&format!("/api/v2/addresses/{a}/counters"))
                .await?
                .and_then(|v| num(&v[field]))
                .unwrap_or(0);
            if counters.max(tabs) >= n {
                return Ok(true);
            }
        }
        Err(ProviderError::Unavailable {
            source_name: self.name().to_string(),
            detail: format!(
                "cannot tell whether {a} has {n} or more movements (its counters are lower bounds)"
            ),
        })
    }
}

/// `next_page_params` as a query string.
fn query_string(m: &serde_json::Map<String, Value>) -> String {
    m.iter()
        .map(|(k, v)| {
            let v = match v {
                Value::String(s) => s.clone(),
                Value::Null => String::new(),
                other => other.to_string(),
            };
            format!("{}={}", encode(k), encode(&v))
        })
        .collect::<Vec<_>>()
        .join("&")
}

fn encode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// `2024-09-20T19:55:23.000000Z` as Unix seconds.
fn parse_utc(s: &str) -> Option<u64> {
    let (date, time) = s.trim_end_matches('Z').split_once('T')?;
    let mut d = date.split('-').map(|x| x.parse::<i64>().ok());
    let (y, mo, da) = (d.next()??, d.next()??, d.next()??);
    let time = time.split('.').next()?;
    let mut t = time.split(':').map(|x| x.parse::<i64>().ok());
    let (h, mi, se) = (t.next()??, t.next()??, t.next()??);
    // Days from 1970-01-01 (Howard Hinnant's days_from_civil).
    let y = if mo <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (mo + 9) % 12;
    let doy = (153 * mp + 2) / 5 + da - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    u64::try_from(days * 86_400 + h * 3_600 + mi * 60 + se).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utc_times() {
        assert_eq!(
            parse_utc("2024-09-20T19:55:23.000000Z"),
            Some(1_726_862_123)
        );
        assert_eq!(parse_utc("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(parse_utc("2024-02-29T00:00:00.000Z"), Some(1_709_164_800));
        assert_eq!(parse_utc("garbage"), None);
    }

    #[test]
    fn page_params_are_encoded() {
        let m = serde_json::json!({"block_number": 5, "inserted_at": "2024-01-01T00:00:00Z", "x": null});
        assert_eq!(
            query_string(m.as_object().unwrap()),
            "block_number=5&inserted_at=2024-01-01T00%3A00%3A00Z&x="
        );
    }
}
