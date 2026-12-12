//! Ethereum from Alchemy (the user's free key; ADR-0023): every Ethereum read of the app, and
//! of Arbitrum One, OP Mainnet and Base with the same key ([`Network`], ADR-0026).
//! "Verify facts" checks what it reads against Infura. Without a key every call fails with
//! [`ProviderError::KeyRequired`].
//!
//! The key goes only to Alchemy's host, as `Authorization: Bearer <key>` (never in a URL),
//! and is read for every request (saving or removing it in Settings applies at once).
//! Requests are paced to stay under the free plan's 300 compute units a second
//! ([`CU_PER_SECOND`]); node answers needed for many transactions are asked in batches.
//!
//! Histories come from the Transfers API (`alchemy_getAssetTransfers`), read from and to the
//! address, 1,000 rows a request. Its page keys live 10 minutes, so pages are windows of
//! blocks ([`crate::window`]): a full answer is used up to the block before its last row; a
//! block with more rows than one answer is read whole by following the page key at once.
//! Cursors are block numbers.
//!
//! - Token histories: `erc20` rows of one contract, numbered by log index. Log indexes run
//!   through the whole block, so (block, log index) is chain order; the rows do not say where
//!   the transaction sits in its block (`tx_index` 0, as [`Transfer`] allows).
//! - Native histories: `external` and `internal` rows (zero-value sent transactions too, so
//!   every successful sent transaction is seen), each transaction's position, success and fee
//!   from its receipt (asked in batches). The Transfers API never lists a failed transaction
//!   (DATA_SOURCES.md, "Trial"), so **the sent count is checked by the nonce**: the nonce at the
//!   page's last block minus the one before its first block is how many transactions the
//!   address sent in between; each one not listed is found from the node (binary search of the
//!   nonce over the blocks, then the block's transactions) and added as a fee. If one cannot be
//!   found, or turns out to have moved ether, the page is an error, never a short history.
//! - WETH histories: see [`weth`].
//! - Rollups (ADR-0026): where internal transfers are not listed (Arbitrum One, OP Mainnet),
//!   native histories hold external rows only; on every rollup each native page is checked
//!   against the address's balance before and after it, and ether the balance shows moving
//!   that the page does not list is reported in [`HistoryPage::unlisted`]. OP Stack deposit
//!   transactions credit their sender with the ether they bring (`mint`): listed as a transfer
//!   from the zero address (see [`deposit_mints`]).
//!
//! Transactions, address facts, token balances and recent activity: see [`reads`].

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use ct_core::{
    AccountSummary, AccountTx, Address, Amount, Asset, Chain, FeePayment, HistoryPage,
    TokenBalance, Transfer, TransferKind,
};
use serde_json::{Value, json};

use crate::account::{AccountProvider, KeySource, normalize_tx_hash, require_chain};
use crate::error::{ProviderError, Result};
use crate::evm::{self, hex_u64, hex_u128};
use crate::http::{HttpClient, Transport};
use crate::network::{self, Network};
use crate::window::{self, Dir, Reach};

mod arrivals;
mod finalizations;
mod reads;
mod replaced;
mod synapse;
mod weth;
mod wormhole;
mod zk_chains;
pub use arrivals::underived_reason;
pub use reads::MAX_BALANCE_TOKENS;

/// Alchemy's Ethereum mainnet host: the key goes only here (and to the rollups' hosts,
/// [`Network`]).
pub const ALCHEMY_HOST: &str = "eth-mainnet.g.alchemy.com";
pub const ALCHEMY_URL: &str = "https://eth-mainnet.g.alchemy.com/v2";
/// What a missing key says, wherever Ethereum (or rollup) data is asked for.
pub const KEY_REQUIRED: &str = "Ethereum, Arbitrum, OP Mainnet and Base data come from Alchemy and need your free Alchemy API key: add it in Settings (create one at alchemy.com, Apps → Create new app). Bitcoin and Tron need no key.";
/// Compute units spent a second at most: the free plan allows 300.
pub const CU_PER_SECOND: f64 = 250.0;
/// Rows asked for per Transfers API request: the most it returns at once.
pub(crate) const PAGE_ROWS: usize = 1_000;
/// Requests followed by page key for one window at most (a block with more rows than this
/// many answers cannot be listed).
const MAX_FOLLOW: usize = 100;
/// Node calls in one batch: 10 × 20 compute units.
const BATCH: usize = 10;
/// Cursor tag: cursors from other sources are refused as unsupported.
const CURSOR_TAG: &str = "al1";
/// "Too many compute units" answers waited out before giving up.
const RETRIES: u32 = 5;

/// Compute units a call costs (Alchemy's table; unknown methods counted high).
fn cost(method: &str) -> u32 {
    match method {
        "alchemy_getAssetTransfers" => 120,
        "alchemy_getTokenBalances" | "alchemy_getTokenMetadata" | "eth_call" => 30,
        _ => 20,
    }
}

/// Kind of a Transfers API row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Cat {
    External,
    Internal,
    Erc20,
}

/// One row of `alchemy_getAssetTransfers`.
#[derive(Debug, Clone)]
pub(crate) struct Row {
    pub uid: String,
    pub hash: String,
    pub block: u64,
    pub time: u64,
    pub cat: Cat,
    pub from: Address,
    /// `None` for a contract creation.
    pub to: Option<Address>,
    /// The token contract (`erc20`).
    pub token: Option<Address>,
    /// `None` beyond 128 bits (token spam).
    pub raw: Option<u128>,
    /// `erc20`: the log index.
    pub log_index: Option<u32>,
    /// `internal`: the call's place in the transaction's call tree (`1_4_0`).
    pub path: Vec<u32>,
}

/// Ethereum (or a rollup) from Alchemy: histories, transactions, address facts, balances.
pub struct Alchemy {
    net: Network,
    name: String,
    url: String,
    key: KeySource,
    transport: Arc<dyn Transport>,
    /// Symbol and decimals of tokens, by contract (`None`: not a usable ERC-20).
    tokens: Mutex<HashMap<Address, Option<Asset>>>,
    /// When the next request may start, and compute units a second (0: unpaced).
    next: Mutex<Instant>,
    cu_rate: f64,
    /// Contract names from verified source (ADR-0024); `None`: contracts stay unnamed.
    names: Option<Arc<crate::Sourcify>>,
    /// Rows asked for per history request ([`PAGE_ROWS`] unless made smaller).
    page_rows: usize,
}

impl Alchemy {
    /// eth-mainnet.g.alchemy.com.
    pub fn mainnet(key: KeySource, http: HttpClient) -> Self {
        Self::on(network::ETHEREUM, key, http)
    }

    /// The network's Alchemy host.
    pub fn on(net: Network, key: KeySource, http: HttpClient) -> Self {
        Self::with_transport(net.alchemy_host, net.alchemy_url(), key, Arc::new(http)).network(net)
    }

    /// Read `net` (the transport's answers must be that network's).
    pub fn network(mut self, net: Network) -> Self {
        self.net = net;
        self
    }

    /// The chain read.
    pub(crate) fn chain_id(&self) -> Chain {
        self.net.chain
    }

    /// The Transfers API categories of `wanted` this network lists (`internal` only where
    /// [`Network::lists_internal`]).
    pub(crate) fn categories(&self, wanted: &[&str]) -> Vec<String> {
        wanted
            .iter()
            .filter(|c| self.net.lists_internal || **c != "internal")
            .map(|c| c.to_string())
            .collect()
    }

    pub fn with_transport(
        name: impl Into<String>,
        url: impl Into<String>,
        key: KeySource,
        transport: Arc<dyn Transport>,
    ) -> Self {
        Alchemy {
            net: network::ETHEREUM,
            name: name.into(),
            url: url.into(),
            key,
            transport,
            tokens: Mutex::new(HashMap::new()),
            next: Mutex::new(Instant::now()),
            cu_rate: CU_PER_SECOND,
            names: None,
            page_rows: PAGE_ROWS,
        }
    }

    /// Smaller history pages (at least 1, at most [`PAGE_ROWS`] rows a request): a trace that
    /// reads only the start of busy histories (the short-trace set, ADR-0035) then reads, and
    /// leaves to be checked, fewer transactions. Pages still end on whole blocks.
    pub fn with_page_rows(mut self, rows: usize) -> Self {
        self.page_rows = rows.clamp(1, PAGE_ROWS);
        self
    }

    /// Name contracts from their verified source on Sourcify (ADR-0024).
    pub fn with_names(mut self, names: Arc<crate::Sourcify>) -> Self {
        self.names = Some(names);
        self
    }

    /// No pacing: for replaying saved answers in tests, never for live requests.
    pub fn unpaced(mut self) -> Self {
        self.cu_rate = 0.0;
        self
    }

    /// The saved key, if any.
    pub fn key(&self) -> Option<String> {
        (self.key)()
            .map(|k| k.trim().to_string())
            .filter(|k| !k.is_empty())
    }

    pub(crate) fn bad(&self, detail: impl Into<String>) -> ProviderError {
        ProviderError::BadResponse {
            source_name: self.name.clone(),
            detail: detail.into(),
        }
    }

    pub(crate) fn unavailable(&self, detail: impl Into<String>) -> ProviderError {
        ProviderError::Unavailable {
            source_name: self.name.clone(),
            detail: detail.into(),
        }
    }

    fn no_key(&self) -> ProviderError {
        ProviderError::KeyRequired(KEY_REQUIRED.to_string())
    }

    pub(crate) fn need_key(&self) -> Result<String> {
        self.key().ok_or_else(|| self.no_key())
    }

    /// Wait until `units` compute units may be spent.
    async fn pace(&self, units: u32) {
        if self.cu_rate <= 0.0 {
            return;
        }
        let wait = {
            let mut next = self.next.lock().unwrap_or_else(|e| e.into_inner());
            let now = Instant::now();
            let start = (*next).max(now);
            *next = start + Duration::from_secs_f64(f64::from(units) / self.cu_rate);
            start - now
        };
        if !wait.is_zero() {
            tokio::time::sleep(wait).await;
        }
    }

    /// POST a JSON-RPC body costing `units`; "too many compute units" answers (HTTP 429, or
    /// an error object saying so) are waited out.
    async fn post(&self, body: &Value, units: u32) -> Result<Value> {
        let key = self.need_key()?;
        let redact = |s: &str| s.replace(key.as_str(), "<key>");
        let text_body = body.to_string();
        let mut wait = Duration::from_millis(1000);
        let mut attempt = 0;
        loop {
            self.pace(units).await;
            let text = match self
                .transport
                .post_json_text_bearer(&self.name, &self.url, &text_body, &key)
                .await
            {
                Ok(t) => t,
                Err(ProviderError::RateLimited(_)) => {
                    return Err(ProviderError::RateLimited(self.name.clone()));
                }
                Err(ProviderError::Rejected {
                    source_name,
                    status,
                    body,
                }) => {
                    return Err(ProviderError::Rejected {
                        source_name,
                        status,
                        body: redact(&body),
                    });
                }
                Err(e) => return Err(self.unavailable(redact(&e.to_string()))),
            };
            let v: Value = serde_json::from_str(&text).map_err(|e| {
                self.bad(format!(
                    "{e}: {}",
                    redact(&text.chars().take(200).collect::<String>())
                ))
            })?;
            let limited = |e: &Value| {
                e["code"].as_i64() == Some(429)
                    || e["message"]
                        .as_str()
                        .is_some_and(|m| m.contains("compute units") || m.contains("rate limit"))
            };
            let any_limited = match &v {
                Value::Array(items) => items.iter().any(|i| limited(&i["error"])),
                o => limited(&o["error"]),
            };
            if any_limited {
                if attempt < RETRIES {
                    attempt += 1;
                    tokio::time::sleep(wait).await;
                    wait = (wait * 2).min(Duration::from_secs(10));
                    continue;
                }
                return Err(ProviderError::RateLimited(self.name.clone()));
            }
            return Ok(v);
        }
    }

    /// One JSON-RPC call; an error answer is a bad response naming the method.
    pub(crate) async fn call(&self, method: &str, params: Value) -> Result<Value> {
        let body = json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params});
        let mut v = self.post(&body, cost(method)).await?;
        if let Some(e) = v.get("error") {
            return Err(self.bad(format!("{method}: {e}")));
        }
        Ok(v["result"].take())
    }

    /// Several calls, [`BATCH`] to a request; the results in the calls' order.
    pub(crate) async fn batch(&self, calls: &[(&str, Value)]) -> Result<Vec<Value>> {
        let mut out = Vec::with_capacity(calls.len());
        for chunk in calls.chunks(BATCH) {
            let body: Vec<Value> = chunk
                .iter()
                .enumerate()
                .map(|(i, (m, p))| json!({"jsonrpc": "2.0", "id": i, "method": m, "params": p}))
                .collect();
            let units = chunk.iter().map(|(m, _)| cost(m)).sum();
            let v = self.post(&Value::Array(body), units).await?;
            let Value::Array(items) = v else {
                return Err(self.bad(format!("batch answer: {v}")));
            };
            let mut by_id: BTreeMap<u64, Value> = BTreeMap::new();
            for mut item in items {
                let id = item["id"]
                    .as_u64()
                    .ok_or_else(|| self.bad(format!("batch item without id: {item}")))?;
                if let Some(e) = item.get("error") {
                    let method = chunk.get(id as usize).map_or("?", |c| c.0);
                    return Err(self.bad(format!("{method}: {e}")));
                }
                by_id.insert(id, item["result"].take());
            }
            for i in 0..chunk.len() {
                out.push(
                    by_id
                        .remove(&(i as u64))
                        .ok_or_else(|| self.bad(format!("batch answer lacks item {i}")))?,
                );
            }
        }
        Ok(out)
    }

    pub(crate) async fn tip(&self) -> Result<u64> {
        let v = self.call("eth_blockNumber", json!([])).await?;
        hex_u64(&v).ok_or_else(|| self.bad(format!("eth_blockNumber: {v}")))
    }

    /// Whether `address` holds contract code now (an EIP-7702 delegation is not a contract).
    pub(crate) async fn is_contract(&self, address: &Address) -> Result<bool> {
        Ok(self.code_hash(address).await?.is_some())
    }

    /// Keccak-256 of the address's code now; `None` for an address without contract code
    /// (an EOA, or one that only delegates, EIP-7702).
    pub(crate) async fn code_hash(&self, address: &Address) -> Result<Option<String>> {
        let code = self
            .call("eth_getCode", json!([address.as_str(), "latest"]))
            .await?;
        let code = code
            .as_str()
            .ok_or_else(|| self.bad(format!("eth_getCode for {address}: {code}")))?
            .to_ascii_lowercase();
        if code == "0x" || code.starts_with(evm::DELEGATION_PREFIX) {
            return Ok(None);
        }
        crate::sourcify::code_hash(&code)
            .map(Some)
            .ok_or_else(|| self.bad(format!("eth_getCode for {address}: not hex")))
    }

    /// The address's nonce after block `block`: transactions it sent up to it.
    async fn nonce_at(&self, address: &Address, block: u64) -> Result<u64> {
        if block == 0 {
            return Ok(0);
        }
        let v = self
            .call(
                "eth_getTransactionCount",
                json!([address.as_str(), format!("0x{block:x}")]),
            )
            .await?;
        hex_u64(&v).ok_or_else(|| self.bad(format!("eth_getTransactionCount: {v}")))
    }

    pub(crate) fn parse_address(&self, v: &Value, what: &str) -> Result<Option<Address>> {
        match v.as_str().map(str::trim) {
            None | Some("") => Ok(None),
            Some(s) => Address::parse(self.net.chain, s)
                .map(Some)
                .map_err(|e| self.bad(format!("{what} {s:?}: {e}"))),
        }
    }

    pub(crate) fn row(&self, r: &Value) -> Result<Row> {
        let bad = |what: &str| self.bad(format!("alchemy_getAssetTransfers row ({what}): {r}"));
        let cat = match r["category"].as_str() {
            Some("external") => Cat::External,
            Some("internal") => Cat::Internal,
            Some("erc20") => Cat::Erc20,
            _ => return Err(bad("category")),
        };
        let hash = normalize_tx_hash(self.net.chain, r["hash"].as_str().unwrap_or_default())
            .map_err(|_| bad("hash"))?;
        let uid = r["uniqueId"].as_str().ok_or_else(|| bad("uniqueId"))?;
        let tail = uid
            .get(..hash.len())
            .filter(|h| h.eq_ignore_ascii_case(&hash))
            .and_then(|_| uid.get(hash.len()..))
            .ok_or_else(|| bad("uniqueId"))?;
        let (log_index, path) = match (cat, tail) {
            (Cat::External, ":external") => (None, Vec::new()),
            (Cat::Internal, t) => {
                let p = t
                    .strip_prefix(":internal:")
                    .ok_or_else(|| bad("uniqueId"))?;
                let path: Option<Vec<u32>> = p.split('_').map(|n| n.parse().ok()).collect();
                (None, path.ok_or_else(|| bad("uniqueId"))?)
            }
            (Cat::Erc20, t) => {
                let n = t
                    .strip_prefix(":log:")
                    .and_then(|n| n.parse().ok())
                    .ok_or_else(|| bad("uniqueId"))?;
                (Some(n), Vec::new())
            }
            _ => return Err(bad("uniqueId")),
        };
        let token = match cat {
            Cat::Erc20 => Some(
                self.parse_address(&r["rawContract"]["address"], "token")?
                    .ok_or_else(|| bad("token"))?,
            ),
            _ => None,
        };
        let raw = r["rawContract"]["value"]
            .as_str()
            .ok_or_else(|| bad("value"))?;
        let raw = match evm::hex_str_u128(raw) {
            Some(v) => Some(v),
            None if raw.starts_with("0x") && raw.len() > 34 => None,
            None => return Err(bad("value")),
        };
        if raw.is_none() && cat != Cat::Erc20 {
            return Err(bad("ether value beyond 128 bits"));
        }
        Ok(Row {
            uid: uid.to_ascii_lowercase(),
            block: hex_u64(&r["blockNum"]).ok_or_else(|| bad("block"))?,
            time: r["metadata"]["blockTimestamp"]
                .as_str()
                .and_then(evm::iso_utc_seconds)
                .ok_or_else(|| bad("time"))?,
            cat,
            from: self
                .parse_address(&r["from"], "sender")?
                .ok_or_else(|| bad("sender"))?,
            to: self.parse_address(&r["to"], "recipient")?,
            token,
            raw,
            log_index,
            path,
            hash,
        })
    }

    /// One window of the Transfers API query `filter` in listing order `dir`, starting at block
    /// `from` (inclusive; `None`: the first block, or `tip` when newest first) and stopping at
    /// block `to` (inclusive; `None`: the end of the listing, `tip` or block 0), and how far
    /// it is complete. `rows` asked for per request.
    pub(crate) async fn list(
        &self,
        filter: &Value,
        dir: Dir,
        from: Option<u64>,
        to: Option<u64>,
        tip: u64,
        rows: usize,
    ) -> Result<(Vec<Row>, Reach)> {
        let (start, end, order) = match dir {
            Dir::Asc => (from.unwrap_or(0), to.unwrap_or(tip), "asc"),
            Dir::Desc => (to.unwrap_or(0), from.unwrap_or(tip), "desc"),
        };
        let done = match to {
            None => Reach::End,
            Some(t) => Reach::Through(Some(t)),
        };
        if start > end {
            return Ok((Vec::new(), done));
        }
        let mut q = filter.clone();
        q["fromBlock"] = json!(format!("0x{start:x}"));
        q["toBlock"] = json!(format!("0x{end:x}"));
        q["order"] = json!(order);
        q["maxCount"] = json!(format!("0x{rows:x}"));
        q["withMetadata"] = json!(true);
        let mut out: Vec<Row> = Vec::new();
        for _ in 0..MAX_FOLLOW {
            let mut v = self
                .call("alchemy_getAssetTransfers", json!([q.clone()]))
                .await?;
            let Some(list) = v["transfers"].as_array() else {
                return Err(self.bad(format!("alchemy_getAssetTransfers: {v}")));
            };
            if list.len() > rows {
                return Err(self.bad(format!(
                    "alchemy_getAssetTransfers: {} rows, asked for {rows}",
                    list.len()
                )));
            }
            for r in list {
                let r = self.row(r)?;
                let in_order = out.last().is_none_or(|p| dir.within(p.block, r.block));
                if !in_order || r.block < start || r.block > end {
                    return Err(self.bad(format!(
                        "alchemy_getAssetTransfers: block {} out of order, or outside blocks {start} to {end}",
                        r.block
                    )));
                }
                out.push(r);
            }
            let key = v["pageKey"].take();
            let Some(key) = key.as_str().filter(|k| !k.is_empty()) else {
                return Ok((out, done));
            };
            let (Some(first), Some(last)) = (out.first(), out.last()) else {
                return Err(self.bad("alchemy_getAssetTransfers: a page key without rows"));
            };
            if first.block != last.block {
                // Complete up to the block before the last row's (it may continue).
                let last = last.block;
                out.retain(|r| r.block != last);
                return Ok((out, window::complete_through(dir, Some(last), None)));
            }
            // Every row so far is in one block: read on (the key lives 10 minutes).
            q["pageKey"] = json!(key);
        }
        Err(self.unavailable(format!(
            "more than {} rows in block {}: more than can be listed",
            rows * MAX_FOLLOW,
            out.first().map_or(start, |r| r.block)
        )))
    }

    /// The token's symbol and decimals (`alchemy_getTokenMetadata`, remembered); `None` when it
    /// has no decimals (not a usable ERC-20). WETH is always named alike.
    pub(crate) async fn asset_of(&self, contract: &Address) -> Result<Option<Asset>> {
        if evm::is_weth(contract) {
            return Ok(Some(evm::weth_asset(contract)));
        }
        if let Some(a) = self
            .tokens
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(contract)
        {
            return Ok(a.clone());
        }
        let body = json!({"jsonrpc": "2.0", "id": 1, "method": "alchemy_getTokenMetadata",
                          "params": [contract.as_str()]});
        let v = self.post(&body, cost("alchemy_getTokenMetadata")).await?;
        let asset = if v.get("error").is_some() {
            // "expected a valid token contract address": not a token.
            None
        } else {
            let m = &v["result"];
            m["decimals"]
                .as_u64()
                .and_then(|d| u8::try_from(d).ok())
                .map(|d| evm::token_asset(contract, m["symbol"].as_str().unwrap_or(""), d))
        };
        self.tokens
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(contract.clone(), asset.clone());
        Ok(asset)
    }

    /// Token transfers of `rows` (`erc20` rows), numbered by log index; spam without decimals
    /// or beyond 128 bits left out (counted in a warning). `tx_index`: positions by hash, when
    /// known.
    pub(crate) async fn token_transfers(
        &self,
        rows: &[&Row],
        tx_index: &HashMap<String, u32>,
    ) -> Result<Vec<Transfer>> {
        let mut out = Vec::with_capacity(rows.len());
        let mut skipped = 0usize;
        for r in rows {
            let (Some(contract), Some(index)) = (&r.token, r.log_index) else {
                return Err(self.bad(format!("{}: a token row without contract or log", r.uid)));
            };
            let (Some(raw), Some(asset)) = (r.raw, self.asset_of(contract).await?) else {
                skipped += 1;
                continue;
            };
            if raw == 0 {
                // Moves nothing (zero-value transfers are a common address-poisoning trick).
                continue;
            }
            let Some(to) = r.to.clone() else {
                return Err(self.bad(format!("{}: a token transfer without recipient", r.uid)));
            };
            out.push(Transfer {
                tx_hash: r.hash.clone(),
                index,
                block_height: r.block,
                tx_index: tx_index.get(&r.hash).copied().unwrap_or(0),
                time: r.time,
                from: r.from.clone(),
                to,
                amount: Amount::new(raw, asset.decimals),
                asset,
                kind: TransferKind::Token,
            });
        }
        if skipped > 0 {
            tracing::warn!(
                skipped,
                "token transfers without decimals or with amounts beyond 128 bits (likely spam) skipped"
            );
        }
        Ok(out)
    }

    /// Receipts of `hashes`, by hash (asked in batches); each must exist.
    pub(crate) async fn receipts(
        &self,
        hashes: &BTreeSet<String>,
    ) -> Result<HashMap<String, Value>> {
        let calls: Vec<(&str, Value)> = hashes
            .iter()
            .map(|h| ("eth_getTransactionReceipt", json!([h])))
            .collect();
        let answers = self.batch(&calls).await?;
        let mut out = HashMap::with_capacity(hashes.len());
        for (h, r) in hashes.iter().zip(answers) {
            if r.is_null() {
                return Err(self.bad(format!("{h}: no receipt")));
            }
            out.insert(h.clone(), r);
        }
        Ok(out)
    }

    /// Oldest-first page of a native or token history from the cursor's block.
    async fn history_page(
        &self,
        address: &Address,
        token: Option<&Address>,
        cursor: Option<&str>,
    ) -> Result<HistoryPage> {
        let from = window::decode_cursor(&self.name, CURSOR_TAG, Dir::Asc, cursor)?;
        match token {
            Some(t) if evm::is_weth(t) && !self.net.lists_internal => {
                Err(ProviderError::Unsupported(format!(
                    "WETH histories on {} need the ether contracts pay, which Alchemy does not list there (ADR-0026)",
                    self.net.chain.display_name()
                )))
            }
            Some(t) if evm::is_weth(t) => self.weth_page(address, t, from).await,
            Some(t) => self.token_page(address, t, from).await,
            None => self.native_page(address, from).await,
        }
    }

    /// The rows from and to `address` matching `[out_filter, in_filter]` (each once: a
    /// transfer to itself is in both lists), the second list read only as far as the first is
    /// complete.
    async fn both_ways(
        &self,
        address: &Address,
        [out_filter, in_filter]: [Value; 2],
        dir: Dir,
        from: Option<u64>,
        tip: u64,
        rows: usize,
    ) -> Result<(Vec<Row>, Reach)> {
        let mut f1 = out_filter;
        f1["fromAddress"] = json!(address.as_str());
        let (a, r1) = self.list(&f1, dir, from, None, tip, rows).await?;
        let hi = match r1 {
            Reach::End => None,
            Reach::Through(Some(x)) => Some(x),
            Reach::Through(None) => {
                return Err(self.bad(format!("transfers of {address}: nothing complete")));
            }
        };
        let mut f2 = in_filter;
        f2["toAddress"] = json!(address.as_str());
        let (b, r2) = self.list(&f2, dir, from, hi, tip, rows).await?;
        let h = window::horizon(dir, [r1, r2]);
        let mut seen = BTreeSet::new();
        let rows = a
            .into_iter()
            .chain(b)
            .filter(|r| seen.insert(r.uid.clone()))
            .collect();
        Ok((rows, h))
    }

    async fn token_page(
        &self,
        address: &Address,
        token: &Address,
        from: Option<u64>,
    ) -> Result<HistoryPage> {
        let tip = self.tip().await?;
        let filter = json!({"category": ["erc20"], "contractAddresses": [token.as_str()],
                            "excludeZeroValue": true});
        let (rows, h) = self
            .both_ways(
                address,
                [filter.clone(), filter],
                Dir::Asc,
                from,
                tip,
                self.page_rows,
            )
            .await?;
        for r in &rows {
            if r.token.as_ref() != Some(token) {
                return Err(self.bad(format!(
                    "{}: a transfer of {:?} listed for {token}",
                    r.uid, r.token
                )));
            }
        }
        let on: Vec<Row> = rows
            .iter()
            .filter(|r| window::on_page(Dir::Asc, r.block, h))
            .cloned()
            .collect();
        let on = self.settle(on, address, &mut HashMap::new()).await?;
        let on: Vec<&Row> = on.iter().collect();
        let mut transfers = self.token_transfers(&on, &HashMap::new()).await?;
        sort(&mut transfers);
        let blocks: Vec<u64> = rows.iter().map(|r| r.block).collect();
        Ok(HistoryPage {
            unaddressed: Vec::new(),
            transfers,
            fees: Vec::new(),
            next: next_of_blocks(Dir::Asc, from, &blocks, h),
            unlisted: Vec::new(),
        })
    }

    async fn native_page(&self, address: &Address, from: Option<u64>) -> Result<HistoryPage> {
        let tip = self.tip().await?;
        // Zero-value sent transactions too: each one paid a fee.
        let cats = if self.net.lists_internal {
            json!(["external", "internal"])
        } else {
            json!(["external"])
        };
        let out_filter = json!({"category": cats, "excludeZeroValue": false});
        let in_filter = json!({"category": cats, "excludeZeroValue": true});
        let (rows, h) = self
            .both_ways(
                address,
                [out_filter, in_filter],
                Dir::Asc,
                from,
                tip,
                self.page_rows,
            )
            .await?;
        let last_block = match h {
            Reach::End => tip,
            Reach::Through(Some(b)) => b,
            Reach::Through(None) => {
                return Err(self.bad(format!("history of {address}: nothing complete")));
            }
        };
        let rows: Vec<Row> = rows
            .into_iter()
            .filter(|r| window::on_page(Dir::Asc, r.block, h))
            .collect();
        let hashes: BTreeSet<String> = rows.iter().map(|r| r.hash.clone()).collect();
        let mut receipts = self.receipts(&hashes).await?;
        let rows = self.settle(rows, address, &mut receipts).await?;
        // Sent transactions listed (zero-value ones included), by hash.
        let listed_sent: BTreeMap<String, u64> = rows
            .iter()
            .filter(|r| r.cat == Cat::External && &r.from == address)
            .map(|r| (r.hash.clone(), r.block))
            .collect();
        let first_block = from.unwrap_or(0);
        let missing = if self.is_contract(address).await? {
            Vec::new()
        } else {
            self.unlisted_sent(address, first_block, last_block, &listed_sent)
                .await?
        };
        let eth = Asset::native(self.net.chain);
        let mut transfers = Vec::new();
        let mut fees = Vec::new();
        let mut positions: HashMap<String, u32> = HashMap::new();
        // OP Stack deposits listed, by hash: their transfers are numbered after the mint.
        let mut deposits: BTreeSet<String> = BTreeSet::new();
        // Transactions whose receipt has no gas price: the transaction's own.
        let mut no_price: BTreeSet<String> = BTreeSet::new();
        for (hash, r) in &receipts {
            let block = rows
                .iter()
                .find(|x| &x.hash == hash)
                .map(|x| x.block)
                .unwrap_or_default();
            if hex_u64(&r["blockNumber"]) != Some(block) {
                return Err(self.bad(format!(
                    "{hash}: listed in block {block}, its receipt says {}",
                    r["blockNumber"]
                )));
            }
            if r["status"].as_str() == Some("0x0") {
                return Err(self.bad(format!(
                    "{hash}: listed as moving ether, but it failed (receipt status 0)"
                )));
            }
            let ix = hex_u64(&r["transactionIndex"])
                .and_then(|i| u32::try_from(i).ok())
                .ok_or_else(|| self.bad(format!("{hash}: position {}", r["transactionIndex"])))?;
            positions.insert(hash.clone(), ix);
            if self.net.chain.is_op_stack() && r["type"].as_str() == Some(evm::OP_DEPOSIT_TYPE) {
                deposits.insert(hash.clone());
            }
            if r["effectiveGasPrice"].is_null() {
                no_price.insert(hash.clone());
            }
        }
        let prices = self.tx_prices(&no_price).await?;
        let time_of: HashMap<&str, u64> = rows.iter().map(|r| (r.hash.as_str(), r.time)).collect();
        for hash in listed_sent.keys() {
            let r = &receipts[hash];
            let sender = self.parse_address(&r["from"], "sender")?;
            if sender.as_ref() != Some(address) {
                return Err(self.bad(format!(
                    "{hash}: listed as sent by {address}, its receipt says {}",
                    r["from"]
                )));
            }
            let amount = evm::receipt_fee(self.net.chain, r, prices.get(hash).copied())
                .map_err(|e| self.bad(format!("transaction {hash}: {e}")))?;
            if amount > 0 {
                fees.push(FeePayment {
                    tx_hash: hash.clone(),
                    block_height: listed_sent[hash],
                    tx_index: positions[hash],
                    time: time_of[hash.as_str()],
                    payer: address.clone(),
                    amount,
                });
            }
        }
        fees.extend(missing.iter().cloned());
        // Internal transfers numbered in call order within their transaction, after its own
        // transfer (0).
        let mut internals: BTreeMap<&str, Vec<&Row>> = BTreeMap::new();
        for r in rows.iter().filter(|r| r.cat == Cat::Internal) {
            internals.entry(r.hash.as_str()).or_default().push(r);
        }
        let mut index_of: HashMap<&str, u32> = HashMap::new();
        for list in internals.values_mut() {
            list.sort_by(|a, b| a.path.cmp(&b.path));
            for (n, r) in list.iter().enumerate() {
                index_of.insert(r.uid.as_str(), u32::try_from(n + 1).unwrap_or(u32::MAX));
            }
        }
        for r in &rows {
            let raw = r.raw.unwrap_or(0);
            if raw == 0 {
                continue;
            }
            let receipt = &receipts[&r.hash];
            let to = match (&r.to, r.cat) {
                (Some(t), _) => t.clone(),
                (None, Cat::External) => self
                    .parse_address(&receipt["contractAddress"], "created contract")?
                    .ok_or_else(|| self.bad(format!("{}: no recipient", r.uid)))?,
                (None, _) => {
                    return Err(self.bad(format!(
                        "{}: an internal transfer of {raw} wei without recipient",
                        r.uid
                    )));
                }
            };
            let shift = u32::from(deposits.contains(&r.hash));
            let (kind, index) = match r.cat {
                Cat::External => (TransferKind::Native, shift),
                _ => (TransferKind::Internal, index_of[r.uid.as_str()] + shift),
            };
            transfers.push(Transfer {
                tx_hash: r.hash.clone(),
                index,
                block_height: r.block,
                tx_index: positions[&r.hash],
                time: r.time,
                from: r.from.clone(),
                to,
                asset: eth.clone(),
                amount: Amount::new(raw, eth.decimals),
                kind,
            });
        }
        if !deposits.is_empty() {
            transfers.extend(
                self.deposit_mints(address, &deposits, &positions, &time_of)
                    .await?,
            );
        }
        sort(&mut transfers);
        fees.sort_by_key(|f| f.position());
        let blocks: Vec<u64> = rows
            .iter()
            .map(|r| r.block)
            .chain(missing.iter().map(|f| f.block_height))
            .collect();
        let unlisted = if self.net.is_rollup() {
            self.balance_check(address, first_block, last_block, &transfers, &fees)
                .await?
        } else {
            Vec::new()
        };
        Ok(HistoryPage {
            unaddressed: Vec::new(),
            transfers,
            fees,
            next: next_of_blocks(Dir::Asc, from, &blocks, h),
            unlisted,
        })
    }

    /// The ether OP Stack deposit transactions `hashes` credited to `address`, their sender:
    /// a deposit mints `mint` wei to its sender before its call moves `value` (the portal
    /// took the ether on Ethereum). Each is a transfer from the zero address numbered 0,
    /// before the transaction's own (1) and internal transfers (ADR-0026).
    async fn deposit_mints(
        &self,
        address: &Address,
        hashes: &BTreeSet<String>,
        positions: &HashMap<String, u32>,
        time_of: &HashMap<&str, u64>,
    ) -> Result<Vec<Transfer>> {
        let calls: Vec<(&str, Value)> = hashes
            .iter()
            .map(|h| ("eth_getTransactionByHash", json!([h])))
            .collect();
        let answers = self.batch(&calls).await?;
        let eth = Asset::native(self.net.chain);
        let zero = Address::parse(self.net.chain, ZERO_ADDRESS).expect("valid address");
        let mut out = Vec::new();
        for (h, t) in hashes.iter().zip(answers) {
            if t["type"].as_str() != Some(evm::OP_DEPOSIT_TYPE) {
                return Err(self.bad(format!(
                    "{h}: a deposit receipt, but the transaction is {}",
                    t["type"]
                )));
            }
            let mint = match &t["mint"] {
                Value::Null => 0,
                v => hex_u128(v).ok_or_else(|| self.bad(format!("{h}: mint {v}")))?,
            };
            let sender = self.parse_address(&t["from"], "sender")?;
            if mint == 0 || sender.as_ref() != Some(address) {
                continue;
            }
            out.push(Transfer {
                tx_hash: h.clone(),
                index: 0,
                block_height: hex_u64(&t["blockNumber"])
                    .ok_or_else(|| self.bad(format!("{h}: block {}", t["blockNumber"])))?,
                tx_index: positions[h],
                time: time_of[h.as_str()],
                from: zero.clone(),
                to: address.clone(),
                asset: eth.clone(),
                amount: Amount::new(mint, eth.decimals),
                kind: TransferKind::Internal,
            });
        }
        Ok(out)
    }

    /// The address's balance after block `block` (0 before the first block).
    async fn balance_after(&self, address: &Address, block: Option<u64>) -> Result<u128> {
        let Some(b) = block else { return Ok(0) };
        let v = self
            .call(
                "eth_getBalance",
                json!([address.as_str(), format!("0x{b:x}")]),
            )
            .await?;
        hex_u128(&v).ok_or_else(|| self.bad(format!("eth_getBalance of {address} at {b}: {v}")))
    }

    /// Whether the page's transfers and fees account for the address's balance from block
    /// `first` to `last` (ADR-0026): what they do not, as unlisted ether. Empty when they
    /// agree.
    async fn balance_check(
        &self,
        address: &Address,
        first: u64,
        last: u64,
        transfers: &[Transfer],
        fees: &[FeePayment],
    ) -> Result<Vec<ct_core::UnlistedNative>> {
        let before = self.balance_after(address, first.checked_sub(1)).await?;
        let after = self.balance_after(address, Some(last)).await?;
        let (mut gained, mut lost) = (0u128, 0u128);
        for t in transfers {
            if &t.to == address {
                gained += t.amount.raw;
            }
            if &t.from == address {
                lost += t.amount.raw;
            }
        }
        lost += fees.iter().map(|f| f.amount).sum::<u128>();
        // after = before + gained − lost + unlisted
        let listed_end = before as i128 + gained as i128 - lost as i128;
        let diff = after as i128 - listed_end;
        Ok(match diff {
            0 => Vec::new(),
            d => vec![ct_core::UnlistedNative {
                from_block: first,
                to_block: last,
                inflow: d > 0,
                amount: d.unsigned_abs(),
            }],
        })
    }

    /// Gas prices of transactions (for receipts without an effective price), by hash.
    async fn tx_prices(&self, hashes: &BTreeSet<String>) -> Result<HashMap<String, u128>> {
        if hashes.is_empty() {
            return Ok(HashMap::new());
        }
        let calls: Vec<(&str, Value)> = hashes
            .iter()
            .map(|h| ("eth_getTransactionByHash", json!([h])))
            .collect();
        let answers = self.batch(&calls).await?;
        let mut out = HashMap::new();
        for (h, t) in hashes.iter().zip(answers) {
            let p = hex_u128(&t["gasPrice"])
                .ok_or_else(|| self.bad(format!("{h}: gas price {}", t["gasPrice"])))?;
            out.insert(h.clone(), p);
        }
        Ok(out)
    }

    /// The fees of transactions `address` sent from block `first` to `last` that the list
    /// lacks (`listed`: those it has, with their blocks): the nonce says how many; each is
    /// found by halving the blocks until one block holds it. Every one must be found, and none
    /// may have moved ether (the list holds every transaction that did).
    async fn unlisted_sent(
        &self,
        address: &Address,
        first: u64,
        last: u64,
        listed: &BTreeMap<String, u64>,
    ) -> Result<Vec<FeePayment>> {
        let before = first.saturating_sub(1);
        let lo = if first == 0 {
            0
        } else {
            self.nonce_at(address, before).await?
        };
        let hi = self.nonce_at(address, last).await?;
        let count = |a: u64, b: u64| listed.values().filter(|x| **x > a && **x <= b).count() as u64;
        let sent = hi.checked_sub(lo).ok_or_else(|| {
            self.bad(format!(
                "{address}: nonce {lo} at block {before}, {hi} at block {last}"
            ))
        })?;
        let in_list = count(before, last);
        if in_list > sent {
            return Err(self.bad(format!(
                "{address} sent {sent} transactions in blocks {first} to {last} (nonce), but {in_list} are listed"
            )));
        }
        if in_list == sent {
            return Ok(Vec::new());
        }
        // Blocks holding unlisted ones, found by halving (nonce at the middle each time).
        let mut found: Vec<u64> = Vec::new();
        let mut todo = vec![(before, last, lo, hi)];
        while let Some((a, b, na, nb)) = todo.pop() {
            if nb - na == count(a, b) {
                continue;
            }
            if b == a + 1 {
                found.push(b);
                continue;
            }
            let mid = a + (b - a) / 2;
            let nm = self.nonce_at(address, mid).await?;
            if nm < na || nm > nb {
                return Err(self.bad(format!(
                    "{address}: nonce {nm} at block {mid} outside {na} to {nb}"
                )));
            }
            todo.push((mid, b, nm, nb));
            todo.push((a, mid, na, nm));
        }
        let mut fees = Vec::new();
        let mut unlisted = 0u64;
        for b in found {
            let blk = self
                .call("eth_getBlockByNumber", json!([format!("0x{b:x}"), true]))
                .await?;
            let time = hex_u64(&blk["timestamp"])
                .ok_or_else(|| self.bad(format!("block {b}: time {}", blk["timestamp"])))?;
            let txs = blk["transactions"]
                .as_array()
                .ok_or_else(|| self.bad(format!("block {b}: no transactions")))?;
            let mine: Vec<&Value> = txs
                .iter()
                .filter(|t| {
                    t["from"]
                        .as_str()
                        .is_some_and(|f| f.eq_ignore_ascii_case(address.as_str()))
                })
                .filter(|t| {
                    t["hash"]
                        .as_str()
                        .is_some_and(|h| !listed.contains_key(&h.to_ascii_lowercase()))
                })
                .collect();
            let hashes: BTreeSet<String> = mine
                .iter()
                .filter_map(|t| t["hash"].as_str().map(str::to_ascii_lowercase))
                .collect();
            let receipts = self.receipts(&hashes).await?;
            for t in mine {
                let hash = t["hash"].as_str().unwrap_or_default().to_ascii_lowercase();
                let r = &receipts[&hash];
                let value = hex_u128(&t["value"])
                    .ok_or_else(|| self.bad(format!("{hash}: value {}", t["value"])))?;
                let moved = match r["status"].as_str() {
                    Some("0x0") => false,
                    Some("0x1") => value > 0,
                    None if value == 0 => false,
                    // Before Byzantium the receipt does not say whether it succeeded.
                    None => {
                        return Err(self.bad(format!(
                            "transaction {hash} (block {b}, before Byzantium) sent {value} wei but is not in Alchemy's list; whether it succeeded is unknown"
                        )));
                    }
                    Some(s) => return Err(self.bad(format!("{hash}: receipt status {s}"))),
                };
                if moved {
                    return Err(self.bad(format!(
                        "transaction {hash} (block {b}) moved {value} wei but is not in Alchemy's list"
                    )));
                }
                let amount = evm::receipt_fee(self.net.chain, r, hex_u128(&t["gasPrice"]))
                    .map_err(|e| self.bad(format!("transaction {hash}: {e}")))?;
                let tx_index = hex_u64(&t["transactionIndex"])
                    .and_then(|i| u32::try_from(i).ok())
                    .ok_or_else(|| self.bad(format!("{hash}: position")))?;
                unlisted += 1;
                if amount > 0 {
                    fees.push(FeePayment {
                        tx_hash: hash,
                        block_height: b,
                        tx_index,
                        time,
                        payer: address.clone(),
                        amount,
                    });
                }
            }
        }
        if in_list + unlisted != sent {
            return Err(self.unavailable(format!(
                "{address} sent {sent} transactions in blocks {first} to {last} (nonce): {in_list} listed, {unlisted} more found; its history would be short"
            )));
        }
        Ok(fees)
    }
}

pub(crate) const ZERO_ADDRESS: &str = "0x0000000000000000000000000000000000000000";

/// The next page's cursor: after the last block that had a row on the page (rows that move
/// nothing included, so a run of them cannot hold the cursor in place), or after its horizon.
pub(crate) fn next_of_blocks(
    dir: Dir,
    from: Option<u64>,
    blocks: &[u64],
    h: Reach,
) -> Option<String> {
    let on: Vec<u64> = blocks
        .iter()
        .copied()
        .filter(|b| window::on_page(dir, *b, h))
        .collect();
    let most = match dir {
        Dir::Asc => on.iter().copied().max(),
        Dir::Desc => on.iter().copied().min(),
    };
    window::next_key(dir, from, most, h).map(|k| window::encode_cursor(CURSOR_TAG, dir, k))
}

/// Chain order; within a transaction ether transfers by number (the transaction's own, then
/// internal ones; an OP Stack deposit's mint first), then token transfers. Token transfers
/// without a position keep chain order by their block-wide log index.
pub(crate) fn sort(transfers: &mut [Transfer]) {
    let rank = |k: TransferKind| match k {
        TransferKind::Native | TransferKind::Internal => 0u8,
        TransferKind::Token => 1,
    };
    transfers.sort_by(|a, b| {
        (
            a.block_height,
            a.tx_index,
            rank(a.kind),
            a.index,
            &a.tx_hash,
        )
            .cmp(&(
                b.block_height,
                b.tx_index,
                rank(b.kind),
                b.index,
                &b.tx_hash,
            ))
    });
}

#[async_trait]
impl AccountProvider for Alchemy {
    fn name(&self) -> &str {
        &self.name
    }

    fn chain(&self) -> Chain {
        self.net.chain
    }

    async fn tip_height(&self) -> Result<u64> {
        self.tip().await
    }

    async fn account(&self, address: &Address) -> Result<AccountSummary> {
        require_chain(self.net.chain, address)?;
        self.read_account(address).await
    }

    async fn history(
        &self,
        address: &Address,
        token: Option<&Address>,
        cursor: Option<&str>,
    ) -> Result<HistoryPage> {
        require_chain(self.net.chain, address)?;
        if let Some(t) = token {
            require_chain(self.net.chain, t)?;
        }
        self.need_key()?;
        self.history_page(address, token, cursor).await
    }

    async fn tx(&self, hash: &str) -> Result<AccountTx> {
        self.read_tx(hash).await
    }

    async fn recent(&self, address: &Address, cursor: Option<&str>) -> Result<HistoryPage> {
        require_chain(self.net.chain, address)?;
        self.read_recent(address, cursor).await
    }

    async fn token_balances(&self, address: &Address) -> Result<Vec<TokenBalance>> {
        require_chain(self.net.chain, address)?;
        self.read_token_balances(address).await
    }

    async fn balance_at(&self, address: &Address, block: u64) -> Result<u128> {
        require_chain(self.net.chain, address)?;
        self.need_key()?;
        self.balance_after(address, Some(block)).await
    }
}

#[cfg(test)]
mod tests;
