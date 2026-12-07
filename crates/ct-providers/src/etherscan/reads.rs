//! Everything but histories, from Etherscan (ADR-0018): transactions from the node through the
//! `proxy` module plus `txlistinternal&txhash=`, address facts from `eth_getCode`, `balance`,
//! `getsourcecode` and the lists, token balances from `tokenbalance`, recent activity from the
//! lists read newest first.

use std::collections::BTreeMap;

use ct_core::{
    AccountSummary, AccountTx, Address, Amount, Asset, BlockRef, Chain, HistoryPage, TokenBalance,
    Transfer, TransferKind,
};
use serde_json::Value;

use super::weth::{is_weth, weth_asset, wrap_move};
use super::{
    CURSOR_TAG, END_BLOCK, Etherscan, LIST_ROWS, MIN_TX_GAS, NOT_TRANSFERS, block_of, sort,
    token_asset,
};
use crate::account::normalize_tx_hash;
use crate::error::{ProviderError, Result};
use crate::window::{self, Dir, Reach};

/// ERC-20 `Transfer(address,address,uint256)`.
pub(crate) const TRANSFER_TOPIC: &str =
    "0xddf252ad1be2c89b69c2b068fc378daa952ba7f163c4a11628f55a4df523b3ef";
/// The code of an EIP-7702 delegation starts with this: an ordinary account (it has a private
/// key) that runs a contract's code, followed like any account.
const DELEGATION_PREFIX: &str = "0xef0100";
/// Busy-wallet bands (`ct_heuristics::account`): counts are exact below the first, "at least"
/// above it, so a list is never read whole to count it.
const COUNT_MEDIUM: u64 = 1_000;
const COUNT_HIGH: u64 = 10_000;
/// Token balances are listed for the tokens an address moved: at most this many token
/// transfers are read to find them, and at most [`MAX_BALANCE_TOKENS`] tokens are asked for
/// (one call each).
pub const MAX_TOKEN_ROWS: usize = 5_000;
pub const MAX_BALANCE_TOKENS: usize = 50;
/// ERC-20 `decimals()` and `symbol()`, for a token Etherscan's lists do not show.
const DECIMALS_CALL: &str = "0x313ce567";
const SYMBOL_CALL: &str = "0x95d89b41";

pub(super) fn hex_u64(v: &Value) -> Option<u64> {
    let s = v.as_str()?.strip_prefix("0x")?;
    u64::from_str_radix(s, 16).ok()
}

pub(super) fn hex_u128(v: &Value) -> Option<u128> {
    let s = v.as_str()?.strip_prefix("0x")?;
    let s = s.trim_start_matches('0');
    if s.is_empty() {
        return Some(0);
    }
    if s.len() > 32 {
        return None;
    }
    u128::from_str_radix(s, 16).ok()
}

/// The address in the last 20 bytes of a 32-byte topic word.
pub(super) fn word_address(word: &str) -> Option<Address> {
    let w = word.strip_prefix("0x")?;
    if w.len() != 64 || !w[..24].bytes().all(|b| b == b'0') {
        return None;
    }
    Address::parse(Chain::Ethereum, &format!("0x{}", &w[24..])).ok()
}

fn hex_bytes(s: &str) -> Option<Vec<u8>> {
    if !s.len().is_multiple_of(2) {
        return None;
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok())
        .collect()
}

/// A string returned by an `eth_call`: ABI `string`, or `bytes32` (older tokens such as MKR).
fn abi_string(hex: &str) -> Option<String> {
    let b = hex_bytes(hex.strip_prefix("0x")?)?;
    let text = if b.len() >= 64 {
        let off = usize::try_from(u64::from_be_bytes(b[24..32].try_into().ok()?)).ok()?;
        let len_at = off.checked_add(32)?;
        let len = usize::try_from(u64::from_be_bytes(
            b.get(len_at - 8..len_at)?.try_into().ok()?,
        ))
        .ok()?;
        b.get(len_at..len_at.checked_add(len)?)?.to_vec()
    } else if b.len() == 32 {
        b.into_iter().take_while(|c| *c != 0).collect()
    } else {
        return None;
    };
    let s = String::from_utf8(text).ok()?;
    let s = s.trim();
    (!s.is_empty() && s.chars().all(|c| !c.is_control())).then(|| s.to_string())
}

impl Etherscan {
    fn need_key(&self) -> Result<()> {
        self.key().map(|_| ()).ok_or_else(|| self.no_key())
    }

    /// A transaction with every movement in it: the node's transaction and receipt (status,
    /// gas used and price, `Transfer` logs, WETH `Deposit` and `Withdrawal` logs as moves from
    /// and to the WETH contract), the block's time, the transaction's internal
    /// transfers (`txlistinternal&txhash=`) and each token's symbol and decimals as
    /// Etherscan's token lists show them (so they equal the history's).
    pub(super) async fn read_tx(&self, hash: &str) -> Result<AccountTx> {
        self.need_key()?;
        let chain = Chain::Ethereum;
        let hash = normalize_tx_hash(chain, hash)?;
        let t = self
            .proxy("eth_getTransactionByHash", &format!("&txhash={hash}"))
            .await?;
        if t.is_null() {
            return Err(ProviderError::NotFound(format!(
                "transaction {hash} on {}",
                self.name
            )));
        }
        if t["hash"].as_str().map(str::to_ascii_lowercase).as_deref() != Some(hash.as_str()) {
            return Err(self.bad(format!("{hash}: the node answered for {}", t["hash"])));
        }
        let from = self
            .address(&t["from"], "sender", &hash)?
            .ok_or_else(|| self.bad(format!("{hash}: no sender")))?;
        let to = self.address(&t["to"], "recipient", &hash)?;
        let method = t["input"]
            .as_str()
            .filter(|i| i.len() >= 10)
            .map(|i| i[..10].to_ascii_lowercase());
        let Some(height) = hex_u64(&t["blockNumber"]) else {
            // Not mined yet: nothing has moved.
            return Ok(AccountTx {
                chain,
                hash,
                block: None,
                tx_index: 0,
                from,
                to,
                success: false,
                fee: 0,
                method,
                transfers: Vec::new(),
            });
        };
        let tx_index = hex_u64(&t["transactionIndex"])
            .and_then(|i| u32::try_from(i).ok())
            .ok_or_else(|| self.bad(format!("{hash}: position {}", t["transactionIndex"])))?;
        let r = self
            .proxy("eth_getTransactionReceipt", &format!("&txhash={hash}"))
            .await?;
        if r.is_null() || hex_u64(&r["blockNumber"]) != Some(height) {
            return Err(self.bad(format!(
                "{hash}: no receipt in block {height}: {}",
                r.to_string().chars().take(200).collect::<String>()
            )));
        }
        let block_hash = r["blockHash"]
            .as_str()
            .filter(|h| h.len() == 66)
            .map(str::to_ascii_lowercase)
            .ok_or_else(|| self.bad(format!("{hash}: block hash {}", r["blockHash"])))?;
        let success = match r["status"].as_str() {
            Some("0x1") => true,
            Some("0x0") => false,
            // Receipts before the Byzantium upgrade (block 4,370,000) carry no status.
            None => self.status_before_byzantium(&hash).await?,
            Some(s) => return Err(self.bad(format!("{hash}: receipt status {s}"))),
        };
        let gas_used = hex_u128(&r["gasUsed"])
            .ok_or_else(|| self.bad(format!("{hash}: gas used {}", r["gasUsed"])))?;
        if gas_used < MIN_TX_GAS {
            return Err(self.bad(format!(
                "transaction {hash} reports gas used {gas_used} (every transaction uses at least \
                 {MIN_TX_GAS}); its fee is unknown"
            )));
        }
        // The price paid: the receipt's (EIP-1559), else the transaction's own.
        let price = hex_u128(&r["effectiveGasPrice"])
            .or_else(|| hex_u128(&t["gasPrice"]))
            .ok_or_else(|| self.bad(format!("{hash}: no gas price")))?;
        // Plus the blob fee of a blob transaction (EIP-4844): all the sender paid.
        let blob = match (hex_u128(&r["blobGasUsed"]), hex_u128(&r["blobGasPrice"])) {
            (Some(u), Some(p)) => u.checked_mul(p),
            _ => Some(0),
        };
        let fee = gas_used
            .checked_mul(price)
            .zip(blob)
            .and_then(|(a, b)| a.checked_add(b))
            .ok_or_else(|| self.bad(format!("{hash}: fee overflows")))?;
        let b = self
            .proxy(
                "eth_getBlockByNumber",
                &format!("&tag=0x{height:x}&boolean=false"),
            )
            .await?;
        if b["hash"].as_str().map(str::to_ascii_lowercase).as_deref() != Some(block_hash.as_str()) {
            return Err(self.bad(format!(
                "{hash}: block {height} is {} for the block list, {block_hash} for the receipt",
                b["hash"]
            )));
        }
        let time = hex_u64(&b["timestamp"])
            .ok_or_else(|| self.bad(format!("block {height}: time {}", b["timestamp"])))?;
        let native = Asset::native(chain);
        let mut transfers = Vec::new();
        let at = |index: u32, from: Address, to: Address, asset: Asset, raw: u128, kind| Transfer {
            tx_hash: hash.clone(),
            index,
            block_height: height,
            tx_index,
            time,
            from,
            to,
            amount: Amount::new(raw, asset.decimals),
            asset,
            kind,
        };
        if success {
            let value = hex_u128(&t["value"])
                .ok_or_else(|| self.bad(format!("{hash}: value {}", t["value"])))?;
            let recipient = match &to {
                Some(a) => Some(a.clone()),
                None => self.address(&r["contractAddress"], "created contract", &hash)?,
            };
            if let (true, Some(recipient)) = (value > 0, recipient) {
                transfers.push(at(
                    0,
                    from.clone(),
                    recipient,
                    native.clone(),
                    value,
                    TransferKind::Native,
                ));
            }
            let ints = self
                .rows(&format!(
                    "module=account&action=txlistinternal&txhash={hash}"
                ))
                .await?;
            for (n, i) in ints.iter().enumerate() {
                if block_of(i) != Some(height) {
                    return Err(self.bad(format!(
                        "txlistinternal for {hash}: block {}, the node says {height}",
                        i["blockNumber"]
                    )));
                }
                // Numbered in the list's order, after the transaction's own transfer (0).
                let index = u32::try_from(n + 1).unwrap_or(u32::MAX);
                let kind = i["type"].as_str().unwrap_or_default().to_ascii_lowercase();
                if i["isError"].as_str() != Some("0") || NOT_TRANSFERS.contains(&kind.as_str()) {
                    continue;
                }
                let value = self.dec(i, "value", &hash)?;
                if value == 0 {
                    continue;
                }
                let sender = self.address(&i["from"], "sender", &hash)?;
                let recipient = match self.address(&i["to"], "recipient", &hash)? {
                    Some(a) => Some(a),
                    None => self.address(&i["contractAddress"], "created contract", &hash)?,
                };
                let (Some(sender), Some(recipient)) = (sender, recipient) else {
                    return Err(self.bad(format!(
                        "txlistinternal for {hash}: sender or recipient missing"
                    )));
                };
                transfers.push(at(
                    index,
                    sender,
                    recipient,
                    native.clone(),
                    value,
                    TransferKind::Internal,
                ));
            }
            let logs = r["logs"]
                .as_array()
                .ok_or_else(|| self.bad(format!("{hash}: receipt without logs")))?;
            let mut skipped = 0usize;
            for l in logs {
                let topics: Vec<&str> = l["topics"]
                    .as_array()
                    .map(|t| t.iter().filter_map(Value::as_str).collect())
                    .unwrap_or_default();
                // WETH wrapping and unwrapping: moves from and to the WETH contract.
                if let Some((sender, recipient, raw)) = wrap_move(l) {
                    if raw > 0 {
                        let index = hex_u64(&l["logIndex"])
                            .and_then(|i| u32::try_from(i).ok())
                            .ok_or_else(|| {
                                self.bad(format!("{hash}: log index {}", l["logIndex"]))
                            })?;
                        transfers.push(at(
                            index,
                            sender,
                            recipient,
                            weth_asset(),
                            raw,
                            TransferKind::Token,
                        ));
                    }
                    continue;
                }
                // ERC-20 only: ERC-721 transfers index the token id too (four topics).
                if topics.len() != 3
                    || !topics[0].eq_ignore_ascii_case(TRANSFER_TOPIC)
                    || l["removed"].as_bool() == Some(true)
                {
                    continue;
                }
                let data = l["data"].as_str().unwrap_or_default();
                let (Some(sender), Some(recipient), Some(contract)) = (
                    word_address(topics[1]),
                    word_address(topics[2]),
                    self.address(&l["address"], "token", &hash)?,
                ) else {
                    skipped += 1;
                    continue;
                };
                let Some(raw) = (data.len() == 66)
                    .then(|| hex_u128(&Value::String(data.to_string())))
                    .flatten()
                else {
                    skipped += 1;
                    continue;
                };
                if raw == 0 {
                    // Moves nothing (zero-value transfers are a common address-poisoning trick).
                    continue;
                }
                let index = hex_u64(&l["logIndex"])
                    .and_then(|i| u32::try_from(i).ok())
                    .ok_or_else(|| self.bad(format!("{hash}: log index {}", l["logIndex"])))?;
                // WETH as Etherscan's token lists name it, as its history does.
                let asset = if is_weth(&contract) {
                    Some(weth_asset())
                } else {
                    self.token_meta(&contract, &sender, &recipient, height, &hash)
                        .await?
                };
                let Some(asset) = asset else {
                    skipped += 1;
                    continue;
                };
                transfers.push(at(
                    index,
                    sender,
                    recipient,
                    asset,
                    raw,
                    TransferKind::Token,
                ));
            }
            if skipped > 0 {
                tracing::warn!(
                    tx = %hash,
                    skipped,
                    "token transfers without decimals or with amounts beyond 128 bits (likely spam) skipped"
                );
            }
        }
        let rank = |k: TransferKind| match k {
            TransferKind::Native => 0u8,
            TransferKind::Internal => 1,
            TransferKind::Token => 2,
        };
        transfers.sort_by_key(|t| (rank(t.kind), t.index));
        Ok(AccountTx {
            chain,
            hash,
            block: Some(BlockRef {
                height,
                hash: block_hash,
                time,
            }),
            tx_index,
            from,
            to,
            success,
            fee,
            method,
            transfers,
        })
    }

    /// Success of a transaction mined before Byzantium (its receipt has no status), from
    /// Etherscan's execution status. Asked only once the node has the transaction: Etherscan
    /// answers "no error" for any hash, even one that does not exist.
    async fn status_before_byzantium(&self, hash: &str) -> Result<bool> {
        let v = self
            .get(&format!(
                "module=transaction&action=getstatus&txhash={hash}"
            ))
            .await?;
        match (v["status"].as_str(), v["result"]["isError"].as_str()) {
            (Some("1"), Some("0")) => Ok(true),
            (Some("1"), Some("1")) => Ok(false),
            _ => Err(self.bad(format!("getstatus for {hash}: {v}"))),
        }
    }

    /// A token's symbol and decimals as Etherscan's token list shows them for this transfer
    /// (so a transaction's token equals the one in the history), else from the contract
    /// (`decimals()`, `symbol()`); `None` when it has no decimals (not a usable ERC-20).
    async fn token_meta(
        &self,
        contract: &Address,
        sender: &Address,
        recipient: &Address,
        block: u64,
        hash: &str,
    ) -> Result<Option<Asset>> {
        if let Some(a) = self
            .tokens
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(contract)
        {
            return Ok(Some(a.clone()));
        }
        // The zero address mints and burns: list the other side.
        let party = if sender
            .as_str()
            .trim_start_matches("0x")
            .bytes()
            .all(|b| b == b'0')
        {
            recipient
        } else {
            sender
        };
        let rows = self
            .rows(&format!(
                "module=account&action=tokentx&contractaddress={contract}&address={party}&startblock={block}&endblock={block}&page=1&offset=100&sort=asc"
            ))
            .await?;
        let listed = rows.iter().find(|r| {
            r["hash"]
                .as_str()
                .is_some_and(|h| h.eq_ignore_ascii_case(hash))
        });
        let asset = match listed {
            Some(r) => token_asset(
                contract,
                r["tokenSymbol"].as_str().unwrap_or_default(),
                r["tokenDecimal"].as_str().unwrap_or_default(),
            ),
            None => {
                tracing::warn!(tx = %hash, token = %contract, "token transfer not in Etherscan's list; decimals read from the contract");
                self.token_from_contract(contract).await?
            }
        };
        if let Some(a) = &asset {
            self.tokens
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(contract.clone(), a.clone());
        }
        Ok(asset)
    }

    async fn eth_call(&self, to: &Address, data: &str) -> Result<Option<String>> {
        match self
            .proxy("eth_call", &format!("&to={to}&data={data}&tag=latest"))
            .await
        {
            Ok(v) => Ok(v.as_str().map(str::to_string)),
            // A call that reverts (no such function) is answered with an error.
            Err(ProviderError::BadResponse { .. }) => Ok(None),
            Err(e) => Err(e),
        }
    }

    async fn token_from_contract(&self, contract: &Address) -> Result<Option<Asset>> {
        let decimals = self
            .eth_call(contract, DECIMALS_CALL)
            .await?
            .and_then(|d| hex_u128(&Value::String(d)))
            .and_then(|d| u8::try_from(d).ok());
        let Some(decimals) = decimals else {
            return Ok(None);
        };
        let symbol = self
            .eth_call(contract, SYMBOL_CALL)
            .await?
            .and_then(|s| abi_string(&s))
            .unwrap_or_default();
        Ok(token_asset(contract, &symbol, &decimals.to_string()))
    }

    /// Facts about an address: contract code (`eth_getCode`), ether balance, the verified
    /// contract name, and activity counted from the lists (exact below 1,000; "at least 1,000"
    /// or "at least 10,000" above, the busy-wallet bands).
    pub(super) async fn read_account(&self, address: &Address) -> Result<AccountSummary> {
        self.need_key()?;
        let code = self
            .proxy("eth_getCode", &format!("&address={address}&tag=latest"))
            .await?;
        let code = code
            .as_str()
            .ok_or_else(|| self.bad(format!("eth_getCode for {address}: {code}")))?
            .to_ascii_lowercase();
        let is_contract = code != "0x" && !code.starts_with(DELEGATION_PREFIX);
        let v = self
            .get(&format!(
                "module=account&action=balance&address={address}&tag=latest"
            ))
            .await?;
        let balance = self.dec(&v, "result", address.as_str())?;
        let contract_name = if is_contract {
            self.contract_name(address).await?
        } else {
            None
        };
        let (tx_count, tx_first, tx_last) = self.count("txlist", address).await?;
        let (token_count, tok_first, tok_last) = self.count("tokentx", address).await?;
        let last_seen = tx_last.max(tok_last);
        // Known only when both lists were read whole (an empty list has no first row).
        let first_seen = match (
            tx_count < COUNT_MEDIUM,
            token_count < COUNT_MEDIUM,
            tx_first,
            tok_first,
        ) {
            (true, true, Some(a), Some(b)) => Some(a.min(b)),
            (true, true, a, b) => a.or(b),
            _ => None,
        };
        Ok(AccountSummary {
            address: address.clone(),
            is_contract,
            contract_name,
            tx_count,
            token_transfer_count: token_count,
            balance,
            first_seen,
            last_seen,
        })
    }

    async fn contract_name(&self, address: &Address) -> Result<Option<String>> {
        let v = self
            .get(&format!(
                "module=contract&action=getsourcecode&address={address}"
            ))
            .await?;
        let r = &v["result"][0];
        let verified = r["SourceCode"]
            .as_str()
            .is_some_and(|s| !s.trim().is_empty());
        Ok(r["ContractName"]
            .as_str()
            .map(str::trim)
            .filter(|n| verified && !n.is_empty())
            .map(str::to_string))
    }

    /// Rows of one list of `address`, counted: exact below [`COUNT_MEDIUM`], else the
    /// band's floor; with the times of its oldest (when read whole) and newest rows.
    async fn count(
        &self,
        action: &str,
        address: &Address,
    ) -> Result<(u64, Option<u64>, Option<u64>)> {
        let q = format!(
            "module=account&action={action}&address={address}&startblock=0&endblock={END_BLOCK}"
        );
        let rows = self
            .rows(&format!("{q}&page=1&offset={LIST_ROWS}&sort=desc"))
            .await?;
        let time = |r: &Value| r["timeStamp"].as_str().and_then(|s| s.parse::<u64>().ok());
        let last = rows.first().and_then(time);
        // Rows `n` (1-based) alone, oldest first: whether the list holds that many.
        let holds = |n: u64| {
            let q = &q;
            async move {
                Ok::<bool, ProviderError>(
                    !self
                        .rows(&format!("{q}&page={n}&offset=1&sort=asc"))
                        .await?
                        .is_empty(),
                )
            }
        };
        // At least 1,000 rows: the band, from the 10,000th row alone (Etherscan pages only
        // within its first 10,000 rows).
        let busy = || async {
            Ok::<u64, ProviderError>(if holds(COUNT_HIGH).await? {
                COUNT_HIGH
            } else {
                COUNT_MEDIUM
            })
        };
        match rows.len() {
            0 => Ok((0, None, None)),
            n if n < LIST_ROWS => {
                let after = self
                    .rows(&format!("{q}&page={}&offset=1&sort=desc", n + 1))
                    .await?;
                if !after.is_empty() {
                    // A short answer that is not the end: Etherscan answered 999 rows (34 of
                    // them repeated) for the WETH contract's busy token list (2026-12-07).
                    // Whether it holds the band's first row decides, never the short answer.
                    if holds(COUNT_MEDIUM).await? {
                        return Ok((busy().await?, None, last));
                    }
                    return Err(self.bad(format!(
                        "{action} for {address}: {n} rows listed, but there are more"
                    )));
                }
                Ok((n as u64, rows.last().and_then(time), last))
            }
            LIST_ROWS => Ok((busy().await?, None, last)),
            n => Err(self.bad(format!(
                "{action} for {address}: {n} rows, asked for {LIST_ROWS}"
            ))),
        }
    }

    /// Current balances of the tokens the address moved (Etherscan's all-tokens list is
    /// paid): its token transfers are read (at most [`MAX_TOKEN_ROWS`]), then each token's
    /// balance (`tokenbalance`), most recently moved first.
    pub(super) async fn read_token_balances(&self, address: &Address) -> Result<Vec<TokenBalance>> {
        self.need_key()?;
        let mut last_moved: BTreeMap<Address, (u64, Asset)> = BTreeMap::new();
        let mut from = None;
        let mut read = 0usize;
        loop {
            let (rows, reach) = self
                .list_window("tokentx", "", address, Dir::Asc, from, None)
                .await?;
            read += rows.len();
            for r in &rows {
                let Some(contract) = self.address(&r["contractAddress"], "token", "tokentx")?
                else {
                    continue;
                };
                let Some(asset) = token_asset(
                    &contract,
                    r["tokenSymbol"].as_str().unwrap_or_default(),
                    r["tokenDecimal"].as_str().unwrap_or_default(),
                ) else {
                    continue;
                };
                let b = block_of(r).unwrap_or(0);
                last_moved.insert(contract, (b, asset));
            }
            match reach {
                Reach::End => break,
                Reach::Through(Some(b)) if read < MAX_TOKEN_ROWS => from = Some(b + 1),
                _ => {
                    return Err(ProviderError::Unavailable {
                        source_name: self.name.clone(),
                        detail: format!(
                            "{address} has more than {MAX_TOKEN_ROWS} token transfers: its token balances are not listed"
                        ),
                    });
                }
            }
        }
        if last_moved.len() > MAX_BALANCE_TOKENS {
            return Err(ProviderError::Unavailable {
                source_name: self.name.clone(),
                detail: format!(
                    "{address} moved {} different tokens, more than the {MAX_BALANCE_TOKENS} whose balances are asked for one by one",
                    last_moved.len()
                ),
            });
        }
        let mut tokens: Vec<(u64, Asset)> = last_moved.into_values().collect();
        tokens.sort_by_key(|b| std::cmp::Reverse(b.0));
        let mut out = Vec::new();
        for (_, asset) in tokens {
            let Some(contract) = &asset.contract else {
                continue;
            };
            let v = self
                .get(&format!(
                    "module=account&action=tokenbalance&contractaddress={contract}&address={address}&tag=latest"
                ))
                .await?;
            let amount = self.dec(&v, "result", contract.as_str())?;
            if amount > 0 {
                out.push(TokenBalance { asset, amount });
            }
        }
        Ok(out)
    }

    /// One page of the address's movements of every asset, newest first: the three lists
    /// read newest first from the cursor's block, merged up to the least advanced.
    pub(super) async fn read_recent(
        &self,
        address: &Address,
        cursor: Option<&str>,
    ) -> Result<HistoryPage> {
        self.need_key()?;
        let dir = Dir::Desc;
        let from = window::decode_cursor(&self.name, CURSOR_TAG, dir, cursor)?;
        let (txs, r1) = self
            .list_window("txlist", "", address, dir, from, None)
            .await?;
        let (ints, r2) = self
            .list_window("txlistinternal", "", address, dir, from, None)
            .await?;
        let (toks, r3) = self
            .list_window("tokentx", "", address, dir, from, None)
            .await?;
        let h = window::horizon(dir, [r1, r2, r3]);
        let mut page = self.native_page(address, &txs, &ints, h).await?;
        let tokens: Vec<Value> = toks
            .iter()
            .filter(|r| block_of(r).is_some_and(|b| window::on_page(dir, b, h)))
            .cloned()
            .collect();
        let token_page = self.token_page(address, None, &tokens)?;
        page.transfers.extend(token_page.transfers);
        page.fees.clear();
        sort(&mut page.transfers);
        page.transfers.reverse();
        let most = txs
            .iter()
            .chain(&ints)
            .chain(&toks)
            .filter_map(block_of)
            .filter(|b| window::on_page(dir, *b, h))
            .min();
        page.next =
            window::next_key(dir, from, most, h).map(|k| window::encode_cursor(CURSOR_TAG, dir, k));
        Ok(page)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn abi_strings_and_bytes32_symbols() {
        // "USDT" as an ABI string.
        let s = format!("0x{:064x}{:064x}{:0<64}", 32, 4, "55534454");
        assert_eq!(abi_string(&s).as_deref(), Some("USDT"));
        // "MKR" as bytes32.
        let b = format!("0x{:0<64}", "4d4b52");
        assert_eq!(abi_string(&b).as_deref(), Some("MKR"));
        assert_eq!(abi_string("0x"), None);
    }

    #[test]
    fn topic_words_are_addresses() {
        let w = "0x0000000000000000000000005e903981f9c8fce6c2c48214e3c8056de91c291b";
        assert_eq!(
            word_address(w).unwrap().as_str(),
            "0x5e903981f9c8fce6c2c48214e3c8056de91c291b"
        );
        assert!(word_address("0x01").is_none());
    }
}
