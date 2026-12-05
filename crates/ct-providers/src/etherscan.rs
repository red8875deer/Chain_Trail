//! Ethereum address histories from Etherscan's account lists (API V2, the user's free key).
//!
//! Used for the trace's histories when the user has saved a key (ADR-0017): eth.blockscout.com
//! silently lacks the logs of some transactions (found by "Verify facts", DATA_SOURCES.md),
//! so a history read from it can miss transfers. Etherscan answers only histories and the
//! tip here; transactions, address facts and balances stay with Blockscout
//! ([`EthereumAccount`]).
//!
//! - Token histories: `tokentx` for one token contract.
//! - Native histories: `txlist` (ether of successful transactions; the fee of every
//!   transaction the address sent, failed ones too) merged with `txlistinternal` (successful
//!   internal transfers; `delegatecall`, `staticcall` and `callcode` move nothing).
//!
//! Etherscan cuts a list at 1,000 rows without saying so (asked for 2,000 or 10,000, status
//! "OK"; 2026-12-05), so lists are asked for 1,000 rows from a block: a full answer is used
//! up to the block before its last row ([`crate::window`]); a shorter one must be the end,
//! which is confirmed by asking for the row after it alone (one row cannot be cut).
//! Rows carry the transaction's position in its block; token rows carry no log index, so
//! transfers are numbered within their transaction in the list's order (the trace engine
//! matches sightings by transaction, counterparty and amount where sources number them
//! differently). Internal rows carry no position: it is taken from the same transaction's
//! `txlist` row, else from the node (`eth_getTransactionByHash` through Etherscan's proxy).
//!
//! The key is read for every request (saving or removing it in Settings applies at once),
//! sent only in the URL (Etherscan ignores headers) and removed from every error.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use ct_core::{
    AccountSummary, AccountTx, Address, Amount, Asset, Chain, FeePayment, HistoryPage,
    TokenBalance, Transfer, TransferKind,
};
use serde_json::Value;

use crate::account::{AccountProvider, FallbackAccount, normalize_tx_hash, require_chain};
use crate::error::{ProviderError, Result};
use crate::http::{HttpClient, Transport};
use crate::window::{self, Dir, Reach};

/// Rows asked for per list request: the most Etherscan returns at once.
pub const LIST_ROWS: usize = 1_000;
/// Cursor tag: cursors from other sources are refused as unsupported.
const CURSOR_TAG: &str = "es1";
/// Highest block asked for when a list is read to its end.
const END_BLOCK: u64 = 999_999_999;
/// Every transaction uses at least this much gas: a row saying less has an unknown fee.
const MIN_TX_GAS: u128 = 21_000;
/// Internal calls that run code without moving value.
const NOT_TRANSFERS: [&str; 3] = ["delegatecall", "staticcall", "callcode"];
/// Rate-limit answers (HTTP 200) waited out before giving up.
const RETRIES: u32 = 5;

/// Where the key comes from: called for every request; `None` (or empty) means no key.
pub type KeySource = Arc<dyn Fn() -> Option<String> + Send + Sync>;

/// Etherscan's account lists, for histories only.
pub struct Etherscan {
    name: String,
    base: String,
    key: KeySource,
    transport: Arc<dyn Transport>,
}

impl Etherscan {
    /// api.etherscan.io (V2, Ethereum mainnet).
    pub fn mainnet(key: KeySource, http: HttpClient) -> Self {
        Self::with_transport(
            "api.etherscan.io",
            "https://api.etherscan.io/v2/api",
            key,
            Arc::new(http),
        )
    }

    pub fn with_transport(
        name: impl Into<String>,
        base: impl Into<String>,
        key: KeySource,
        transport: Arc<dyn Transport>,
    ) -> Self {
        Etherscan {
            name: name.into(),
            base: base.into(),
            key,
            transport,
        }
    }

    /// The saved key, if any.
    pub fn key(&self) -> Option<String> {
        (self.key)().filter(|k| !k.trim().is_empty())
    }

    fn bad(&self, detail: impl Into<String>) -> ProviderError {
        ProviderError::BadResponse {
            source_name: self.name.clone(),
            detail: detail.into(),
        }
    }

    fn no_key(&self) -> ProviderError {
        ProviderError::Unsupported(format!("{}: no API key saved", self.name))
    }

    /// GET a query (key added) and decode it; rate-limit answers are waited out.
    async fn get(&self, query: &str) -> Result<Value> {
        let key = self.key().ok_or_else(|| self.no_key())?;
        let redact = |s: &str| s.replace(key.as_str(), "<key>");
        let url = format!("{}?chainid=1&{query}&apikey={key}", self.base);
        let mut wait = Duration::from_millis(1100);
        let mut attempt = 0;
        loop {
            let text = match self.transport.get_text(&self.name, &url).await {
                Ok(t) => t,
                Err(ProviderError::RateLimited(_)) => {
                    return Err(ProviderError::RateLimited(self.name.clone()));
                }
                Err(e) => {
                    return Err(ProviderError::Unavailable {
                        source_name: self.name.clone(),
                        detail: redact(&e.to_string()),
                    });
                }
            };
            let v: Value =
                serde_json::from_str(&text).map_err(|e| self.bad(format!("{query}: {e}")))?;
            let refused = v["status"] == "0" && v["message"] == "NOTOK";
            let why = v["result"].as_str().unwrap_or("refused").to_string();
            if refused && why.to_ascii_lowercase().contains("rate limit") {
                if attempt < RETRIES {
                    attempt += 1;
                    tokio::time::sleep(wait).await;
                    wait = (wait * 2).min(Duration::from_secs(10));
                    continue;
                }
                return Err(ProviderError::RateLimited(self.name.clone()));
            }
            if refused {
                return Err(ProviderError::Rejected {
                    source_name: self.name.clone(),
                    status: 200,
                    body: redact(&why),
                });
            }
            return Ok(v);
        }
    }

    /// The rows of a list answer ("No … found" is an empty list).
    async fn rows(&self, query: &str) -> Result<Vec<Value>> {
        let mut v = self.get(query).await?;
        let message = v["message"].as_str().unwrap_or_default().to_string();
        let status = v["status"].as_str().unwrap_or_default().to_string();
        match (status.as_str(), v["result"].take()) {
            ("1", Value::Array(rows)) => Ok(rows),
            ("0", Value::Array(rows))
                if rows.is_empty() && message.starts_with("No ") && message.ends_with(" found") =>
            {
                Ok(rows)
            }
            (_, result) => {
                let result: String = result.to_string().chars().take(200).collect();
                Err(self.bad(format!("{query}: {message}: {result}")))
            }
        }
    }

    /// A JSON-RPC call through the proxy module.
    async fn proxy(&self, action: &str, params: &str) -> Result<Value> {
        let mut v = self
            .get(&format!("module=proxy&action={action}{params}"))
            .await?;
        if let Some(e) = v.get("error") {
            return Err(self.bad(format!("{action}: {e}")));
        }
        Ok(v["result"].take())
    }

    /// One window of a list for `address` from block `from` (inclusive) to `to` (inclusive;
    /// `None`: the end), oldest first, and how far it is complete.
    async fn list_from(
        &self,
        action: &str,
        filter: &str,
        address: &Address,
        from: u64,
        to: Option<u64>,
    ) -> Result<(Vec<Value>, Reach)> {
        let end = to.unwrap_or(END_BLOCK);
        let q = format!(
            "module=account&action={action}&address={address}{filter}&startblock={from}&endblock={end}"
        );
        let rows = self
            .rows(&format!("{q}&page=1&offset={LIST_ROWS}&sort=asc"))
            .await?;
        if rows.len() > LIST_ROWS {
            return Err(self.bad(format!(
                "{action} for {address}: {} rows, asked for {LIST_ROWS}",
                rows.len()
            )));
        }
        let mut blocks = Vec::with_capacity(rows.len());
        for r in &rows {
            let b = block_of(r).ok_or_else(|| self.bad(format!("{action}: block {r}")))?;
            if b < blocks.last().copied().unwrap_or(from) || b > end {
                return Err(self.bad(format!(
                    "{action} for {address}: block {b} out of order, or outside blocks {from} to {end}"
                )));
            }
            blocks.push(b);
        }
        if rows.len() < LIST_ROWS {
            if !rows.is_empty() {
                let after = self
                    .rows(&format!("{q}&page={}&offset=1&sort=asc", rows.len() + 1))
                    .await?;
                if !after.is_empty() {
                    return Err(self.bad(format!(
                        "{action} for {address}: {} rows listed from block {from}, but there are more",
                        rows.len()
                    )));
                }
            }
            let reach = match to {
                None => Reach::End,
                Some(t) => Reach::Through(Some(t)),
            };
            return Ok((rows, reach));
        }
        let last = blocks[blocks.len() - 1];
        if blocks[0] == last {
            return Err(ProviderError::Unavailable {
                source_name: self.name.clone(),
                detail: format!(
                    "{action} for {address}: {LIST_ROWS} or more rows in block {last}, more than Etherscan lists at once"
                ),
            });
        }
        let kept = rows
            .into_iter()
            .zip(blocks)
            .filter(|(_, b)| *b < last)
            .map(|(r, _)| r)
            .collect();
        Ok((kept, window::complete_through(Dir::Asc, Some(last), None)))
    }

    /// A transaction's position in its block, from the node.
    async fn tx_position(&self, hash: &str, block: u64) -> Result<u32> {
        let t = self
            .proxy("eth_getTransactionByHash", &format!("&txhash={hash}"))
            .await?;
        let hex = |f: &str| {
            t[f].as_str()
                .and_then(|s| s.strip_prefix("0x"))
                .and_then(|s| u64::from_str_radix(s, 16).ok())
        };
        match (hex("blockNumber"), hex("transactionIndex")) {
            (Some(b), Some(i)) if b == block => {
                u32::try_from(i).map_err(|_| self.bad(format!("{hash}: position {i}")))
            }
            _ => Err(self.bad(format!(
                "{hash}: the node does not place it in block {block}: {t}"
            ))),
        }
    }

    fn address(&self, v: &Value, what: &str, hash: &str) -> Result<Option<Address>> {
        match v.as_str().map(str::trim) {
            None | Some("") => Ok(None),
            Some(s) => Address::parse(Chain::Ethereum, s)
                .map(Some)
                .map_err(|e| self.bad(format!("{hash}: {what} {s:?}: {e}"))),
        }
    }

    fn dec(&self, r: &Value, field: &str, hash: &str) -> Result<u128> {
        r[field]
            .as_str()
            .filter(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
            .and_then(|s| s.parse::<u128>().ok())
            .ok_or_else(|| self.bad(format!("{hash}: {field} is not a number: {}", r[field])))
    }

    fn row_hash(&self, r: &Value) -> Result<String> {
        normalize_tx_hash(Chain::Ethereum, r["hash"].as_str().unwrap_or_default())
            .map_err(|_| self.bad(format!("transaction hash {}", r["hash"])))
    }

    /// Oldest-first page of a native or token history from the cursor's block.
    async fn history_page(
        &self,
        address: &Address,
        token: Option<&Address>,
        cursor: Option<&str>,
    ) -> Result<HistoryPage> {
        let dir = Dir::Asc;
        let from = window::decode_cursor(&self.name, CURSOR_TAG, dir, cursor)?;
        let b = from.unwrap_or(0);
        let page = match token {
            Some(t) => {
                let (rows, h) = self
                    .list_from(
                        "tokentx",
                        &format!("&contractaddress={t}"),
                        address,
                        b,
                        None,
                    )
                    .await?;
                let mut page = self.token_page(address, t, &rows)?;
                page.next = next(dir, from, &rows, h);
                page
            }
            None => {
                let (txs, r1) = self.list_from("txlist", "", address, b, None).await?;
                let hi = match r1 {
                    Reach::End => None,
                    Reach::Through(Some(x)) => Some(x),
                    Reach::Through(None) => {
                        return Err(self.bad(format!("txlist for {address}: nothing complete")));
                    }
                };
                let (ints, r2) = self.list_from("txlistinternal", "", address, b, hi).await?;
                let h = window::horizon(dir, [r1, r2]);
                let mut page = self.native_page(address, &txs, &ints, h).await?;
                let rows: Vec<Value> = txs.into_iter().chain(ints).collect();
                page.next = next(dir, from, &rows, h);
                page
            }
        };
        Ok(page)
    }

    fn token_page(
        &self,
        address: &Address,
        token: &Address,
        rows: &[Value],
    ) -> Result<HistoryPage> {
        let mut transfers = Vec::with_capacity(rows.len());
        let mut ordinal: HashMap<String, u32> = HashMap::new();
        let mut skipped = 0usize;
        for r in rows {
            let hash = self.row_hash(r)?;
            let contract = self.address(&r["contractAddress"], "token", &hash)?;
            if contract.as_ref() != Some(token) {
                return Err(self.bad(format!(
                    "tokentx for {address}: a transfer of {} listed for {token}",
                    r["contractAddress"]
                )));
            }
            let n = ordinal.entry(hash.clone()).or_insert(0);
            let index = *n;
            *n += 1;
            let Some(asset) = token_asset(
                token,
                r["tokenSymbol"].as_str().unwrap_or_default(),
                r["tokenDecimal"].as_str().unwrap_or_default(),
            ) else {
                skipped += 1;
                continue;
            };
            let amount =
                match Amount::from_raw_str(r["value"].as_str().unwrap_or(""), asset.decimals) {
                    Ok(a) if a.raw > 0 => a,
                    // Moves nothing (zero-value transfers are a common address-poisoning trick).
                    Ok(_) => continue,
                    Err(_) => {
                        skipped += 1;
                        continue;
                    }
                };
            let (Some(from), Some(to)) = (
                self.address(&r["from"], "sender", &hash)?,
                self.address(&r["to"], "recipient", &hash)?,
            ) else {
                return Err(self.bad(format!("tokentx: {hash}: sender or recipient missing")));
            };
            transfers.push(Transfer {
                index,
                block_height: block_of(r).ok_or_else(|| self.bad(format!("{hash}: block")))?,
                tx_index: self.position(r, &hash)?,
                time: self.time(r, &hash)?,
                from,
                to,
                asset,
                amount,
                kind: TransferKind::Token,
                tx_hash: hash,
            });
        }
        if skipped > 0 {
            tracing::warn!(
                address = %address,
                skipped,
                "token transfers without decimals or with amounts beyond 128 bits skipped"
            );
        }
        sort(&mut transfers);
        Ok(HistoryPage {
            transfers,
            fees: Vec::new(),
            next: None,
        })
    }

    async fn native_page(
        &self,
        address: &Address,
        txs: &[Value],
        ints: &[Value],
        h: Reach,
    ) -> Result<HistoryPage> {
        let chain = Chain::Ethereum;
        let eth = Asset::native(chain);
        let mut transfers = Vec::new();
        let mut fees = Vec::new();
        // Position and success of the transactions listed on this page.
        let mut known: HashMap<String, (u32, bool)> = HashMap::new();
        for r in txs {
            let hash = self.row_hash(r)?;
            let block = block_of(r).ok_or_else(|| self.bad(format!("{hash}: block")))?;
            if !window::on_page(Dir::Asc, block, h) {
                continue;
            }
            let tx_index = self.position(r, &hash)?;
            let success = match r["isError"].as_str() {
                Some("0") => true,
                Some("1") => false,
                _ => return Err(self.bad(format!("txlist: {hash}: isError {}", r["isError"]))),
            };
            known.insert(hash.clone(), (tx_index, success));
            let time = self.time(r, &hash)?;
            let Some(from) = self.address(&r["from"], "sender", &hash)? else {
                return Err(self.bad(format!("txlist: {hash}: no sender")));
            };
            if &from == address {
                let gas_used = self.dec(r, "gasUsed", &hash)?;
                if gas_used < MIN_TX_GAS {
                    return Err(self.bad(format!(
                        "transaction {hash} reports gas used {gas_used} (every transaction uses \
                         at least {MIN_TX_GAS}); its fee is unknown"
                    )));
                }
                let amount = gas_used
                    .checked_mul(self.dec(r, "gasPrice", &hash)?)
                    .ok_or_else(|| self.bad(format!("{hash}: fee overflows")))?;
                if amount > 0 {
                    fees.push(FeePayment {
                        tx_hash: hash.clone(),
                        block_height: block,
                        tx_index,
                        time,
                        payer: from.clone(),
                        amount,
                    });
                }
            }
            let value = self.dec(r, "value", &hash)?;
            if !success || value == 0 {
                continue;
            }
            let to = match self.address(&r["to"], "recipient", &hash)? {
                Some(a) => a,
                None => match self.address(&r["contractAddress"], "created contract", &hash)? {
                    Some(c) => c,
                    None => continue,
                },
            };
            transfers.push(Transfer {
                tx_hash: hash,
                index: 0,
                block_height: block,
                tx_index,
                time,
                from,
                to,
                asset: eth.clone(),
                amount: Amount::new(value, eth.decimals),
                kind: TransferKind::Native,
            });
        }
        let mut ordinal: HashMap<String, u32> = HashMap::new();
        let mut looked_up: HashMap<String, u32> = HashMap::new();
        for r in ints {
            let hash = self.row_hash(r)?;
            let block = block_of(r).ok_or_else(|| self.bad(format!("{hash}: block")))?;
            if !window::on_page(Dir::Asc, block, h) {
                continue;
            }
            // Numbered in the list's order, after the transaction's own transfer (index 0).
            let n = ordinal.entry(hash.clone()).or_insert(0);
            *n += 1;
            let index = *n;
            let kind = r["type"].as_str().unwrap_or_default().to_ascii_lowercase();
            if r["isError"].as_str() != Some("0") || NOT_TRANSFERS.contains(&kind.as_str()) {
                continue;
            }
            // Nothing moves in a failed transaction.
            if known.get(&hash).is_some_and(|(_, ok)| !ok) {
                continue;
            }
            let value = self.dec(r, "value", &hash)?;
            if value == 0 {
                continue;
            }
            let from = self.address(&r["from"], "sender", &hash)?;
            let to = match self.address(&r["to"], "recipient", &hash)? {
                Some(a) => Some(a),
                None => self.address(&r["contractAddress"], "created contract", &hash)?,
            };
            let (Some(from), Some(to)) = (from, to) else {
                return Err(self.bad(format!(
                    "txlistinternal: {hash}: sender or recipient missing"
                )));
            };
            let tx_index = match known
                .get(&hash)
                .map(|(i, _)| *i)
                .or(looked_up.get(&hash).copied())
            {
                Some(i) => i,
                None => {
                    let i = self.tx_position(&hash, block).await?;
                    looked_up.insert(hash.clone(), i);
                    i
                }
            };
            transfers.push(Transfer {
                index,
                block_height: block,
                tx_index,
                time: self.time(r, &hash)?,
                from,
                to,
                asset: eth.clone(),
                amount: Amount::new(value, eth.decimals),
                kind: TransferKind::Internal,
                tx_hash: hash,
            });
        }
        sort(&mut transfers);
        fees.sort_by_key(|f| f.position());
        Ok(HistoryPage {
            transfers,
            fees,
            next: None,
        })
    }

    fn position(&self, r: &Value, hash: &str) -> Result<u32> {
        r["transactionIndex"]
            .as_str()
            .and_then(|s| s.parse().ok())
            .ok_or_else(|| {
                self.bad(format!(
                    "{hash}: transactionIndex {}",
                    r["transactionIndex"]
                ))
            })
    }

    fn time(&self, r: &Value, hash: &str) -> Result<u64> {
        r["timeStamp"]
            .as_str()
            .and_then(|s| s.parse().ok())
            .ok_or_else(|| self.bad(format!("{hash}: timeStamp {}", r["timeStamp"])))
    }
}

fn block_of(r: &Value) -> Option<u64> {
    r["blockNumber"].as_str()?.parse().ok()
}

fn token_asset(contract: &Address, symbol: &str, decimals: &str) -> Option<Asset> {
    let decimals: u8 = decimals.trim().parse().ok()?;
    let symbol = if symbol.trim().is_empty() {
        "?"
    } else {
        symbol.trim()
    };
    Some(Asset::token(
        Chain::Ethereum,
        contract.clone(),
        symbol,
        decimals,
    ))
}

/// The next page's cursor: after the last block that had a row on the page (rows that move
/// nothing included, so a run of them cannot hold the cursor in place), or after its horizon.
fn next(dir: Dir, from: Option<u64>, rows: &[Value], h: Reach) -> Option<String> {
    let most = rows
        .iter()
        .filter_map(block_of)
        .filter(|b| window::on_page(dir, *b, h))
        .max();
    window::next_key(dir, from, most, h).map(|k| window::encode_cursor(CURSOR_TAG, dir, k))
}

/// Chain order; within a transaction native, then internal, then token transfers.
fn sort(transfers: &mut [Transfer]) {
    let rank = |k: TransferKind| match k {
        TransferKind::Native => 0u8,
        TransferKind::Internal => 1,
        TransferKind::Token => 2,
    };
    transfers.sort_by(|a, b| {
        (
            a.block_height,
            a.tx_index,
            &a.tx_hash,
            rank(a.kind),
            a.index,
        )
            .cmp(&(
                b.block_height,
                b.tx_index,
                &b.tx_hash,
                rank(b.kind),
                b.index,
            ))
    });
}

#[async_trait]
impl AccountProvider for Etherscan {
    fn name(&self) -> &str {
        &self.name
    }

    fn chain(&self) -> Chain {
        Chain::Ethereum
    }

    async fn tip_height(&self) -> Result<u64> {
        let v = self.proxy("eth_blockNumber", "").await?;
        v.as_str()
            .and_then(|s| s.strip_prefix("0x"))
            .and_then(|s| u64::from_str_radix(s, 16).ok())
            .ok_or_else(|| self.bad(format!("eth_blockNumber: {v}")))
    }

    async fn account(&self, address: &Address) -> Result<AccountSummary> {
        Err(ProviderError::Unsupported(format!(
            "{}: address facts of {address}",
            self.name
        )))
    }

    async fn history(
        &self,
        address: &Address,
        token: Option<&Address>,
        cursor: Option<&str>,
    ) -> Result<HistoryPage> {
        require_chain(Chain::Ethereum, address)?;
        if let Some(t) = token {
            require_chain(Chain::Ethereum, t)?;
        }
        if self.key().is_none() {
            return Err(self.no_key());
        }
        self.history_page(address, token, cursor).await
    }

    async fn tx(&self, hash: &str) -> Result<AccountTx> {
        Err(ProviderError::Unsupported(format!(
            "{}: transaction {hash}",
            self.name
        )))
    }

    async fn recent(&self, address: &Address, _: Option<&str>) -> Result<HistoryPage> {
        Err(ProviderError::Unsupported(format!(
            "{}: recent activity of {address}",
            self.name
        )))
    }
}

/// Ethereum as the app reads it: histories from Etherscan while a key is saved, from
/// Blockscout otherwise; everything else from Blockscout. A history is never switched to the
/// other source part-way (each page cursor names its source), and a key-holding history is
/// never read from Blockscout instead: if Etherscan fails, the history fails (ADR-0017).
pub struct EthereumAccount {
    etherscan: Etherscan,
    rest: FallbackAccount,
    /// "api.etherscan.io and eth.blockscout.com".
    both: String,
}

impl EthereumAccount {
    pub fn new(etherscan: Etherscan, rest: FallbackAccount) -> Self {
        let both = format!("{} (histories) and {}", etherscan.name(), rest.name());
        EthereumAccount {
            etherscan,
            rest,
            both,
        }
    }

    fn keyed(&self) -> bool {
        self.etherscan.key().is_some()
    }
}

#[async_trait]
impl AccountProvider for EthereumAccount {
    fn name(&self) -> &str {
        if self.keyed() {
            &self.both
        } else {
            self.rest.name()
        }
    }

    fn chain(&self) -> Chain {
        Chain::Ethereum
    }

    fn history_source(&self) -> String {
        if self.keyed() {
            self.etherscan.name().to_string()
        } else {
            self.rest.history_source()
        }
    }

    async fn tip_height(&self) -> Result<u64> {
        self.rest.tip_height().await
    }

    async fn account(&self, address: &Address) -> Result<AccountSummary> {
        self.rest.account(address).await
    }

    async fn history(
        &self,
        address: &Address,
        token: Option<&Address>,
        cursor: Option<&str>,
    ) -> Result<HistoryPage> {
        let ours = match cursor {
            None => self.keyed(),
            Some(c) => c.trim().starts_with(&format!("{CURSOR_TAG}:")),
        };
        if ours {
            self.etherscan.history(address, token, cursor).await
        } else {
            self.rest.history(address, token, cursor).await
        }
    }

    async fn tx(&self, hash: &str) -> Result<AccountTx> {
        self.rest.tx(hash).await
    }

    async fn recent(&self, address: &Address, cursor: Option<&str>) -> Result<HistoryPage> {
        self.rest.recent(address, cursor).await
    }

    async fn token_balances(&self, address: &Address) -> Result<Vec<TokenBalance>> {
        self.rest.token_balances(address).await
    }
}

#[cfg(test)]
mod tests;
