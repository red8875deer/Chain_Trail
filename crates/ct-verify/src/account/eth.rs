//! Ethereum: a JSON-RPC node (a different implementation and operator from the Blockscout
//! index the trace reads). It sees top-level transfers, token events and fees, not internal
//! transfers (public nodes do not serve traces). Free public nodes keep only recent history:
//! a transaction they cannot find is "not available", never "not on the chain", unless the
//! block the trace names is available and lacks it.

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

pub struct EthRpc {
    name: String,
    url: String,
    transport: Arc<dyn Transport>,
}

impl EthRpc {
    pub fn new(
        name: impl Into<String>,
        url: impl Into<String>,
        transport: Arc<dyn Transport>,
    ) -> Self {
        EthRpc {
            name: name.into(),
            url: url.into(),
            transport,
        }
    }

    /// ethereum-rpc.publicnode.com: free, no key; history from block 15,500,000 (2022) only.
    pub fn publicnode(http: HttpClient) -> Self {
        Self::new(
            "ethereum-rpc.publicnode.com",
            "https://ethereum-rpc.publicnode.com",
            Arc::new(http),
        )
    }

    fn bad(&self, detail: impl Into<String>) -> ProviderError {
        ProviderError::BadResponse {
            source_name: self.name.clone(),
            detail: detail.into(),
        }
    }

    async fn call(&self, method: &str, params: Value) -> Result<Value> {
        let body =
            json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params}).to_string();
        let text = self
            .transport
            .post_json_text(&self.name, &self.url, &body)
            .await?;
        let v: Value =
            serde_json::from_str(&text).map_err(|e| self.bad(format!("{method}: {e}")))?;
        if let Some(e) = v.get("error") {
            // Pruned or archive-only history is unavailable here, not absent from the chain.
            return Err(ProviderError::Unavailable {
                source_name: self.name.clone(),
                detail: format!("{method}: {}", e["message"].as_str().unwrap_or("error")),
            });
        }
        Ok(v["result"].clone())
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
            return Err(self.bad(format!("{hash}: no receipt (unconfirmed?)")));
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
                internal: false,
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
