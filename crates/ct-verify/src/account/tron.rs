//! Tron: the TronGrid full node API (`/wallet/…`, not the indexed `/v1` lists the trace
//! reads) and Tronscan's transaction view, each parsed here independently.

use std::sync::Arc;

use async_trait::async_trait;
use ct_core::{Chain, TransferKind};
use ct_providers::{HttpClient, ProviderError, Result, Transport};
use serde::Deserialize;
use serde_json::Value;
use sha2::{Digest, Sha256};

use super::facts::{FactSource, Move, Sees, TxFacts, hex_u128, word_address};

const TRANSFER_TOPIC: &str = "ddf252ad1be2c89b69c2b068fc378daa952ba7f163c4a11628f55a4df523b3ef";

/// A Tron address from its 20-byte body (Base58Check of 0x41 + body).
pub fn tron_address(body: &[u8; 20]) -> String {
    let mut v = vec![0x41];
    v.extend_from_slice(body);
    bs58::encode(v).with_check().into_string()
}

/// A Tron address from hex with the 41 prefix.
fn tron_from_hex41(h: &str) -> Option<String> {
    let b = hex::decode(h).ok()?;
    if b.len() != 21 || b[0] != 0x41 {
        return None;
    }
    Some(tron_address(b[1..].try_into().ok()?))
}

fn check_hash(h: &str) -> Result<&str> {
    if h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit()) {
        Ok(h)
    } else {
        Err(ProviderError::InvalidInput(format!(
            "not a Tron transaction hash: {h}"
        )))
    }
}

fn bad(source: &str, detail: impl Into<String>) -> ProviderError {
    ProviderError::BadResponse {
        source_name: source.to_string(),
        detail: detail.into(),
    }
}

/// The TronGrid full node API. The transaction's raw bytes are checked against its id
/// (SHA-256), so its sender, contract and amount are proved; its effects (events, internal
/// transfers, fee, block) are the node's word.
pub struct TronNode {
    name: String,
    base: String,
    transport: Arc<dyn Transport>,
}

impl TronNode {
    pub fn new(
        name: impl Into<String>,
        base: impl Into<String>,
        transport: Arc<dyn Transport>,
    ) -> Self {
        TronNode {
            name: name.into(),
            base: base.into().trim_end_matches('/').to_string(),
            transport,
        }
    }

    pub fn trongrid(http: HttpClient) -> Self {
        Self::new(
            "api.trongrid.io (node API)",
            "https://api.trongrid.io",
            Arc::new(http),
        )
    }

    async fn get(&self, path: &str) -> Result<Value> {
        let url = format!("{}{path}", self.base);
        let body = self.transport.get_text(&self.name, &url).await?;
        serde_json::from_str(&body).map_err(|e| bad(&self.name, format!("{path}: {e}")))
    }
}

#[derive(Deserialize)]
struct Info {
    #[serde(rename = "blockNumber")]
    block_number: Option<u64>,
    #[serde(rename = "blockTimeStamp")]
    block_time_ms: Option<u64>,
    #[serde(default)]
    fee: u128,
    #[serde(default)]
    log: Vec<Log>,
    #[serde(default)]
    internal_transactions: Vec<Internal>,
}

#[derive(Deserialize)]
struct Log {
    address: String,
    #[serde(default)]
    topics: Vec<String>,
    #[serde(default)]
    data: String,
}

#[derive(Deserialize)]
struct Internal {
    caller_address: String,
    #[serde(rename = "transferTo_address")]
    to: String,
    #[serde(default, rename = "callValueInfo")]
    values: Vec<CallValue>,
    #[serde(default)]
    rejected: bool,
}

#[derive(Deserialize)]
struct CallValue {
    #[serde(default, rename = "callValue")]
    value: Option<u128>,
    #[serde(default, rename = "tokenId")]
    token_id: Option<String>,
}

#[async_trait]
impl FactSource for TronNode {
    fn name(&self) -> &str {
        &self.name
    }

    fn chain(&self) -> Chain {
        Chain::Tron
    }

    async fn tx(&self, hash: &str, _block: Option<u64>) -> Result<Option<TxFacts>> {
        let hash = check_hash(hash)?;
        let t = self
            .get(&format!("/wallet/gettransactionbyid?value={hash}"))
            .await?;
        if t.as_object().is_some_and(|o| o.is_empty()) {
            return Ok(None);
        }
        // The id is the SHA-256 of the raw transaction: its content is proved.
        let raw_hex = t["raw_data_hex"]
            .as_str()
            .ok_or_else(|| bad(&self.name, "no raw_data_hex"))?;
        let raw = hex::decode(raw_hex).map_err(|e| bad(&self.name, e.to_string()))?;
        if hex::encode(Sha256::digest(&raw)) != hash {
            return Err(bad(
                &self.name,
                format!("{hash}: raw transaction does not hash to its id"),
            ));
        }
        let success = t["ret"][0]["contractRet"].as_str() == Some("SUCCESS");
        let contract = &t["raw_data"]["contract"][0];
        let value = &contract["parameter"]["value"];
        let from = value["owner_address"].as_str().and_then(tron_from_hex41);
        let mut moves = Vec::new();
        if success {
            match contract["type"].as_str() {
                Some("TransferContract") => {
                    if let (Some(f), Some(to), Some(a)) = (
                        from.clone(),
                        value["to_address"].as_str().and_then(tron_from_hex41),
                        value["amount"].as_u64(),
                    ) {
                        moves.push(Move {
                            kind: TransferKind::Native,
                            from: f,
                            to,
                            token: None,
                            amount: a as u128,
                            optional: false,
                        });
                    }
                }
                Some("TriggerSmartContract") => {
                    if let (Some(f), Some(to), Some(a)) = (
                        from.clone(),
                        value["contract_address"].as_str().and_then(tron_from_hex41),
                        value["call_value"].as_u64().filter(|a| *a > 0),
                    ) {
                        moves.push(Move {
                            kind: TransferKind::Native,
                            from: f,
                            to,
                            token: None,
                            amount: a as u128,
                            optional: false,
                        });
                    }
                }
                _ => {}
            }
        }
        let info: Info = serde_json::from_value(
            self.get(&format!("/wallet/gettransactioninfobyid?value={hash}"))
                .await?,
        )
        .map_err(|e| bad(&self.name, format!("{hash} info: {e}")))?;
        let Some(block_height) = info.block_number else {
            return Err(bad(&self.name, format!("{hash}: no block (unconfirmed?)")));
        };
        if success {
            for l in &info.log {
                if l.topics.len() != 3 || l.topics[0] != TRANSFER_TOPIC || l.data.len() != 64 {
                    continue;
                }
                let (Some(f), Some(to), Some(token)) = (
                    word_address(&l.topics[1]),
                    word_address(&l.topics[2]),
                    hex::decode(&l.address)
                        .ok()
                        .and_then(|b| <[u8; 20]>::try_from(b).ok()),
                ) else {
                    continue;
                };
                let Some(amount) = hex_u128(&l.data) else {
                    continue;
                };
                moves.push(Move {
                    kind: TransferKind::Token,
                    from: tron_address(&f),
                    to: tron_address(&to),
                    token: Some(tron_address(&token)),
                    amount,
                    optional: false,
                });
            }
            for i in info.internal_transactions.iter().filter(|i| !i.rejected) {
                let (Some(f), Some(to)) =
                    (tron_from_hex41(&i.caller_address), tron_from_hex41(&i.to))
                else {
                    continue;
                };
                for v in &i.values {
                    if v.token_id.is_none()
                        && let Some(a) = v.value.filter(|a| *a > 0)
                    {
                        moves.push(Move {
                            kind: TransferKind::Internal,
                            from: f.clone(),
                            to: to.clone(),
                            token: None,
                            amount: a,
                            optional: false,
                        });
                    }
                }
            }
        }
        Ok(Some(TxFacts {
            block_height,
            time: info.block_time_ms.map(|ms| ms / 1000),
            tx_index: None,
            success,
            from,
            fee: Some(info.fee),
            moves,
            sees: Sees {
                native: true,
                internal: true,
                token: true,
            },
        }))
    }

    async fn is_contract(&self, address: &str) -> Result<bool> {
        if !address.bytes().all(|b| b.is_ascii_alphanumeric()) {
            return Err(ProviderError::InvalidInput(format!(
                "not a Tron address: {address}"
            )));
        }
        let c = self
            .get(&format!("/wallet/getcontract?value={address}&visible=true"))
            .await?;
        Ok(c.get("contract_address").is_some())
    }
}

/// Tronscan's transaction view: another operator's index of the same chain.
pub struct Tronscan {
    name: String,
    base: String,
    transport: Arc<dyn Transport>,
}

impl Tronscan {
    pub fn new(
        name: impl Into<String>,
        base: impl Into<String>,
        transport: Arc<dyn Transport>,
    ) -> Self {
        Tronscan {
            name: name.into(),
            base: base.into().trim_end_matches('/').to_string(),
            transport,
        }
    }

    pub fn mainnet(http: HttpClient) -> Self {
        Self::new(
            "apilist.tronscanapi.com",
            "https://apilist.tronscanapi.com",
            Arc::new(http),
        )
    }
}

fn u128_of(v: &Value) -> Option<u128> {
    match v {
        Value::Number(n) => n.as_u64().map(u128::from),
        Value::String(s) => s.parse().ok(),
        _ => None,
    }
}

#[async_trait]
impl FactSource for Tronscan {
    fn name(&self) -> &str {
        &self.name
    }

    fn chain(&self) -> Chain {
        Chain::Tron
    }

    async fn tx(&self, hash: &str, _block: Option<u64>) -> Result<Option<TxFacts>> {
        let hash = check_hash(hash)?;
        let url = format!("{}/api/transaction-info?hash={hash}", self.base);
        let body = self.transport.get_text(&self.name, &url).await?;
        let t: Value =
            serde_json::from_str(&body).map_err(|e| bad(&self.name, format!("{hash}: {e}")))?;
        if t.get("hash").and_then(Value::as_str) != Some(hash) {
            return Ok(None);
        }
        let block_height = t["block"]
            .as_u64()
            .ok_or_else(|| bad(&self.name, format!("{hash}: no block")))?;
        let success = t["contractRet"].as_str() == Some("SUCCESS");
        let from = t["ownerAddress"].as_str().map(str::to_string);
        let mut moves = Vec::new();
        if success {
            let data = &t["contractData"];
            let native = match t["contractType"].as_u64() {
                Some(1) => t["toAddress"].as_str().zip(u128_of(&data["amount"])),
                Some(31) => data["contract_address"]
                    .as_str()
                    .zip(u128_of(&data["call_value"])),
                _ => None,
            };
            if let (Some(f), Some((to, a))) = (from.clone(), native.filter(|(_, a)| *a > 0)) {
                moves.push(Move {
                    kind: TransferKind::Native,
                    from: f,
                    to: to.to_string(),
                    token: None,
                    amount: a,
                    optional: false,
                });
            }
            for x in t["trc20TransferInfo"].as_array().into_iter().flatten() {
                let (Some(f), Some(to), Some(c), Some(a)) = (
                    x["from_address"].as_str(),
                    x["to_address"].as_str(),
                    x["contract_address"].as_str(),
                    u128_of(&x["amount_str"]),
                ) else {
                    continue;
                };
                moves.push(Move {
                    kind: TransferKind::Token,
                    from: f.into(),
                    to: to.into(),
                    token: Some(c.into()),
                    amount: a,
                    optional: false,
                });
            }
        }
        let c = &t["cost"];
        let fee = ["fee", "net_fee", "energy_fee", "multi_sign_fee", "memoFee"]
            .iter()
            .map(|k| u128_of(&c[k]).unwrap_or(0))
            .sum();
        Ok(Some(TxFacts {
            block_height,
            time: t["timestamp"].as_u64().map(|ms| ms / 1000),
            tx_index: None,
            success,
            from,
            fee: Some(fee),
            moves,
            // Its internal-transfer list is not read here.
            sees: Sees {
                native: true,
                internal: false,
                token: true,
            },
        }))
    }

    async fn is_contract(&self, _address: &str) -> Result<bool> {
        Err(ProviderError::Unsupported(format!(
            "{}: contract check",
            self.name
        )))
    }
}
