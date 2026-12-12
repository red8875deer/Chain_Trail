//! Tron: the TronGrid full node API (`/wallet/…`) and Tronscan, each parsed here
//! independently.
//!
//! - Transactions: the node's own view (raw bytes checked against the id) and Tronscan's.
//! - Whole histories: Tronscan's lists (another operator's index; the trace reads TronGrid's
//!   `/v1` lists): `/api/token_trc20/transfers`, and for TRX `/api/transaction` (transfers,
//!   TRX sent with contract calls, fees) with `/api/internal-transaction`.
//! - Activity counts: TronGrid's `/v1` lists, counted the way the recorded counts (Tronscan's
//!   account view) count.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use ct_core::{Chain, TransferKind};
use ct_providers::{HttpClient, ProviderError, Result, Transport};
use serde::Deserialize;
use serde_json::Value;
use sha2::{Digest, Sha256};

use super::facts::{
    Activity, FactSource, HistoryFacts, Listed, ListedFee, Move, Sees, Span, TxFacts,
    UnaddressedFact, hex_u128, word_address,
};

const TRANSFER_TOPIC: &str = "ddf252ad1be2c89b69c2b068fc378daa952ba7f163c4a11628f55a4df523b3ef";

/// TronGrid's largest `/v1` list page.
const TRONGRID_PAGE: usize = 200;
/// Tronscan's largest list page, and how far it pages by offset into one listing: `start`
/// + `limit` at most 10,000 (both measured 2026-12-05).
const TRONSCAN_PAGE: usize = 50;
const TRONSCAN_REACH: usize = 10_000;
/// Seconds a Tronscan time window is widened by at each end; rows are then kept by block,
/// so a block time a little off cannot cut a span short.
const WINDOW_MARGIN_S: u64 = 60;

/// Whether a transaction in a block executed, from its recorded result (`contractRet`) and
/// whether the virtual machine ran it (a contract call or creation). A system contract (a TRX
/// or TRC-10 transfer, a vote, a freeze) is in a block only once it executed: one that fails
/// its checks is refused, never recorded as failed. Its result was not written before the
/// virtual machine (October 2018), and two block producers wrote `DEFAULT` in June 2019
/// (Tronscan's lists show that, its transaction pages `SUCCESS`); any other value on a system
/// contract, or a contract call without a result, is an error, never a guess.
fn executed(source: &str, hash: &str, result: Option<&str>, vm: bool) -> Result<bool> {
    match (result, vm) {
        (Some("SUCCESS"), _) => Ok(true),
        (None | Some("DEFAULT"), false) => Ok(true),
        (None | Some("DEFAULT"), true) => Err(bad(
            source,
            format!("{hash}: a contract call without its result"),
        )),
        (Some(_), true) => Ok(false),
        (Some(r), false) => Err(bad(
            source,
            format!(
                "{hash}: a system contract recorded as {r}, which a block holds only once it executed"
            ),
        )),
    }
}

/// The fee a transaction paid (sun, every part), from a node's transaction info, which leaves
/// a zero fee out.
async fn node_fee(transport: &dyn Transport, source: &str, node: &str, hash: &str) -> Result<u128> {
    let url = format!("{node}/wallet/gettransactioninfobyid?value={hash}");
    let body = transport.get_text(source, &url).await?;
    let info: Value =
        serde_json::from_str(&body).map_err(|e| bad(source, format!("{hash} info: {e}")))?;
    if info["id"].as_str() != Some(hash) {
        return Err(bad(source, format!("{hash}: not in the node's answer")));
    }
    match &info["fee"] {
        Value::Null => Ok(0),
        f => u128_of(f).ok_or_else(|| bad(source, format!("{hash}: no fee"))),
    }
}

/// Contract types of the Bancor exchanges (TRX and TRC-10 tokens in a pool, ADR-0039), by
/// name and by Tronscan's number.
const EXCHANGE_TYPES: [(&str, u64); 4] = [
    ("ExchangeCreateContract", 41),
    ("ExchangeInjectContract", 42),
    ("ExchangeWithdrawContract", 43),
    ("ExchangeTransactionContract", 44),
];

/// The TRX a Bancor exchange transaction moved, from Tronscan's transaction view alone
/// (ADR-0039): TRX the contract names (`"_"`), or a sale's `exchange_received_amount` when
/// its `exchange_info` pairs TRX. `None`: the view does not say (the other side of an
/// injection or a withdrawal); `Some(empty)`: no TRX moved, or not an exchange transaction.
fn scan_exchange_leg(t: &Value) -> Option<Vec<UnaddressedFact>> {
    let Some(kind) = t["contractType"].as_u64() else {
        return Some(Vec::new());
    };
    if !EXCHANGE_TYPES.iter().any(|(_, k)| *k == kind) {
        return Some(Vec::new());
    }
    let owner = t["ownerAddress"].as_str()?.to_string();
    let d = &t["contractData"];
    let trx = |x: &Value| x.as_str() == Some("_");
    let leg = |inflow: bool, amount: Option<u128>| {
        let amount = amount?;
        Some(
            (amount > 0)
                .then(|| UnaddressedFact {
                    owner: owner.clone(),
                    inflow,
                    amount,
                })
                .into_iter()
                .collect(),
        )
    };
    if kind == 41 {
        return if trx(&d["first_token_id"]) {
            leg(false, u128_of(&d["first_token_balance"]))
        } else if trx(&d["second_token_id"]) {
            leg(false, u128_of(&d["second_token_balance"]))
        } else {
            None
        };
    }
    if trx(&d["token_id"]) {
        return leg(kind == 43, u128_of(&d["quant"]));
    }
    if kind != 44 {
        return None;
    }
    let e = &t["exchange_info"];
    let pairs_trx = [&e["first_token_name"], &e["second_token_name"]]
        .iter()
        .any(|n| trx(n));
    if !pairs_trx {
        // Said only where the view names the pair.
        return (e["first_token_name"].is_string() && e["second_token_name"].is_string())
            .then(Vec::new);
    }
    leg(true, u128_of(&t["exchange_received_amount"]))
}

/// The TRX a Bancor exchange transaction moved between its sender and the exchange's pool,
/// from a node's own answers (token ids in hex: TRX is `5f`, the bytes of `"_"`), as
/// java-tron's actuators move it: a creation pays both of its balances; an injection pays
/// `quant` of the token it names and `exchange_inject_another_amount` of the pair's other
/// one; a withdrawal receives `quant` and `exchange_withdraw_another_amount`; a sale pays
/// `quant` and receives `exchange_received_amount`. `None`: no TRX moved (a pair of two
/// TRC-10 tokens) or not an exchange transaction.
async fn node_exchange_leg(
    transport: &dyn Transport,
    source: &str,
    node: &str,
    hash: &str,
) -> Result<Option<UnaddressedFact>> {
    let get = |path: String| async move {
        let body = transport.get_text(source, &format!("{node}{path}")).await?;
        serde_json::from_str::<Value>(&body).map_err(|e| bad(source, format!("{hash}: {e}")))
    };
    let t = get(format!("/wallet/gettransactionbyid?value={hash}")).await?;
    if t["txID"].as_str() != Some(hash) {
        return Err(bad(source, format!("{hash}: not in the node's answer")));
    }
    let c = &t["raw_data"]["contract"][0];
    let Some(kind) = c["type"].as_str() else {
        return Err(bad(source, format!("{hash}: no contract")));
    };
    if !EXCHANGE_TYPES.iter().any(|(k, _)| *k == kind) {
        return Ok(None);
    }
    let v = &c["parameter"]["value"];
    let owner = v["owner_address"]
        .as_str()
        .and_then(tron_from_hex41)
        .ok_or_else(|| bad(source, format!("{hash}: no sender")))?;
    let trx = |x: &Value| x.as_str() == Some("5f");
    let num =
        |x: &Value, what: &str| u128_of(x).ok_or_else(|| bad(source, format!("{hash}: no {what}")));
    let leg = |inflow: bool, amount: u128| {
        Ok((amount > 0).then(|| UnaddressedFact {
            owner: owner.clone(),
            inflow,
            amount,
        }))
    };
    if kind == "ExchangeCreateContract" {
        return if trx(&v["first_token_id"]) {
            leg(false, num(&v["first_token_balance"], "first balance")?)
        } else if trx(&v["second_token_id"]) {
            leg(false, num(&v["second_token_balance"], "second balance")?)
        } else {
            Ok(None)
        };
    }
    let into = match kind {
        "ExchangeInjectContract" => Some(false),
        "ExchangeWithdrawContract" => Some(true),
        _ => None,
    };
    if trx(&v["token_id"]) {
        return leg(into.unwrap_or(false), num(&v["quant"], "amount")?);
    }
    let id = v["exchange_id"]
        .as_u64()
        .ok_or_else(|| bad(source, format!("{hash}: no exchange id")))?;
    let e = get(format!("/wallet/getexchangebyid?id={id}")).await?;
    if e["exchange_id"].as_u64() != Some(id) {
        return Err(bad(
            source,
            format!("exchange {id}: not in the node's answer"),
        ));
    }
    if !trx(&e["first_token_id"]) && !trx(&e["second_token_id"]) {
        return Ok(None);
    }
    let info = get(format!("/wallet/gettransactioninfobyid?value={hash}")).await?;
    let key = match into {
        None => "exchange_received_amount",
        Some(false) => "exchange_inject_another_amount",
        Some(true) => "exchange_withdraw_another_amount",
    };
    leg(into.unwrap_or(true), num(&info[key], key)?)
}

/// A block's timestamp (Unix ms) from a node's header-only block view.
async fn block_time_ms(
    transport: &dyn Transport,
    source: &str,
    node: &str,
    num: u64,
) -> Result<u64> {
    let url = format!("{node}/wallet/getblock?id_or_num={num}&detail=false");
    let body = transport.get_text(source, &url).await?;
    let b: Value =
        serde_json::from_str(&body).map_err(|e| bad(source, format!("block {num}: {e}")))?;
    let raw = &b["block_header"]["raw_data"];
    // Block 0 has no number field.
    if raw["number"].as_u64().unwrap_or(0) != num {
        return Err(bad(
            source,
            format!("block {num}: not in the node's answer"),
        ));
    }
    raw["timestamp"]
        .as_u64()
        .ok_or_else(|| bad(source, format!("block {num}: no timestamp")))
}

fn check_address(a: &str) -> Result<&str> {
    if a.len() == 34 && a.starts_with('T') && a.bytes().all(|b| b.is_ascii_alphanumeric()) {
        Ok(a)
    } else {
        Err(ProviderError::InvalidInput(format!(
            "not a Tron address: {a}"
        )))
    }
}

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
///
/// With TronGrid's `/v1` account lists (`with_lists`; a plain java-tron node has none) it
/// also counts an address's activity for the busy-wallet check.
pub struct TronNode {
    name: String,
    base: String,
    transport: Arc<dyn Transport>,
    lists: bool,
    page: usize,
    /// Counts so far, by (address, block): the busy-wallet check asks for 1,000, then 10,000.
    tallies: Mutex<HashMap<(String, u64), ActivityTally>>,
}

impl TronNode {
    /// A node API at `base`, for transactions and contract checks only.
    pub fn new(
        name: impl Into<String>,
        base: impl Into<String>,
        transport: Arc<dyn Transport>,
    ) -> Self {
        TronNode {
            name: name.into(),
            base: base.into().trim_end_matches('/').to_string(),
            transport,
            lists: false,
            page: TRONGRID_PAGE,
            tallies: Mutex::new(HashMap::new()),
        }
    }

    /// TronGrid, with its account lists.
    pub fn trongrid(http: HttpClient) -> Self {
        Self::new(
            "api.trongrid.io (node API)",
            "https://api.trongrid.io",
            Arc::new(http),
        )
        .with_lists()
    }

    /// Count activity from the `/v1` account lists this host serves (TronGrid's index).
    pub fn with_lists(mut self) -> Self {
        self.lists = true;
        self
    }

    /// Rows a list page (TronGrid gives at most 200, the default; smaller is for tests).
    pub fn with_page_size(mut self, rows: usize) -> Self {
        self.page = rows.clamp(1, TRONGRID_PAGE);
        self
    }

    async fn get(&self, path: &str) -> Result<Value> {
        let url = format!("{}{path}", self.base);
        let body = self.transport.get_text(&self.name, &url).await?;
        serde_json::from_str(&body).map_err(|e| bad(&self.name, format!("{path}: {e}")))
    }

    /// The timestamp (Unix ms) of block `num`.
    pub async fn block_time_ms(&self, num: u64) -> Result<u64> {
        block_time_ms(self.transport.as_ref(), &self.name, &self.base, num).await
    }

    /// The next page of the `/v1` list `list` of `address` up to block `to_block` (time
    /// `t_ms`), newest first, from `at`, which it moves on. Only solidified (irreversible)
    /// data.
    async fn next_page(
        &self,
        address: &str,
        list: &str,
        (to_block, t_ms): (u64, u64),
        at: &mut Cursor,
    ) -> Result<Vec<Value>> {
        // TronGrid compares the bounds by the second; the next block is 3 s later.
        let mut path = format!(
            "/v1/accounts/{address}/{list}?only_confirmed=true&order_by=block_timestamp,desc&limit={}&max_timestamp={}",
            self.page,
            t_ms + 999
        );
        match at {
            Cursor::Start => {}
            Cursor::At(fp) => path.push_str(&format!("&fingerprint={fp}")),
            Cursor::End => return Ok(Vec::new()),
        }
        let mut v = self.get(&path).await?;
        if v["success"].as_bool() != Some(true) {
            return Err(bad(
                &self.name,
                format!(
                    "{path}: {}",
                    v["error"].as_str().unwrap_or("success: false")
                ),
            ));
        }
        let Value::Array(mut rows) = v["data"].take() else {
            return Err(bad(&self.name, format!("{path}: no data")));
        };
        // A short page is the end, fingerprint or not.
        *at = match v["meta"]["fingerprint"].as_str().filter(|s| !s.is_empty()) {
            Some(fp) if rows.len() >= self.page => Cursor::At(fp.to_string()),
            _ => Cursor::End,
        };
        for r in &rows {
            if r["block_timestamp"].as_u64().is_none() {
                return Err(bad(&self.name, format!("{path}: a row without its time")));
            }
        }
        // Never trust the filter alone.
        rows.retain(|r| {
            r["block_timestamp"].as_u64().is_some_and(|t| t <= t_ms)
                && r["blockNumber"].as_u64().is_none_or(|b| b <= to_block)
        });
        Ok(rows)
    }

    /// Reads on until `tally` answers whether the address had `n` movements of `kind`. The
    /// TRC-20 list is read first: it serves both counts and its pages are lighter.
    async fn count(
        &self,
        address: &str,
        kind: Activity,
        n: usize,
        upto: (u64, u64),
        tally: &mut ActivityTally,
    ) -> Result<bool> {
        let name = self.name.as_str();
        let id = |r: &Value, field: &str| -> Result<String> {
            r[field]
                .as_str()
                .map(str::to_ascii_lowercase)
                .ok_or_else(|| bad(name, format!("a list row without its {field}")))
        };
        loop {
            let have = match kind {
                Activity::TokenTransfers => tally.transfers,
                Activity::Transactions => tally.ids.len(),
            };
            if have >= n {
                return Ok(true);
            }
            if !matches!(tally.trc20, Cursor::End) {
                let rows = self
                    .next_page(address, "transactions/trc20", upto, &mut tally.trc20)
                    .await?;
                for r in rows
                    .iter()
                    .filter(|r| r["type"].as_str() == Some("Transfer"))
                {
                    tally.transfers += 1;
                    tally.ids.insert(id(r, "transaction_id")?);
                }
            } else if kind == Activity::Transactions && !matches!(tally.txs, Cursor::End) {
                let rows = self
                    .next_page(address, "transactions", upto, &mut tally.txs)
                    .await?;
                for r in rows.iter().filter(|r| counts_as_transaction(r, address)) {
                    tally.ids.insert(id(r, "txID")?);
                }
            } else {
                return Ok(false);
            }
        }
    }
}

/// Where a TronGrid list read continues.
#[derive(Debug, Default)]
enum Cursor {
    #[default]
    Start,
    At(String),
    End,
}

/// What has been counted of an address's activity up to one block, so that a larger count
/// goes on from a smaller one.
#[derive(Debug, Default)]
struct ActivityTally {
    /// Transactions: of the transaction list, and of the TRC-20 transfers.
    ids: HashSet<String>,
    /// TRC-20 `Transfer` rows.
    transfers: usize,
    trc20: Cursor,
    txs: Cursor,
}

/// Whether a row of TronGrid's transaction list is one of the address's transactions as
/// Tronscan's account view counts them (the recorded count): every one but a resource
/// delegation another account made to it (measured 2026-12-05 on five addresses).
fn counts_as_transaction(r: &Value, address: &str) -> bool {
    let c = &r["raw_data"]["contract"][0];
    let delegation = matches!(
        c["type"].as_str(),
        Some("DelegateResourceContract" | "UnDelegateResourceContract")
    );
    !delegation
        || c["parameter"]["value"]["owner_address"]
            .as_str()
            .and_then(tron_from_hex41)
            .as_deref()
            == Some(address)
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
        let contract = &t["raw_data"]["contract"][0];
        let success = executed(
            &self.name,
            hash,
            t["ret"][0]["contractRet"].as_str(),
            matches!(
                contract["type"].as_str(),
                Some("TriggerSmartContract" | "CreateSmartContract")
            ),
        )?;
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
                        });
                    }
                }
                // TRX paid for a TRC-10 token at its sale, to its issuer (ADR-0039).
                Some("ParticipateAssetIssueContract") => {
                    if let (Some(f), Some(to), Some(a)) = (
                        from.clone(),
                        value["to_address"].as_str().and_then(tron_from_hex41),
                        value["amount"].as_u64().filter(|a| *a > 0),
                    ) {
                        moves.push(Move {
                            kind: TransferKind::Native,
                            from: f,
                            to,
                            token: None,
                            amount: a as u128,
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
                        });
                    }
                }
            }
        }
        // TRX through a Bancor exchange (ADR-0039), read by its own requests to the node.
        let unaddressed = match contract["type"].as_str() {
            Some(k) if success && EXCHANGE_TYPES.iter().any(|(x, _)| *x == k) => {
                node_exchange_leg(self.transport.as_ref(), &self.name, &self.base, hash)
                    .await?
                    .into_iter()
                    .collect()
            }
            _ => Vec::new(),
        };
        Ok(Some(TxFacts {
            unaddressed: Some(unaddressed),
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
            deposits: None,
            delivered: Vec::new(),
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

    /// Counted from TronGrid's lists as the recorded counts (Tronscan's account view) count:
    /// token transfers are the TRC-20 `Transfer` rows (not `Approval`); transactions are the
    /// distinct transactions of the transaction list (less resource delegations made to the
    /// address) and those in which it only receives a TRC-20 token, which that list leaves
    /// out.
    async fn activity_at_least(
        &self,
        address: &str,
        kind: Activity,
        n: u64,
        to_block: u64,
    ) -> Result<bool> {
        if !self.lists {
            return Err(ProviderError::Unsupported(format!(
                "{}: activity counts",
                self.name
            )));
        }
        check_address(address)?;
        if n == 0 {
            return Ok(true);
        }
        let n = usize::try_from(n).unwrap_or(usize::MAX);
        let t = self.block_time_ms(to_block).await?;
        let key = (address.to_string(), to_block);
        // Taken out while counting (no lock across a request); a concurrent count of the
        // same address starts afresh, which is slower but as right.
        let mut tally = self
            .tallies
            .lock()
            .unwrap()
            .remove(&key)
            .unwrap_or_default();
        let r = self
            .count(address, kind, n, (to_block, t), &mut tally)
            .await;
        self.tallies.lock().unwrap().insert(key, tally);
        r
    }
}

/// Tronscan: another operator's index of the same chain. Its transaction view, and (with
/// `with_lists`) its lists of an address's movements for whole-history checks.
pub struct Tronscan {
    name: String,
    base: String,
    transport: Arc<dyn Transport>,
    /// A node API that dates blocks (Tronscan's lists filter by time); `None`: no lists.
    node: Option<String>,
    page: usize,
}

/// One of Tronscan's lists of an address's movements.
struct ScanList {
    /// Path and fixed query (address, token, order), without time window or paging.
    query: String,
    /// The field that holds the rows, and each row's time field (Unix ms).
    rows: &'static str,
    time: &'static str,
    /// A row's identity (rows of one block are told apart by it).
    key: fn(&Value) -> Option<String>,
}

impl Tronscan {
    /// Tronscan at `base`, for its transaction view only.
    pub fn new(
        name: impl Into<String>,
        base: impl Into<String>,
        transport: Arc<dyn Transport>,
    ) -> Self {
        Tronscan {
            name: name.into(),
            base: base.into().trim_end_matches('/').to_string(),
            transport,
            node: None,
            page: TRONSCAN_PAGE,
        }
    }

    /// Tronscan's public API, with its lists (blocks dated by TronGrid's node API).
    pub fn mainnet(http: HttpClient) -> Self {
        Self::new(
            "apilist.tronscanapi.com",
            "https://apilist.tronscanapi.com",
            Arc::new(http),
        )
        .with_lists("https://api.trongrid.io")
    }

    /// List address histories, dating blocks with the node API at `node` (`/wallet/getblock`)
    /// where the trace's data does not.
    pub fn with_lists(mut self, node: impl Into<String>) -> Self {
        self.node = Some(node.into().trim_end_matches('/').to_string());
        self
    }

    async fn get(&self, path: &str) -> Result<Value> {
        let url = format!("{}{path}", self.base);
        let body = self.transport.get_text(&self.name, &url).await?;
        serde_json::from_str(&body).map_err(|e| bad(&self.name, format!("{path}: {e}")))
    }

    /// The time window (Unix ms, both ends included) that holds a span's blocks, widened.
    async fn window(&self, node: &str, span: Span) -> Result<(u64, u64)> {
        let time = async |t: Option<u64>, block: u64| match t {
            Some(t) => Ok(t),
            None => {
                Ok(block_time_ms(self.transport.as_ref(), &self.name, node, block).await? / 1000)
            }
        };
        let from = if span.from_block == 0 {
            0
        } else {
            time(span.from_time, span.from_block).await?
        };
        let to = time(span.to_time, span.to_block).await?;
        Ok((
            from.saturating_sub(WINDOW_MARGIN_S) * 1000,
            (to + WINDOW_MARGIN_S) * 1000 + 999,
        ))
    }

    /// One page of a list in a time window from offset `start`: newest first, every row in
    /// the window, or an error.
    async fn page(&self, l: &ScanList, lo: u64, hi: u64, start: usize) -> Result<Vec<Value>> {
        let path = format!(
            "{}&start_timestamp={lo}&end_timestamp={hi}&limit={}&start={start}",
            l.query, self.page
        );
        let mut v = self.get(&path).await?;
        let Value::Array(rows) = v[l.rows].take() else {
            return Err(bad(&self.name, format!("{path}: no {}", l.rows)));
        };
        if rows.len() > self.page {
            return Err(bad(&self.name, format!("{path}: more rows than asked for")));
        }
        let mut last = u64::MAX;
        for r in &rows {
            let t = r[l.time]
                .as_u64()
                .ok_or_else(|| bad(&self.name, format!("{path}: a row without its time")))?;
            if t < lo || t > hi {
                return Err(bad(
                    &self.name,
                    format!("{path}: a row outside the time asked for"),
                ));
            }
            if t > last {
                return Err(bad(&self.name, format!("{path}: rows not newest first")));
            }
            last = t;
        }
        Ok(rows)
    }

    /// Every row of a list at time `t` (one block), by offset. Tronscan does not say how it
    /// orders rows of one time, so no row may repeat across pages: rows that do mean the order
    /// changed between requests, and some may have been missed.
    async fn one_time(&self, l: &ScanList, t: u64) -> Result<Vec<Value>> {
        let mut rows = Vec::new();
        let mut keys = HashSet::new();
        for start in (0..).step_by(self.page) {
            if start + self.page > TRONSCAN_REACH {
                return Err(bad(
                    &self.name,
                    format!(
                        "{}: more rows in the block at {t} than it can page through",
                        l.query
                    ),
                ));
            }
            let part = self.page(l, t, t, start).await?;
            let n = part.len();
            for r in part {
                let k = (l.key)(&r)
                    .ok_or_else(|| bad(&self.name, format!("{}: a row without its id", l.query)))?;
                if !keys.insert(k.clone()) {
                    return Err(bad(
                        &self.name,
                        format!(
                            "{}: rows of the block at {t} repeat between pages ({k})",
                            l.query
                        ),
                    ));
                }
                rows.push(r);
            }
            if n < self.page {
                return Ok(rows);
            }
        }
        unreachable!("the offsets end at its reach")
    }

    /// Every row of a list in a time window (Unix ms, both ends included). Tronscan pages
    /// by offset, a few rows at a time, no further than its first 10,000, and does not say how
    /// it orders rows of one time; so each request starts from the newest time not yet read
    /// whole, and the rows of the oldest time on a full page are read again with the next.
    async fn list(&self, l: &ScanList, lo: u64, mut hi: u64) -> Result<Vec<Value>> {
        let time = |r: &Value| r[l.time].as_u64().unwrap_or(0);
        let mut out = Vec::new();
        loop {
            let page = self.page(l, lo, hi, 0).await?;
            if page.len() < self.page {
                out.extend(page);
                return Ok(out);
            }
            let (newest, oldest) = (time(&page[0]), time(&page[page.len() - 1]));
            if newest > oldest {
                out.extend(page.into_iter().filter(|r| time(r) > oldest));
                hi = oldest;
            } else {
                // A whole page of one block.
                out.extend(self.one_time(l, oldest).await?);
                if oldest <= lo {
                    return Ok(out);
                }
                hi = oldest - 1;
            }
        }
    }

    /// TRX: transfers and TRX sent with contract calls (`/api/transaction`, with the fees the
    /// address paid), and internal transfers (`/api/internal-transaction`), classified as the
    /// trace's TronGrid history classifies them.
    async fn native_history(&self, address: &str, node: &str, span: Span) -> Result<HistoryFacts> {
        let (lo, hi) = self.window(node, span).await?;
        let in_span = |b: u64| (span.from_block..=span.to_block).contains(&b);
        let name = self.name.as_str();
        let txs = self
            .list(
                &ScanList {
                    query: format!("/api/transaction?address={address}&sort=-timestamp"),
                    rows: "data",
                    time: "timestamp",
                    key: |r| r["hash"].as_str().map(str::to_string),
                },
                lo,
                hi,
            )
            .await?;
        let mut moves = Vec::new();
        let mut fees = Vec::new();
        let mut unaddressed = Vec::new();
        let mut seen = HashSet::new();
        for r in &txs {
            let hash = r["hash"]
                .as_str()
                .ok_or_else(|| bad(name, "a transaction row without its hash"))?;
            let block = r["block"]
                .as_u64()
                .ok_or_else(|| bad(name, format!("{hash}: no block")))?;
            if !in_span(block) || !seen.insert(hash) {
                continue;
            }
            let owner = r["ownerAddress"]
                .as_str()
                .ok_or_else(|| bad(name, format!("{hash}: no sender")))?;
            // The fee is the sender's, paid whether or not the transaction succeeded.
            if owner == address {
                let fee = match u128_of(&r["cost"]["fee"]) {
                    Some(fee) => fee,
                    // Older rows (mid-2021 and before) carry the parts of the fee but not
                    // their total, which also holds fees no part names (a new account's):
                    // the node's total, which must hold at least the parts Tronscan names.
                    None => {
                        let total = node_fee(self.transport.as_ref(), name, node, hash).await?;
                        let parts: u128 = ["net_fee", "energy_fee", "multi_sign_fee", "memoFee"]
                            .iter()
                            .filter_map(|k| u128_of(&r["cost"][*k]))
                            .sum();
                        if total < parts {
                            return Err(bad(
                                name,
                                format!(
                                    "{hash}: a fee of {total} by the node, of {parts} by its parts here"
                                ),
                            ));
                        }
                        total
                    }
                };
                if fee > 0 {
                    fees.push(ListedFee {
                        tx_hash: hash.to_string(),
                        block,
                        amount: fee,
                    });
                }
            }
            let vm = matches!(r["contractType"].as_u64(), Some(30 | 31));
            if !executed(name, hash, r["contractRet"].as_str(), vm)? {
                continue;
            }
            let data = &r["contractData"];
            let top = match r["contractType"].as_u64() {
                // TransferContract.
                Some(1) => Some((
                    data["to_address"].as_str().or(r["toAddress"].as_str()),
                    u128_of(&data["amount"])
                        .ok_or_else(|| bad(name, format!("{hash}: no amount")))?,
                )),
                // TriggerSmartContract: TRX sent with the call.
                Some(31) => Some((
                    data["contract_address"].as_str(),
                    u128_of(&data["call_value"]).unwrap_or(0),
                )),
                // CreateSmartContract: TRX sent to the new contract.
                Some(30) => Some((
                    r["toAddress"]
                        .as_str()
                        .filter(|a| !a.is_empty())
                        .or(data["contract_address"].as_str()),
                    u128_of(&data["new_contract"]["call_value"])
                        .or_else(|| u128_of(&data["call_value"]))
                        .unwrap_or(0),
                )),
                // ParticipateAssetIssueContract: TRX paid for a TRC-10 token at its sale, to
                // its issuer (ADR-0039); the row's own `amount` is the tokens bought.
                Some(9) => Some((
                    data["to_address"].as_str().or(r["toAddress"].as_str()),
                    u128_of(&data["amount"])
                        .ok_or_else(|| bad(name, format!("{hash}: no amount")))?,
                )),
                // TRX through a Bancor exchange (ADR-0039): no address on the other side.
                Some(k) if owner == address && EXCHANGE_TYPES.iter().any(|(_, x)| *x == k) => {
                    let leg = match scan_exchange_leg(r) {
                        // TRX named in the row itself (`"_"`); otherwise the node says.
                        Some(legs)
                            if legs.iter().all(|l| l.owner == address) && !legs.is_empty() =>
                        {
                            legs.into_iter().next()
                        }
                        _ => node_exchange_leg(self.transport.as_ref(), name, node, hash).await?,
                    };
                    if let Some(l) = leg {
                        unaddressed.push((hash.to_string(), block, l));
                    }
                    None
                }
                // TRC-10, staking, votes, account changes: no TRX transfer.
                _ => None,
            };
            if let Some((to, amount)) = top.filter(|(_, a)| *a > 0) {
                let to =
                    to.ok_or_else(|| bad(name, format!("{hash}: TRX sent, receiver not named")))?;
                if owner == address || to == address {
                    moves.push(Listed {
                        tx_hash: hash.to_string(),
                        block,
                        m: Move {
                            kind: TransferKind::Native,
                            from: owner.to_string(),
                            to: to.to_string(),
                            token: None,
                            amount,
                        },
                    });
                }
            }
        }
        let internal = self
            .list(
                &ScanList {
                    query: format!("/api/internal-transaction?address={address}"),
                    rows: "data",
                    time: "timestamp",
                    key: |r| r["internal_hash"].as_str().map(str::to_string),
                },
                lo,
                hi,
            )
            .await?;
        let mut seen = HashSet::new();
        for r in &internal {
            let hash = r["hash"]
                .as_str()
                .ok_or_else(|| bad(name, "an internal transfer row without its hash"))?;
            let block = r["block"]
                .as_u64()
                .ok_or_else(|| bad(name, format!("{hash}: no block")))?;
            let id = r["internal_hash"].as_str().unwrap_or_default();
            if !in_span(block) || !seen.insert(id) {
                continue;
            }
            // Rejected (its transaction failed or reverted it): no TRX moved.
            if r["rejected"].as_bool() != Some(false) || r["result"].as_str() != Some("SUCCESS") {
                continue;
            }
            let (Some(from), Some(to)) = (r["from"].as_str(), r["to"].as_str()) else {
                return Err(bad(
                    name,
                    format!("{hash}: an internal transfer without its ends"),
                ));
            };
            if from != address && to != address {
                continue;
            }
            // TRX only ("_"), as in the trace's history; TRC-10 values are skipped.
            let values: Vec<(Option<&str>, Option<u128>)> = match r["valueInfoList"].as_array() {
                Some(list) => list
                    .iter()
                    .map(|e| {
                        (
                            e["tokenInfo"]["tokenId"]
                                .as_str()
                                .or(e["token_id"].as_str()),
                            u128_of(&e["callValue"]).or_else(|| u128_of(&e["call_value"])),
                        )
                    })
                    .collect(),
                None => vec![(r["token_id"].as_str(), u128_of(&r["call_value"]))],
            };
            for (token, amount) in values {
                if token == Some("_")
                    && let Some(a) = amount.filter(|a| *a > 0)
                {
                    moves.push(Listed {
                        tx_hash: hash.to_string(),
                        block,
                        m: Move {
                            kind: TransferKind::Internal,
                            from: from.to_string(),
                            to: to.to_string(),
                            token: None,
                            amount: a,
                        },
                    });
                }
            }
        }
        Ok(HistoryFacts {
            unaddressed,
            moves,
            fees,
            sees: Sees {
                native: true,
                internal: true,
                token: false,
            },
            sees_fees: true,
        })
    }

    /// TRC-20 transfers of one token (`/api/token_trc20/transfers`).
    async fn token_history(
        &self,
        address: &str,
        token: &str,
        node: &str,
        span: Span,
    ) -> Result<HistoryFacts> {
        let (lo, hi) = self.window(node, span).await?;
        let name = self.name.as_str();
        let rows = self
            .list(
                &ScanList {
                    query: format!(
                        "/api/token_trc20/transfers?relatedAddress={address}&contract_address={token}"
                    ),
                    rows: "token_transfers",
                    time: "block_ts",
                    key: |r| {
                        Some(format!(
                            "{}|{}|{}|{}",
                            r["transaction_id"].as_str()?,
                            r["from_address"].as_str()?,
                            r["to_address"].as_str()?,
                            r["quant"].as_str()?
                        ))
                    },
                },
                lo,
                hi,
            )
            .await?;
        let mut moves = Vec::new();
        for r in &rows {
            let hash = r["transaction_id"]
                .as_str()
                .ok_or_else(|| bad(name, "a transfer row without its transaction"))?;
            let block = r["block"]
                .as_u64()
                .ok_or_else(|| bad(name, format!("{hash}: no block")))?;
            if !(span.from_block..=span.to_block).contains(&block) {
                continue;
            }
            if r["event_type"].as_str().is_some_and(|e| e != "Transfer")
                || r["contractRet"].as_str() != Some("SUCCESS")
                || r["finalResult"].as_str().is_some_and(|f| f != "SUCCESS")
                || r["revert"].as_bool() == Some(true)
            {
                continue;
            }
            if r["contract_address"].as_str() != Some(token) {
                return Err(bad(
                    name,
                    format!("{hash}: a transfer of another token listed"),
                ));
            }
            let (Some(from), Some(to)) = (r["from_address"].as_str(), r["to_address"].as_str())
            else {
                return Err(bad(name, format!("{hash}: a transfer without its ends")));
            };
            let amount = u128_of(&r["quant"])
                .ok_or_else(|| bad(name, format!("{hash}: amount not readable")))?;
            if from == address || to == address {
                moves.push(Listed {
                    tx_hash: hash.to_string(),
                    block,
                    m: Move {
                        kind: TransferKind::Token,
                        from: from.to_string(),
                        to: to.to_string(),
                        token: Some(token.to_string()),
                        amount,
                    },
                });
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
        let success = executed(
            &self.name,
            hash,
            t["contractRet"].as_str(),
            matches!(t["contractType"].as_u64(), Some(30 | 31)),
        )?;
        let from = t["ownerAddress"].as_str().map(str::to_string);
        let mut moves = Vec::new();
        if success {
            let data = &t["contractData"];
            let native = match t["contractType"].as_u64() {
                Some(1) => t["toAddress"].as_str().zip(u128_of(&data["amount"])),
                // TRX paid for a TRC-10 token at its sale, to its issuer (ADR-0039); the row's
                // own `amount` is the tokens bought.
                Some(9) => data["to_address"]
                    .as_str()
                    .or(t["toAddress"].as_str())
                    .zip(u128_of(&data["amount"])),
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
                });
            }
        }
        let unaddressed = if success {
            scan_exchange_leg(&t)
        } else {
            Some(Vec::new())
        };
        let c = &t["cost"];
        let fee = ["fee", "net_fee", "energy_fee", "multi_sign_fee", "memoFee"]
            .iter()
            .map(|k| u128_of(&c[k]).unwrap_or(0))
            .sum();
        Ok(Some(TxFacts {
            unaddressed,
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
            deposits: None,
            delivered: Vec::new(),
        }))
    }

    async fn is_contract(&self, _address: &str) -> Result<bool> {
        Err(ProviderError::Unsupported(format!(
            "{}: contract check",
            self.name
        )))
    }

    async fn history(
        &self,
        address: &str,
        token: Option<&str>,
        span: Span,
    ) -> Result<HistoryFacts> {
        let Some(node) = self.node.as_deref() else {
            return Err(ProviderError::Unsupported(format!(
                "{}: address histories",
                self.name
            )));
        };
        check_address(address)?;
        if span.to_block < span.from_block {
            return Ok(HistoryFacts {
                unaddressed: Vec::new(),
                moves: Vec::new(),
                fees: Vec::new(),
                sees: Sees {
                    native: token.is_none(),
                    internal: token.is_none(),
                    token: token.is_some(),
                },
                sees_fees: token.is_none(),
            });
        }
        match token {
            None => self.native_history(address, node, span).await,
            Some(t) => {
                self.token_history(address, check_address(t)?, node, span)
                    .await
            }
        }
    }
}

#[cfg(test)]
mod results {
    use super::executed;

    #[test]
    fn a_result_is_read_by_who_ran_the_contract() {
        // A system contract in a block executed, recorded or not; a contract call can fail.
        for r in [Some("SUCCESS"), None, Some("DEFAULT")] {
            assert!(executed("s", "h", r, false).unwrap());
        }
        assert!(executed("s", "h", Some("SUCCESS"), true).unwrap());
        assert!(!executed("s", "h", Some("REVERT"), true).unwrap());
        assert!(!executed("s", "h", Some("OUT_OF_ENERGY"), true).unwrap());
        // Never a guess: a contract call without a result, a system contract "failed".
        assert!(executed("s", "h", None, true).is_err());
        assert!(executed("s", "h", Some("DEFAULT"), true).is_err());
        assert!(executed("s", "h", Some("REVERT"), false).is_err());
    }
}

#[cfg(test)]
mod tests {
    //! Tronscan's paging on a scripted list: windows are read whole at any page size, and a
    //! list that cannot be read whole is an error, never a short list.

    use std::sync::Mutex;

    use super::*;

    /// A list of (time, id) rows served the way Tronscan serves its lists: newest first, by
    /// time window and offset, no further than its reach. With `unstable`, rows of one time
    /// come in a different order on every other request.
    struct Scripted {
        rows: Vec<(u64, String)>,
        unstable: bool,
        requests: Mutex<u64>,
    }

    impl Scripted {
        fn new(times: &[(u64, usize)], unstable: bool) -> Arc<Self> {
            let mut rows = Vec::new();
            for (t, n) in times {
                for i in 0..*n {
                    rows.push((*t, format!("{t}-{i:05}")));
                }
            }
            rows.sort_by_key(|r| std::cmp::Reverse(r.0));
            Arc::new(Scripted {
                rows,
                unstable,
                requests: Mutex::new(0),
            })
        }

        fn expected(&self, lo: u64, hi: u64) -> Vec<String> {
            let mut v: Vec<String> = self
                .rows
                .iter()
                .filter(|(x, _)| (lo..=hi).contains(x))
                .map(|(_, id)| id.clone())
                .collect();
            v.sort();
            v
        }
    }

    #[async_trait]
    impl Transport for Scripted {
        async fn get_text(&self, _: &str, url: &str) -> Result<String> {
            let q = |k: &str| -> usize {
                url.split(['?', '&'])
                    .find_map(|p| p.strip_prefix(&format!("{k}=")))
                    .unwrap()
                    .parse()
                    .unwrap()
            };
            let (lo, hi) = (q("start_timestamp") as u64, q("end_timestamp") as u64);
            let (limit, start) = (q("limit"), q("start"));
            let mut n = self.requests.lock().unwrap();
            *n += 1;
            let mut rows: Vec<&(u64, String)> = self
                .rows
                .iter()
                .filter(|(t, _)| (lo..=hi).contains(t))
                .collect();
            if self.unstable && n.is_multiple_of(2) {
                // Same times, ties reversed.
                rows.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.cmp(&a.1)));
            }
            let end = (start + limit).min(rows.len()).min(TRONSCAN_REACH);
            let page: Vec<Value> = rows
                .get(start.min(end)..end)
                .unwrap_or_default()
                .iter()
                .map(|(t, id)| serde_json::json!({ "t": t, "id": id }))
                .collect();
            Ok(serde_json::json!({ "data": page }).to_string())
        }
    }

    fn scan(t: Arc<Scripted>, page: usize) -> Tronscan {
        let mut s = Tronscan::new("scripted", "https://scan.example", t);
        s.page = page;
        s
    }

    fn list() -> ScanList {
        ScanList {
            query: "/api/x?address=A".into(),
            rows: "data",
            time: "t",
            key: |r| r["id"].as_str().map(str::to_string),
        }
    }

    fn ids(rows: &[Value]) -> Vec<String> {
        let mut v: Vec<String> = rows
            .iter()
            .map(|r| r["id"].as_str().unwrap().into())
            .collect();
        v.sort();
        v
    }

    #[tokio::test]
    async fn a_window_is_read_whole_at_any_page_size() {
        // Blocks with one row, a few, and more than a page; some outside the window.
        let times = [
            (400, 2),
            (300, 1),
            (297, 7),
            (294, 3),
            (291, 1),
            (288, 12),
            (100, 4),
            (40, 3),
        ];
        for page in 1..=9 {
            for unstable in [false, true] {
                let t = Scripted::new(&times, unstable);
                match scan(t.clone(), page).list(&list(), 100, 300).await {
                    Ok(rows) => assert_eq!(ids(&rows), t.expected(100, 300), "page {page}"),
                    // Ties reordered between requests within one block: refused, not short.
                    Err(e) => {
                        assert!(unstable, "page {page}: {e}");
                        assert!(e.to_string().contains("repeat"), "{e}");
                    }
                }
            }
        }
    }

    #[tokio::test]
    async fn ties_reordered_between_requests_are_harmless_across_blocks() {
        // No block holds more rows than a page: each request starts again at a block
        // boundary, so the order of ties never matters.
        let times = [(310, 3), (307, 2), (304, 3), (301, 1), (298, 3), (295, 2)];
        let t = Scripted::new(&times, true);
        let rows = scan(t.clone(), 4).list(&list(), 0, 1000).await.unwrap();
        assert_eq!(ids(&rows), t.expected(0, 1000));
    }

    #[tokio::test]
    async fn a_block_beyond_its_reach_is_an_error() {
        let t = Scripted::new(&[(500, TRONSCAN_REACH + 1), (497, 3)], false);
        let e = scan(t, TRONSCAN_PAGE)
            .list(&list(), 0, 1000)
            .await
            .unwrap_err();
        assert!(e.to_string().contains("more rows in the block"), "{e}");
    }

    /// A source whose answer is always the same.
    struct Fixed(&'static str);

    #[async_trait]
    impl Transport for Fixed {
        async fn get_text(&self, _: &str, _: &str) -> Result<String> {
            Ok(self.0.to_string())
        }
    }

    #[tokio::test]
    async fn rows_out_of_order_or_outside_the_window_are_errors() {
        for (body, says) in [
            (
                r#"{"data":[{"t":10,"id":"a"},{"t":12,"id":"b"}]}"#,
                "newest first",
            ),
            (
                r#"{"data":[{"t":10,"id":"a"},{"t":2,"id":"b"}]}"#,
                "outside",
            ),
            (
                r#"{"data":[{"t":10,"id":"a"},{"id":"b"}]}"#,
                "without its time",
            ),
            (r#"{"message":"slow down"}"#, "no data"),
        ] {
            let s = Tronscan::new("fixed", "https://scan.example", Arc::new(Fixed(body)));
            let e = s.list(&list(), 5, 20).await.unwrap_err();
            assert!(e.to_string().contains(says), "{body}: {e}");
        }
    }

    #[tokio::test]
    async fn without_a_node_tronscan_lists_nothing_and_a_node_without_lists_counts_nothing() {
        let span = Span {
            from_block: 0,
            to_block: 10,
            from_time: Some(0),
            to_time: Some(30),
        };
        let s = Tronscan::new("fixed", "https://scan.example", Arc::new(Fixed("{}")));
        let a = "TBqMnLpeUFNMtHvxRXfWnmejTUHGVjtQia";
        assert!(matches!(
            s.history(a, None, span).await,
            Err(ProviderError::Unsupported(_))
        ));
        let n = TronNode::new("fixed", "https://node.example", Arc::new(Fixed("{}")));
        assert!(matches!(
            n.activity_at_least(a, Activity::Transactions, 1, 10).await,
            Err(ProviderError::Unsupported(_))
        ));
    }
}
