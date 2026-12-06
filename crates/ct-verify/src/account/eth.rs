//! Ethereum: a node's view of each transaction (a different implementation and operator from
//! the Blockscout index the trace reads), from one of two endpoints:
//!
//! - **A public JSON-RPC node** (free, no key): top-level transfers, token events and fees,
//!   not internal transfers (public nodes do not serve traces). Free public nodes keep only
//!   recent history: a transaction they cannot find is "not available", never "not on the
//!   chain", unless the block the trace names is available and lacks it.
//! - **Etherscan** with the user's free key: the same node answers through its proxy module
//!   for the whole history, plus internal transfers (`txlistinternal`). The key goes in the
//!   request URL (Etherscan reads it nowhere else) and is removed from every error message.
//!   Etherscan also lists whole address histories (`txlist`, `txlistinternal`, `tokentx`)
//!   and answers "at least n movements" (one row asked for alone), so it checks that no
//!   movement is missing from a history the trace read and the activity counts behind the
//!   busy-wallet bands. A plain node can do neither.

use std::sync::Arc;

use async_trait::async_trait;
use ct_core::{Chain, TransferKind};
use ct_providers::{HttpClient, ProviderError, Result, Transport};
use serde_json::{Value, json};

use super::facts::{
    Activity, FactSource, HistoryFacts, Listed, ListedFee, Move, Sees, Span, TxFacts, hex_u128,
    word_address,
};

const TRANSFER_TOPIC: &str = "0xddf252ad1be2c89b69c2b068fc378daa952ba7f163c4a11628f55a4df523b3ef";
/// Wrapped-ether deposit and withdrawal events, which some indexers list as token transfers.
const DEPOSIT_TOPIC: &str = "0xe1fffcc4923d04b559f4d29a8bfc6cda04eb5b0d3c460751c2402c5c5cc9109c";
const WITHDRAWAL_TOPIC: &str = "0x7fcf532c15f0a6db0bd6d0e038bea71d30d808c7d98cb3bf7268a95bf5081b65";
const ZERO: &str = "0x0000000000000000000000000000000000000000";

/// Etherscan's multichain API (V2) for Ethereum mainnet.
pub const ETHERSCAN_API: &str = "https://api.etherscan.io/v2/api";
/// eth.blockscout.com's Etherscan-compatible API (no key).
pub const BLOCKSCOUT_LISTS: &str = "https://eth.blockscout.com/api";
/// Blockscout has processed internal transfers from this block on, except single blocks (it
/// refuses ranges that reach unprocessed blocks: "not yet been processed", checked
/// 2026-12-05; ct-providers' `EARLY_GAPS_END` for the trace's reader).
pub(crate) const BLOCKSCOUT_EARLY_END: u64 = 4_000_000;
/// Retries after Etherscan's "rate limit reached" (a daily limit is not waited out: the
/// last retry waits about 10 s).
const ETHERSCAN_RETRIES: u32 = 5;
/// The most rows one Etherscan list call returns: asked for 2,000 or 10,000, it answered
/// 1,000 with status "OK" and nothing saying the rest was cut (2026-12-05). Lists are read
/// in windows of blocks of at most this many rows, and the end of each list is confirmed.
const LIST_ROWS: usize = 1000;
/// Etherscan pages only within the first 10,000 rows of a query (page × offset ≤ 10,000:
/// "Result window is too large" beyond).
const LIST_WINDOW: u64 = 10_000;
/// Internal calls that move no ether of their own (Blockscout leaves them out of histories
/// too): `delegatecall` and `callcode` run another contract's code in the caller's account,
/// `staticcall` cannot carry value.
const NOT_TRANSFERS: [&str; 3] = ["delegatecall", "staticcall", "callcode"];

enum Endpoint {
    Rpc { url: String },
    Etherscan { base: String, key: String },
}

pub struct EthRpc {
    name: String,
    endpoint: Endpoint,
    transport: Arc<dyn Transport>,
    /// Histories only, transfers without fees ([`EthRpc::blockscout_lists`]).
    lists_only: bool,
}

/// Whether a string looks like an Etherscan API key (34 letters and digits).
pub fn is_etherscan_key(key: &str) -> bool {
    key.len() == 34 && key.bytes().all(|b| b.is_ascii_alphanumeric())
}

impl EthRpc {
    pub fn new(
        name: impl Into<String>,
        url: impl Into<String>,
        transport: Arc<dyn Transport>,
    ) -> Self {
        EthRpc {
            name: name.into(),
            endpoint: Endpoint::Rpc { url: url.into() },
            transport,
            lists_only: false,
        }
    }

    /// ethereum-rpc.publicnode.com: free, no key; receipts for about the last week only.
    pub fn publicnode(http: HttpClient) -> Self {
        Self::new(
            "ethereum-rpc.publicnode.com",
            "https://ethereum-rpc.publicnode.com",
            Arc::new(http),
        )
    }

    /// Etherscan with the user's key: full history and internal transfers.
    pub fn etherscan_with(
        base: impl Into<String>,
        key: impl Into<String>,
        transport: Arc<dyn Transport>,
    ) -> Self {
        EthRpc {
            name: "api.etherscan.io".into(),
            endpoint: Endpoint::Etherscan {
                base: base.into(),
                key: key.into(),
            },
            transport,
            lists_only: false,
        }
    }

    /// eth.blockscout.com's Etherscan-compatible lists (no key), for whole histories only:
    /// another operator's index than Etherscan's, which the trace reads histories from when
    /// a key is saved (ADR-0017). Only transfers are compared: Blockscout's gas used, so its
    /// fees, are wrong for some transactions (DATA_SOURCES.md). A transfer it lacks (it
    /// misses the logs of some transactions) only goes unchecked here, never reported.
    pub fn blockscout_lists_with(base: impl Into<String>, transport: Arc<dyn Transport>) -> Self {
        EthRpc {
            name: "eth.blockscout.com".into(),
            endpoint: Endpoint::Etherscan {
                base: base.into(),
                key: String::new(),
            },
            transport,
            lists_only: true,
        }
    }

    pub fn blockscout_lists(http: HttpClient) -> Self {
        Self::blockscout_lists_with(BLOCKSCOUT_LISTS, Arc::new(http))
    }

    fn lists_only(&self, what: &str) -> Result<()> {
        if self.lists_only {
            Err(ProviderError::Unsupported(format!(
                "{}: {what} (used for histories only)",
                self.name
            )))
        } else {
            Ok(())
        }
    }

    pub fn etherscan(key: impl Into<String>, http: HttpClient) -> Self {
        Self::etherscan_with(ETHERSCAN_API, key, Arc::new(http))
    }

    fn bad(&self, detail: impl Into<String>) -> ProviderError {
        ProviderError::BadResponse {
            source_name: self.name.clone(),
            detail: self.redact(&detail.into()),
        }
    }

    /// Text with the key (if any) removed.
    fn redact(&self, text: &str) -> String {
        match &self.endpoint {
            Endpoint::Etherscan { key, .. } if !key.is_empty() => {
                text.replace(key.as_str(), "<key>")
            }
            _ => text.to_string(),
        }
    }

    /// GET an Etherscan query (key added) and decode its answer; the key never leaves in an
    /// error. Etherscan says "rate limit reached" in an ordinary answer (HTTP 200), so that
    /// is waited out and retried here.
    async fn etherscan_get(&self, base: &str, key: &str, query: &str) -> Result<Value> {
        let url = format!("{base}?chainid=1&{query}&apikey={key}");
        let mut wait = std::time::Duration::from_millis(1100);
        let mut attempt = 0;
        loop {
            let text = match self.transport.get_text(&self.name, &url).await {
                Ok(t) => t,
                Err(ProviderError::RateLimited(_)) if attempt < ETHERSCAN_RETRIES => {
                    attempt += 1;
                    tokio::time::sleep(wait).await;
                    wait = (wait * 2).min(std::time::Duration::from_secs(10));
                    continue;
                }
                Err(ProviderError::RateLimited(_)) => {
                    return Err(ProviderError::RateLimited(self.name.clone()));
                }
                Err(e) => {
                    return Err(ProviderError::Unavailable {
                        source_name: self.name.clone(),
                        detail: self.redact(&e.to_string()),
                    });
                }
            };
            let v: Value =
                serde_json::from_str(&text).map_err(|e| self.bad(format!("{query}: {e}")))?;
            if v["status"] == "0" && v["message"] == "NOTOK" {
                let why = v["result"].as_str().unwrap_or("refused").to_string();
                if why.to_ascii_lowercase().contains("rate limit") {
                    if attempt < ETHERSCAN_RETRIES {
                        attempt += 1;
                        tokio::time::sleep(wait).await;
                        wait = (wait * 2).min(std::time::Duration::from_secs(10));
                        continue;
                    }
                    return Err(ProviderError::RateLimited(self.name.clone()));
                }
                return Err(ProviderError::Rejected {
                    source_name: self.name.clone(),
                    status: 200,
                    body: self.redact(&why),
                });
            }
            return Ok(v);
        }
    }

    /// A JSON-RPC call, to the node or through Etherscan's proxy module.
    async fn call(&self, method: &str, params: Value) -> Result<Value> {
        let v = match &self.endpoint {
            Endpoint::Rpc { url } => {
                let body = json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params})
                    .to_string();
                let text = self
                    .transport
                    .post_json_text(&self.name, url, &body)
                    .await?;
                serde_json::from_str::<Value>(&text)
                    .map_err(|e| self.bad(format!("{method}: {e}")))?
            }
            Endpoint::Etherscan { base, key } => {
                let p = |i: usize| params[i].as_str().unwrap_or_default().to_string();
                let query = match method {
                    "eth_getTransactionByHash" | "eth_getTransactionReceipt" => {
                        format!("module=proxy&action={method}&txhash={}", p(0))
                    }
                    "eth_getBlockByNumber" => {
                        format!("module=proxy&action={method}&tag={}&boolean=false", p(0))
                    }
                    "eth_blockNumber" => format!("module=proxy&action={method}"),
                    "eth_getCode" => {
                        format!("module=proxy&action={method}&address={}&tag={}", p(0), p(1))
                    }
                    other => {
                        return Err(ProviderError::Unsupported(format!(
                            "{}: {other}",
                            self.name
                        )));
                    }
                };
                self.etherscan_get(base, key, &query).await?
            }
        };
        if let Some(e) = v.get("error") {
            // Pruned or archive-only history is unavailable here, not absent from the chain.
            return Err(ProviderError::Unavailable {
                source_name: self.name.clone(),
                detail: format!(
                    "{method}: {}",
                    self.redact(e["message"].as_str().unwrap_or("error"))
                ),
            });
        }
        Ok(v["result"].clone())
    }

    /// The latest block, as a check that the source (and its key) works.
    pub async fn check(&self) -> Result<u64> {
        let v = self.call("eth_blockNumber", json!([])).await?;
        Ok(self.num(&v, "eth_blockNumber")? as u64)
    }

    /// Internal transfers of a transaction (Etherscan only): `None` from a plain node.
    async fn internal(&self, hash: &str) -> Result<Option<Vec<Move>>> {
        let Endpoint::Etherscan { base, key } = &self.endpoint else {
            return Ok(None);
        };
        let v = self
            .etherscan_get(
                base,
                key,
                &format!("module=account&action=txlistinternal&txhash={hash}"),
            )
            .await?;
        let mut moves = Vec::new();
        // "No transactions found" comes as status 0 with an empty list.
        for x in v["result"].as_array().into_iter().flatten() {
            if x["isError"].as_str() != Some("0") {
                continue;
            }
            let Some(value) = x["value"].as_str().and_then(|s| s.parse::<u128>().ok()) else {
                return Err(self.bad(format!("{hash}: internal transfer value {}", x["value"])));
            };
            if value == 0 {
                continue;
            }
            let from = Self::addr(&x["from"]);
            let to = Self::addr(&x["to"]).or_else(|| Self::addr(&x["contractAddress"]));
            if let (Some(from), Some(to)) = (from, to) {
                moves.push(Move {
                    kind: TransferKind::Internal,
                    from,
                    to,
                    token: None,
                    amount: value,
                    optional: false,
                });
            }
        }
        if v["status"] != "1" && !moves.is_empty() {
            return Err(self.bad(format!(
                "{hash}: internal transfers with status {}",
                v["status"]
            )));
        }
        Ok(Some(moves))
    }

    fn num(&self, v: &Value, what: &str) -> Result<u128> {
        v.as_str()
            .and_then(hex_u128)
            .ok_or_else(|| self.bad(format!("{what}: not a number: {v}")))
    }

    fn addr(v: &Value) -> Option<String> {
        let s = v.as_str()?.to_ascii_lowercase();
        (s.len() == 42 && s.starts_with("0x")).then_some(s)
    }

    /// The rows of an Etherscan account list (`txlist`, `tokentx`, …). "No transactions
    /// found" is an empty list; any other answer without rows is an error, never empty.
    async fn rows(&self, base: &str, key: &str, query: &str) -> Result<Vec<Value>> {
        let mut v = self.etherscan_get(base, key, query).await?;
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

    /// A decimal field of a list row.
    fn dec(&self, r: &Value, field: &str, action: &str) -> Result<u128> {
        r[field]
            .as_str()
            .filter(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
            .and_then(|s| s.parse::<u128>().ok())
            .ok_or_else(|| self.bad(format!("{action}: {field} is not a number: {}", r[field])))
    }

    fn row_block(&self, r: &Value, action: &str) -> Result<u64> {
        u64::try_from(self.dec(r, "blockNumber", action)?)
            .map_err(|_| self.bad(format!("{action}: block {}", r["blockNumber"])))
    }

    fn row_hash(&self, r: &Value, action: &str) -> Result<String> {
        check_hash(r["hash"].as_str().unwrap_or_default())
            .map_err(|_| self.bad(format!("{action}: transaction hash {}", r["hash"])))
    }

    /// Every row of an Etherscan list for `address` from block `from` to block `to`, oldest
    /// first. One call returns at most [`LIST_ROWS`] rows and cuts the rest without saying
    /// so, so the list is read in windows: a full answer is kept up to (not including) its
    /// last block, and the next window starts at that block. Where an answer is shorter, the
    /// row after its last must not exist (asked for alone, one row cannot be cut): if it
    /// does, the answer was cut and this is an error, never a short list.
    #[allow(clippy::too_many_arguments)]
    async fn list(
        &self,
        base: &str,
        key: &str,
        action: &str,
        filter: &str,
        address: &str,
        from: u64,
        to: u64,
    ) -> Result<Vec<Value>> {
        let mut out = Vec::new();
        let mut start = from;
        loop {
            let q = format!(
                "module=account&action={action}&address={address}{filter}&startblock={start}&endblock={to}"
            );
            let rows = self
                .rows(
                    base,
                    key,
                    &format!("{q}&page=1&offset={LIST_ROWS}&sort=asc"),
                )
                .await?;
            if rows.len() > LIST_ROWS {
                return Err(self.bad(format!(
                    "{action} for {address}: {} rows, asked for {LIST_ROWS}",
                    rows.len()
                )));
            }
            let mut blocks = Vec::with_capacity(rows.len());
            for r in &rows {
                let b = self.row_block(r, action)?;
                if b < blocks.last().copied().unwrap_or(start) || b > to {
                    return Err(self.bad(format!(
                        "{action} for {address}: block {b} out of order, or outside blocks {start} to {to}"
                    )));
                }
                blocks.push(b);
            }
            if rows.len() < LIST_ROWS {
                if !rows.is_empty() {
                    let after = self
                        .rows(
                            base,
                            key,
                            &format!("{q}&page={}&offset=1&sort=asc", rows.len() + 1),
                        )
                        .await?;
                    if !after.is_empty() {
                        return Err(self.bad(format!(
                            "{action} for {address}: Etherscan listed {} rows from block {start}, but has more",
                            rows.len()
                        )));
                    }
                }
                out.extend(rows);
                return Ok(out);
            }
            let last = blocks[blocks.len() - 1];
            if last == start {
                return Err(ProviderError::Unavailable {
                    source_name: self.name.clone(),
                    detail: format!(
                        "{action} for {address}: {LIST_ROWS} or more rows in block {last}, more than Etherscan lists at once"
                    ),
                });
            }
            out.extend(
                rows.into_iter()
                    .zip(blocks)
                    .filter(|(_, b)| *b < last)
                    .map(|(r, _)| r),
            );
            start = last;
        }
    }

    /// Whether an Etherscan list holds at least `n` rows (1 ≤ n ≤ 10,000) up to block `to`:
    /// row `n` is asked for alone.
    /// Whether the address's `action` list (`txlist`, `tokentx`) has an `n`th row up to block
    /// `to`: one request for that row alone. Also for Blockscout's lists, which answer it.
    pub(crate) async fn row_exists(
        &self,
        action: &str,
        address: &str,
        n: u64,
        to: u64,
    ) -> Result<bool> {
        let Endpoint::Etherscan { base, key } = &self.endpoint else {
            return Err(ProviderError::Unsupported(format!("{}: lists", self.name)));
        };
        let a = check_address(address)?;
        self.has_rows(base, key, action, &a, n, to).await
    }

    async fn has_rows(
        &self,
        base: &str,
        key: &str,
        action: &str,
        address: &str,
        n: u64,
        to: u64,
    ) -> Result<bool> {
        let rows = self
            .rows(
                base,
                key,
                &format!(
                    "module=account&action={action}&address={address}&startblock=0&endblock={to}&page={n}&offset=1&sort=asc"
                ),
            )
            .await?;
        if rows.len() > 1
            || rows
                .iter()
                .any(|r| self.row_block(r, action).is_ok_and(|b| b > to))
        {
            return Err(self.bad(format!(
                "{action} for {address}: row {n} up to block {to}: {} rows, or a later block",
                rows.len()
            )));
        }
        Ok(rows.len() == 1)
    }

    /// The number of rows of an Etherscan list up to block `to`, known to be under `n`:
    /// found by halving (row `lo` exists, row `hi` does not).
    async fn rows_under(
        &self,
        base: &str,
        key: &str,
        action: &str,
        address: &str,
        n: u64,
        to: u64,
    ) -> Result<u64> {
        let (mut lo, mut hi) = (0, n);
        while hi - lo > 1 {
            let mid = lo + (hi - lo) / 2;
            if self.has_rows(base, key, action, address, mid, to).await? {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        Ok(lo)
    }
}

fn check_address(a: &str) -> Result<String> {
    let a = a.to_ascii_lowercase();
    if a.len() == 42 && a.starts_with("0x") && a[2..].bytes().all(|b| b.is_ascii_hexdigit()) {
        Ok(a)
    } else {
        Err(ProviderError::InvalidInput(format!(
            "not an Ethereum address: {a}"
        )))
    }
}

fn check_hash(h: &str) -> Result<String> {
    let h = h.to_ascii_lowercase();
    if h.len() == 66 && h.starts_with("0x") && h[2..].bytes().all(|b| b.is_ascii_hexdigit()) {
        Ok(h)
    } else {
        Err(ProviderError::InvalidInput(format!(
            "not an Ethereum transaction hash: {h}"
        )))
    }
}

#[async_trait]
impl FactSource for EthRpc {
    fn name(&self) -> &str {
        &self.name
    }

    fn chain(&self) -> Chain {
        Chain::Ethereum
    }

    async fn tx(&self, hash: &str, block: Option<u64>) -> Result<Option<TxFacts>> {
        self.lists_only("transactions")?;
        let hash = check_hash(hash)?;
        let t = self.call("eth_getTransactionByHash", json!([hash])).await?;
        if t.is_null() {
            // Unknown here: absent from the chain only if the named block is available and
            // does not hold it.
            let Some(b) = block else {
                return Err(ProviderError::Unavailable {
                    source_name: self.name.clone(),
                    detail: format!("{hash}: not in this node's history"),
                });
            };
            let blk = self
                .call("eth_getBlockByNumber", json!([format!("0x{b:x}"), false]))
                .await?;
            let holds = blk["transactions"].as_array().is_some_and(|txs| {
                txs.iter()
                    .any(|x| x.as_str().map(str::to_ascii_lowercase) == Some(hash.clone()))
            });
            if blk.is_null() || holds {
                return Err(ProviderError::Unavailable {
                    source_name: self.name.clone(),
                    detail: format!("{hash}: not in this node's transaction index"),
                });
            }
            return Ok(None);
        }
        let r = self
            .call("eth_getTransactionReceipt", json!([hash]))
            .await?;
        if r.is_null() {
            return Err(ProviderError::Unavailable {
                source_name: self.name.clone(),
                detail: format!(
                    "{hash}: no receipt here (beyond this node's history, or unconfirmed)"
                ),
            });
        }
        let height = self.num(&r["blockNumber"], "blockNumber")? as u64;
        let blk = self
            .call(
                "eth_getBlockByNumber",
                json!([format!("0x{height:x}"), false]),
            )
            .await?;
        if blk["hash"] != r["blockHash"] {
            return Err(self.bad(format!("{hash}: receipt and block disagree (reorganised?)")));
        }
        let time = self.num(&blk["timestamp"], "timestamp")? as u64;
        let success = r["status"].as_str() == Some("0x1");
        let gas = self.num(&r["gasUsed"], "gasUsed")?;
        let price = self.num(&r["effectiveGasPrice"], "effectiveGasPrice")?;
        let blob = match (r.get("blobGasUsed"), r.get("blobGasPrice")) {
            (Some(u), Some(p)) if !u.is_null() && !p.is_null() => {
                self.num(u, "blobGasUsed")? * self.num(p, "blobGasPrice")?
            }
            _ => 0,
        };
        let from = Self::addr(&t["from"]);
        let mut moves = Vec::new();
        let value = self.num(&t["value"], "value")?;
        if success && value > 0 {
            let to = Self::addr(&t["to"]).or_else(|| Self::addr(&r["contractAddress"]));
            if let (Some(f), Some(to)) = (from.clone(), to) {
                moves.push(Move {
                    kind: TransferKind::Native,
                    from: f,
                    to,
                    token: None,
                    amount: value,
                    optional: false,
                });
            }
        }
        if success {
            for l in r["logs"].as_array().into_iter().flatten() {
                let topics: Vec<&str> = l["topics"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .collect();
                let (Some(token), Some(data)) = (Self::addr(&l["address"]), l["data"].as_str())
                else {
                    continue;
                };
                let amount = || hex_u128(data).filter(|_| data.len() == 66);
                let a = |w: &str| word_address(w).map(|b| format!("0x{}", hex::encode(b)));
                let m = match topics.as_slice() {
                    [TRANSFER_TOPIC, f, to] => a(f)
                        .zip(a(to))
                        .zip(amount())
                        .map(|((f, to), x)| (f, to, x, false)),
                    [DEPOSIT_TOPIC, to] => a(to)
                        .zip(amount())
                        .map(|(to, x)| (ZERO.to_string(), to, x, true)),
                    [WITHDRAWAL_TOPIC, f] => a(f)
                        .zip(amount())
                        .map(|(f, x)| (f, ZERO.to_string(), x, true)),
                    _ => None,
                };
                if let Some((f, to, amount, optional)) = m {
                    moves.push(Move {
                        kind: TransferKind::Token,
                        from: f,
                        to,
                        token: Some(token),
                        amount,
                        optional,
                    });
                }
            }
        }
        let internal = if success {
            self.internal(&hash).await?
        } else {
            Some(Vec::new())
        };
        let sees_internal = internal.is_some();
        moves.extend(internal.into_iter().flatten());
        Ok(Some(TxFacts {
            block_height: height,
            time: Some(time),
            tx_index: Some(self.num(&r["transactionIndex"], "transactionIndex")? as u32),
            success,
            from,
            fee: Some(gas * price + blob),
            moves,
            sees: Sees {
                native: true,
                internal: sees_internal,
                token: true,
            },
        }))
    }

    async fn is_contract(&self, address: &str) -> Result<bool> {
        self.lists_only("contract checks")?;
        let code = self.call("eth_getCode", json!([address, "latest"])).await?;
        let code = code.as_str().unwrap_or("0x");
        // An account delegating to code (EIP-7702) is still a key holder's account.
        let delegated = code.starts_with("0xef0100") && code.len() == 2 + 46;
        Ok(code != "0x" && !delegated)
    }

    /// Etherscan only. A token's history is `tokentx` for that contract. The native history
    /// is `txlist` (ether sent in successful transactions; the fee of every transaction the
    /// address sent, failed ones too) and `txlistinternal` (successful internal transfers,
    /// calls that move no ether left out), as the trace's index records them. A listed fee
    /// is gas used × gas price: Etherscan's price is the price paid (EIP-1559 included), so
    /// this is the receipt's fee without the blob fee of a blob transaction, which the trace's
    /// index leaves out too (checked on real transactions of types 0, 2 and 3, 2026-12-05).
    async fn history(
        &self,
        address: &str,
        token: Option<&str>,
        span: Span,
    ) -> Result<HistoryFacts> {
        let Endpoint::Etherscan { base, key } = &self.endpoint else {
            return Err(ProviderError::Unsupported(format!(
                "{}: address histories",
                self.name
            )));
        };
        let address = check_address(address)?;
        let (from, to) = (span.from_block, span.to_block);
        if let Some(token) = token {
            let token = check_address(token)?;
            let rows = self
                .list(
                    base,
                    key,
                    "tokentx",
                    &format!("&contractaddress={token}"),
                    &address,
                    from,
                    to,
                )
                .await?;
            let mut moves = Vec::with_capacity(rows.len());
            for r in &rows {
                let (Some(f), Some(t)) = (Self::addr(&r["from"]), Self::addr(&r["to"])) else {
                    return Err(self.bad(format!("tokentx for {address}: {r}")));
                };
                if Self::addr(&r["contractAddress"]).as_deref() != Some(token.as_str()) {
                    return Err(self.bad(format!(
                        "tokentx for {address}: a transfer of {} listed for {token}",
                        r["contractAddress"]
                    )));
                }
                moves.push(Listed {
                    tx_hash: self.row_hash(r, "tokentx")?,
                    block: self.row_block(r, "tokentx")?,
                    m: Move {
                        kind: TransferKind::Token,
                        from: f,
                        to: t,
                        token: Some(token.clone()),
                        amount: self.dec(r, "value", "tokentx")?,
                        optional: false,
                    },
                });
            }
            return Ok(HistoryFacts {
                moves,
                fees: Vec::new(),
                sees: Sees {
                    native: false,
                    internal: false,
                    token: true,
                },
                sees_fees: false,
            });
        }
        let txs = self
            .list(base, key, "txlist", "", &address, from, to)
            .await?;
        let internal = match self
            .list(base, key, "txlistinternal", "", &address, from, to)
            .await
        {
            // Blockscout has not processed the internal transfers of 2015-2017 blocks: it
            // refuses any range reaching into them. Like the trace's Blockscout reader, the
            // history is then listed from its first transaction, if that is after them;
            // otherwise Blockscout cannot list it (never a partial list).
            Err(e) if self.lists_only && e.to_string().contains("not yet been processed") => {
                let first = txs
                    .iter()
                    .filter_map(|r| self.row_block(r, "txlist").ok())
                    .min();
                match first {
                    Some(f) if f >= BLOCKSCOUT_EARLY_END => match self
                        .list(
                            base,
                            key,
                            "txlistinternal",
                            "",
                            &address,
                            from.max(BLOCKSCOUT_EARLY_END),
                            to,
                        )
                        .await
                    {
                        // Single later blocks can be unprocessed too (block 23,397,594,
                        // September 2025, still was in December 2026).
                        Err(e) if e.to_string().contains("not yet been processed") => {
                            return Err(ProviderError::Unsupported(format!(
                                "{}: some internal transfers in blocks {}-{to} are not \
                                 processed yet, so the native history of {address} cannot \
                                 be listed whole",
                                self.name,
                                from.max(BLOCKSCOUT_EARLY_END)
                            )));
                        }
                        r => r?,
                    },
                    _ => {
                        return Err(ProviderError::Unsupported(format!(
                            "{}: internal transfers of blocks before {BLOCKSCOUT_EARLY_END} \
                             are not processed yet, so the native history of {address} \
                             cannot be listed whole",
                            self.name
                        )));
                    }
                }
            }
            r => r?,
        };
        let mut moves = Vec::new();
        let mut fees = Vec::new();
        for r in &txs {
            let hash = self.row_hash(r, "txlist")?;
            let block = self.row_block(r, "txlist")?;
            let success = match r["isError"].as_str() {
                Some("0") => true,
                Some("1") => false,
                _ => return Err(self.bad(format!("txlist: {hash}: isError {}", r["isError"]))),
            };
            let Some(sender) = Self::addr(&r["from"]) else {
                return Err(self.bad(format!("txlist: {hash}: sender {}", r["from"])));
            };
            let value = self.dec(r, "value", "txlist")?;
            if success && value > 0 {
                let Some(to) = Self::addr(&r["to"]).or_else(|| Self::addr(&r["contractAddress"]))
                else {
                    return Err(self.bad(format!("txlist: {hash}: no recipient")));
                };
                moves.push(Listed {
                    tx_hash: hash.clone(),
                    block,
                    m: Move {
                        kind: TransferKind::Native,
                        from: sender.clone(),
                        to,
                        token: None,
                        amount: value,
                        optional: false,
                    },
                });
            }
            if sender == address {
                let fee = self
                    .dec(r, "gasUsed", "txlist")?
                    .checked_mul(self.dec(r, "gasPrice", "txlist")?)
                    .ok_or_else(|| self.bad(format!("txlist: {hash}: fee overflows")))?;
                fees.push(ListedFee {
                    tx_hash: hash,
                    block,
                    amount: fee,
                });
            }
        }
        for r in &internal {
            let hash = self.row_hash(r, "txlistinternal")?;
            let kind = r["type"].as_str().unwrap_or_default().to_ascii_lowercase();
            if r["isError"].as_str() != Some("0") || NOT_TRANSFERS.contains(&kind.as_str()) {
                continue;
            }
            let value = self.dec(r, "value", "txlistinternal")?;
            if value == 0 {
                continue;
            }
            let from = Self::addr(&r["from"]);
            let to = Self::addr(&r["to"]).or_else(|| Self::addr(&r["contractAddress"]));
            let (Some(from), Some(to)) = (from, to) else {
                return Err(self.bad(format!("txlistinternal: {hash}: {r}")));
            };
            moves.push(Listed {
                tx_hash: hash,
                block: self.row_block(r, "txlistinternal")?,
                m: Move {
                    kind: TransferKind::Internal,
                    from,
                    to,
                    token: None,
                    amount: value,
                    optional: false,
                },
            });
        }
        if self.lists_only {
            fees.clear();
        }
        Ok(HistoryFacts {
            moves,
            fees,
            sees: Sees {
                native: true,
                internal: true,
                token: false,
            },
            sees_fees: !self.lists_only,
        })
    }

    /// Etherscan only. Transactions: `txlist` (sent, received, or creating the address).
    /// Token transfers: Etherscan lists ERC-20, ERC-721 and ERC-1155 transfers apart; the
    /// count the trace recorded holds all of them, so they are added up.
    async fn activity_at_least(
        &self,
        address: &str,
        kind: Activity,
        n: u64,
        to_block: u64,
    ) -> Result<bool> {
        self.lists_only("activity counts")?;
        let Endpoint::Etherscan { base, key } = &self.endpoint else {
            return Err(ProviderError::Unsupported(format!(
                "{}: activity counts",
                self.name
            )));
        };
        let a = check_address(address)?;
        if n == 0 {
            return Ok(true);
        }
        if n > LIST_WINDOW {
            return Err(ProviderError::InvalidInput(format!(
                "{}: cannot count past {LIST_WINDOW} movements",
                self.name
            )));
        }
        let to = to_block;
        match kind {
            Activity::Transactions => self.has_rows(base, key, "txlist", &a, n, to).await,
            Activity::TokenTransfers => {
                if self.has_rows(base, key, "tokentx", &a, n, to).await? {
                    return Ok(true);
                }
                let nft = self.has_rows(base, key, "tokennfttx", &a, 1, to).await?;
                let multi = self.has_rows(base, key, "token1155tx", &a, 1, to).await?;
                if !nft && !multi {
                    return Ok(false);
                }
                let mut need = n - self.rows_under(base, key, "tokentx", &a, n, to).await?;
                if nft {
                    if self.has_rows(base, key, "tokennfttx", &a, need, to).await? {
                        return Ok(true);
                    }
                    need -= self
                        .rows_under(base, key, "tokennfttx", &a, need, to)
                        .await?;
                }
                Ok(multi
                    && self
                        .has_rows(base, key, "token1155tx", &a, need, to)
                        .await?)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_look_like_etherscan_keys() {
        assert!(is_etherscan_key("ABCDEFGHIJKLMNOPQRSTUVWXYZ12345678"));
        assert!(!is_etherscan_key("short"));
        assert!(!is_etherscan_key("ABCDEFGHIJKLMNOPQRSTUVWXYZ1234567&"));
    }
}
