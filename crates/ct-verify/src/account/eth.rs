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

use std::sync::Arc;

use async_trait::async_trait;
use ct_core::{Chain, TransferKind};
use ct_providers::{HttpClient, ProviderError, Result, Transport};
use serde_json::{Value, json};

use super::facts::{FactSource, Move, Sees, TxFacts, hex_u128, word_address};

const TRANSFER_TOPIC: &str = "0xddf252ad1be2c89b69c2b068fc378daa952ba7f163c4a11628f55a4df523b3ef";
/// Wrapped-ether deposit and withdrawal events, which some indexers list as token transfers.
const DEPOSIT_TOPIC: &str = "0xe1fffcc4923d04b559f4d29a8bfc6cda04eb5b0d3c460751c2402c5c5cc9109c";
const WITHDRAWAL_TOPIC: &str = "0x7fcf532c15f0a6db0bd6d0e038bea71d30d808c7d98cb3bf7268a95bf5081b65";
const ZERO: &str = "0x0000000000000000000000000000000000000000";

/// Etherscan's multichain API (V2) for Ethereum mainnet.
pub const ETHERSCAN_API: &str = "https://api.etherscan.io/v2/api";
/// Retries after Etherscan's "rate limit reached" (a daily limit is not waited out: the
/// last retry waits about 10 s).
const ETHERSCAN_RETRIES: u32 = 5;

enum Endpoint {
    Rpc { url: String },
    Etherscan { base: String, key: String },
}

pub struct EthRpc {
    name: String,
    endpoint: Endpoint,
    transport: Arc<dyn Transport>,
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
        let code = self.call("eth_getCode", json!([address, "latest"])).await?;
        let code = code.as_str().unwrap_or("0x");
        // An account delegating to code (EIP-7702) is still a key holder's account.
        let delegated = code.starts_with("0xef0100") && code.len() == 2 + 46;
        Ok(code != "0x" && !delegated)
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
