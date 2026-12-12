//! Everything but histories, from Alchemy (ADR-0023): transactions from the node (transaction,
//! receipt, block) plus the block's internal transfers from the Transfers API; address facts
//! from `eth_getCode`, `eth_getBalance`, the nonce and the Transfers API; token balances from
//! `alchemy_getTokenBalances`; recent activity from the Transfers API read newest first.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use ct_core::{
    AccountSummary, AccountTx, Address, Amount, Asset, BlockRef, Chain, HistoryPage, TokenBalance,
    Transfer, TransferKind,
};
use serde_json::{Value, json};

use super::{Alchemy, CURSOR_TAG, Cat, Row, sort};
use crate::account::normalize_tx_hash;
use crate::error::{ProviderError, Result};
use crate::evm::{self, hex_u64, hex_u128};
use crate::window::{self, Dir};

/// Busy-wallet bands (`ct_heuristics::account`): counts are exact below the first, "at least"
/// above it, so a list is never read whole to count it.
const COUNT_MEDIUM: u64 = 1_000;
const COUNT_HIGH: u64 = 10_000;
/// Token balances are listed for at most this many tokens (one metadata call each).
pub const MAX_BALANCE_TOKENS: usize = 100;
/// Rows a page of recent activity asks for from each side (newest first).
const RECENT_ROWS: usize = 100;

impl Alchemy {
    /// A transaction with every movement in it: the node's transaction and receipt (status,
    /// fee, `Transfer` logs, WETH `Deposit` and `Withdrawal` logs as moves from and to the WETH
    /// contract), the block's time, and the transaction's internal transfers (the Transfers
    /// API's for its block, kept for its hash).
    pub(super) async fn read_tx(&self, hash: &str) -> Result<AccountTx> {
        self.need_key()?;
        let chain = self.chain_id();
        let hash = normalize_tx_hash(chain, hash)?;
        let internal_unlisted = !self.net.lists_internal;
        // Bridge deposits are decoded on Ethereum (the canonical bridges' L1 side, ADR-0025),
        // withdrawals to Ethereum on the rollups (ADR-0027).
        let decode_deposits = chain == Chain::Ethereum || Chain::ROLLUPS.contains(&chain);
        let mut both = self
            .batch(&[
                ("eth_getTransactionByHash", json!([hash])),
                ("eth_getTransactionReceipt", json!([hash])),
            ])
            .await?;
        let r = both.pop().unwrap_or_default();
        let t = both.pop().unwrap_or_default();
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
            .parse_address(&t["from"], "sender")?
            .ok_or_else(|| self.bad(format!("{hash}: no sender")))?;
        let to = self.parse_address(&t["to"], "recipient")?;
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
                bridge_deposits: decode_deposits.then(Vec::new),
                internal_unlisted,
            });
        };
        let tx_index = hex_u64(&t["transactionIndex"])
            .and_then(|i| u32::try_from(i).ok())
            .ok_or_else(|| self.bad(format!("{hash}: position {}", t["transactionIndex"])))?;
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
            None => self.listed_as_sent(&hash, &from, height).await?,
            Some(s) => return Err(self.bad(format!("{hash}: receipt status {s}"))),
        };
        let fee = evm::receipt_fee(chain, &r, hex_u128(&t["gasPrice"]))
            .map_err(|e| self.bad(format!("transaction {hash}: {e}")))?;
        let b = self
            .call(
                "eth_getBlockByNumber",
                json!([format!("0x{height:x}"), false]),
            )
            .await?;
        if b["hash"].as_str().map(str::to_ascii_lowercase).as_deref() != Some(block_hash.as_str()) {
            return Err(self.bad(format!(
                "{hash}: block {height} is {} for the block, {block_hash} for the receipt",
                b["hash"]
            )));
        }
        let time = hex_u64(&b["timestamp"])
            .ok_or_else(|| self.bad(format!("block {height}: time {}", b["timestamp"])))?;
        let native = Asset::native(chain);
        let mut transfers = Vec::new();
        let mut bridge_deposits = Vec::new();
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
        // OP Stack deposits credit their sender with the ether they bring, even when their
        // call fails: transfer 0 from the zero address, the transaction's own transfer 1.
        let mut shift = 0;
        if chain.is_op_stack() && t["type"].as_str() == Some(evm::OP_DEPOSIT_TYPE) {
            shift = 1;
            let mint = match &t["mint"] {
                Value::Null => 0,
                v => hex_u128(v).ok_or_else(|| self.bad(format!("{hash}: mint {v}")))?,
            };
            if mint > 0 {
                let zero = Address::parse(chain, super::ZERO_ADDRESS).expect("valid address");
                transfers.push(at(
                    0,
                    zero,
                    from.clone(),
                    native.clone(),
                    mint,
                    TransferKind::Internal,
                ));
            }
        }
        if success {
            let value = hex_u128(&t["value"])
                .ok_or_else(|| self.bad(format!("{hash}: value {}", t["value"])))?;
            let recipient = match &to {
                Some(a) => Some(a.clone()),
                None => self.parse_address(&r["contractAddress"], "created contract")?,
            };
            if let (true, Some(recipient)) = (value > 0, recipient) {
                transfers.push(at(
                    shift,
                    from.clone(),
                    recipient,
                    native.clone(),
                    value,
                    TransferKind::Native,
                ));
            }
            let internal = if internal_unlisted {
                Vec::new()
            } else {
                self.internal_moves(&hash, height, time).await?
            };
            for (index, sender, recipient, raw) in internal {
                transfers.push(at(
                    index + shift,
                    sender,
                    recipient,
                    native.clone(),
                    raw,
                    TransferKind::Internal,
                ));
            }
            let logs = r["logs"]
                .as_array()
                .ok_or_else(|| self.bad(format!("{hash}: receipt without logs")))?;
            // Where internal transfers are not listed, an OP Stack deposit's ether paid out by
            // the L2 standard bridge is known from the bridge's own `ETHBridgeFinalized`,
            // emitted in the call that pays (ADR-0026): numbered after the transaction's own.
            if internal_unlisted && shift == 1 {
                for (k, (recipient, raw)) in super::arrivals::eth_bridge_payouts(logs)
                    .into_iter()
                    .enumerate()
                {
                    let recipient = Address::parse(chain, &recipient)
                        .map_err(|e| self.bad(format!("{hash}: recipient {recipient}: {e}")))?;
                    let bridge = Address::parse(chain, super::arrivals::OP_L2_STANDARD_BRIDGE)
                        .expect("valid address");
                    transfers.push(at(
                        2 + k as u32,
                        bridge,
                        recipient,
                        native.clone(),
                        raw,
                        TransferKind::Internal,
                    ));
                }
            }
            if chain == Chain::Ethereum {
                let read = self
                    .confirm_zk_chains(crate::bridges::bridge_deposits(logs), height)
                    .await?;
                let mut read = self.confirm_synapse(read, height).await?;
                read.extend(self.wormhole_deposits(logs, height).await?);
                read.sort_by_key(|d| d.index);
                bridge_deposits = read;
            } else if decode_deposits {
                bridge_deposits = crate::withdrawals::rollup_withdrawals(chain, logs);
            }
            let mut skipped = 0usize;
            for l in logs {
                let index = || {
                    hex_u64(&l["logIndex"])
                        .and_then(|i| u32::try_from(i).ok())
                        .ok_or_else(|| self.bad(format!("{hash}: log index {}", l["logIndex"])))
                };
                // WETH wrapping and unwrapping: moves from and to the WETH contract.
                if let Some((sender, recipient, raw)) = evm::wrap_move(chain, l) {
                    if raw > 0 {
                        let weth = evm::weth9(chain).expect("a wrap is of the chain's WETH");
                        transfers.push(at(
                            index()?,
                            sender,
                            recipient,
                            evm::weth_asset(&weth),
                            raw,
                            TransferKind::Token,
                        ));
                    }
                    continue;
                }
                match evm::transfer_log(chain, l) {
                    None => {}
                    Some(Err(())) => skipped += 1,
                    // Moves nothing (zero-value transfers are a common address-poisoning trick).
                    Some(Ok((_, _, _, 0))) => {}
                    Some(Ok((contract, sender, recipient, raw))) => {
                        match self.asset_of(&contract).await? {
                            Some(asset) => transfers.push(at(
                                index()?,
                                sender,
                                recipient,
                                asset,
                                raw,
                                TransferKind::Token,
                            )),
                            None => skipped += 1,
                        }
                    }
                }
            }
            if skipped > 0 {
                tracing::warn!(
                    tx = %hash,
                    skipped,
                    "token transfers without decimals or with amounts beyond 128 bits (likely spam) skipped"
                );
            }
        }
        // Ether transfers by number (an OP Stack deposit's mint first), then tokens.
        let rank = |k: TransferKind| match k {
            TransferKind::Native | TransferKind::Internal => 0u8,
            TransferKind::Token => 1,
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
            bridge_deposits: decode_deposits.then_some(bridge_deposits),
            internal_unlisted,
        })
    }

    /// The internal ether transfers of a transaction in block `block` (whose time is `time`):
    /// (index, from, to, amount), numbered from 1 in call order (the transaction's own transfer
    /// is 0). A row with another time is from a block the network replaced (ADR-0029): what the
    /// calls moved in the block that stayed is then not known.
    async fn internal_moves(
        &self,
        hash: &str,
        block: u64,
        time: u64,
    ) -> Result<Vec<(u32, Address, Address, u128)>> {
        let filter = json!({"category": ["internal"], "excludeZeroValue": true});
        let (rows, _) = self
            .list(
                &filter,
                Dir::Asc,
                Some(block),
                Some(block),
                block,
                super::PAGE_ROWS,
            )
            .await?;
        let mut mine: Vec<&Row> = rows.iter().filter(|r| r.hash == hash).collect();
        if let Some(r) = mine.iter().find(|r| r.time != time) {
            return Err(self.unavailable(format!(
                "Alchemy lists an internal transfer of transaction {hash} from a block the network replaced (block {block} at time {}; the block that stayed is at {time}): what its calls moved in the block that stayed is not known",
                r.time
            )));
        }
        mine.sort_by(|a, b| a.path.cmp(&b.path));
        let mut out = Vec::with_capacity(mine.len());
        for (n, r) in mine.into_iter().enumerate() {
            let raw = r.raw.unwrap_or(0);
            if raw == 0 {
                continue;
            }
            let to = r.to.clone().ok_or_else(|| {
                self.bad(format!(
                    "{}: an internal transfer of {raw} wei without recipient",
                    r.uid
                ))
            })?;
            out.push((
                u32::try_from(n + 1).unwrap_or(u32::MAX),
                r.from.clone(),
                to,
                raw,
            ));
        }
        Ok(out)
    }

    /// Success of a transaction mined before Byzantium (its receipt has no status): the
    /// Transfers API lists every transaction that succeeded, zero-value ones too, and never a
    /// failed one (DATA_SOURCES.md, "Trial"). Listed: it succeeded. Not listed: unknown, an
    /// error (never guessed).
    async fn listed_as_sent(&self, hash: &str, from: &Address, block: u64) -> Result<bool> {
        let filter = json!({"category": ["external"], "excludeZeroValue": false,
                            "fromAddress": from.as_str()});
        let (rows, _) = self
            .list(
                &filter,
                Dir::Asc,
                Some(block),
                Some(block),
                block,
                super::PAGE_ROWS,
            )
            .await?;
        if rows.iter().any(|r| r.hash == hash) {
            Ok(true)
        } else {
            Err(self.unavailable(format!(
                "transaction {hash} (block {block}, before Byzantium): its receipt does not say whether it succeeded and Alchemy does not list it; its success is unknown"
            )))
        }
    }

    /// Facts about an address: contract code (and its hash), ether balance, the name in a
    /// contract's verified source (Sourcify), activity counted from the nonce and the Transfers API (exact below 1,000;
    /// "at least 1,000" or "at least 10,000" above, the busy-wallet bands), first and last
    /// activity.
    pub(super) async fn read_account(&self, address: &Address) -> Result<AccountSummary> {
        self.need_key()?;
        let a = address.as_str();
        let code_hash = self.code_hash(address).await?;
        let is_contract = code_hash.is_some();
        let mut v = self
            .batch(&[
                ("eth_getBalance", json!([a, "latest"])),
                ("eth_getTransactionCount", json!([a, "latest"])),
            ])
            .await?;
        let nonce = hex_u64(&v[1]).ok_or_else(|| self.bad(format!("nonce of {a}: {}", v[1])))?;
        let balance =
            hex_u128(&v[0]).ok_or_else(|| self.bad(format!("balance of {a}: {}", v[0])))?;
        v.clear();
        // The name in the contract's verified source (Sourcify, ADR-0024). Sourcify being
        // unreachable leaves it unnamed: a name never decides an amount.
        let (contract_name, contract_name_source) = match (&self.names, is_contract) {
            (Some(names), true) => match names.contract_name(address).await {
                Ok(n) => (n, Some(crate::SOURCIFY_HOST.to_string())),
                Err(e) => {
                    tracing::warn!("contract name of {address}: {e}");
                    (None, None)
                }
            },
            _ => (None, None),
        };
        // A contract's nonce counts the contracts it created, not transactions it sent.
        let sent = if is_contract { 0 } else { nonce };
        let received = self
            .count_rows(
                &[json!({"category": ["external"], "excludeZeroValue": false, "toAddress": a})],
                Some(address),
                COUNT_HIGH.saturating_sub(sent),
                true,
            )
            .await?;
        let (tx_count, tx_count_at_least) = band(sent + received);
        let tokens = self
            .count_rows(
                &[
                    json!({"category": ["erc20"], "excludeZeroValue": false, "fromAddress": a}),
                    json!({"category": ["erc20"], "excludeZeroValue": false, "toAddress": a}),
                ],
                None,
                COUNT_HIGH,
                false,
            )
            .await?;
        let (token_transfer_count, token_transfer_count_at_least) = band(tokens);
        let (first_seen, last_seen) = self.seen(address, is_contract, nonce).await?;
        Ok(AccountSummary {
            address: address.clone(),
            is_contract,
            contract_name,
            contract_name_source,
            code_hash,
            tx_count,
            token_transfer_count,
            tx_count_at_least,
            token_transfer_count_at_least,
            balance,
            first_seen,
            last_seen,
        })
    }

    /// Rows of the queries `filters` counted (each distinct row once; `by_hash`: distinct
    /// transactions, leaving out those `skip_sender` sent), stopping once `limit` is reached.
    async fn count_rows(
        &self,
        filters: &[Value],
        skip_sender: Option<&Address>,
        limit: u64,
        by_hash: bool,
    ) -> Result<u64> {
        let mut seen: BTreeSet<String> = BTreeSet::new();
        for f in filters {
            let mut q = f.clone();
            q["fromBlock"] = json!("0x0");
            q["toBlock"] = json!("latest");
            q["maxCount"] = json!(format!("0x{:x}", super::PAGE_ROWS));
            // Counted, not shown: no block times needed.
            q["withMetadata"] = json!(false);
            loop {
                if seen.len() as u64 >= limit {
                    return Ok(seen.len() as u64);
                }
                let mut v = self
                    .call("alchemy_getAssetTransfers", json!([q.clone()]))
                    .await?;
                let Some(list) = v["transfers"].as_array() else {
                    return Err(self.bad(format!("alchemy_getAssetTransfers: {v}")));
                };
                for r in list {
                    let field = |f: &str| {
                        r[f].as_str().map(str::to_ascii_lowercase).ok_or_else(|| {
                            self.bad(format!("alchemy_getAssetTransfers row ({f}): {r}"))
                        })
                    };
                    if skip_sender.is_some_and(|s| field("from").is_ok_and(|f| f == s.as_str())) {
                        continue;
                    }
                    seen.insert(if by_hash {
                        field("hash")?
                    } else {
                        field("uniqueId")?
                    });
                }
                match v["pageKey"].take().as_str() {
                    Some(k) if !k.is_empty() => q["pageKey"] = json!(k),
                    _ => break,
                }
            }
        }
        Ok(seen.len() as u64)
    }

    /// First and last activity: the oldest and newest rows of every kind, from and to it. For
    /// an account that sends, the nonce must not show transactions it sent before the first
    /// row or after the last (failed ones are in no list): then that end is unknown.
    async fn seen(
        &self,
        address: &Address,
        is_contract: bool,
        nonce: u64,
    ) -> Result<(Option<u64>, Option<u64>)> {
        let a = address.as_str();
        let mut ends: Vec<Option<Row>> = Vec::new();
        for order in ["asc", "desc"] {
            let mut best: Option<Row> = None;
            for side in ["fromAddress", "toAddress"] {
                let mut q = json!({"category": self.categories(&["external", "internal", "erc20"]),
                                   "excludeZeroValue": false, "fromBlock": "0x0",
                                   "toBlock": "latest", "order": order, "maxCount": "0x1",
                                   "withMetadata": true});
                q[side] = json!(a);
                let v = self.call("alchemy_getAssetTransfers", json!([q])).await?;
                if let Some(r) = v["transfers"].as_array().and_then(|l| l.first()) {
                    let r = self.row(r)?;
                    let better = best.as_ref().is_none_or(|b| match order {
                        "asc" => r.block < b.block,
                        _ => r.block > b.block,
                    });
                    if better {
                        best = Some(r);
                    }
                }
            }
            ends.push(best);
        }
        let (first, last) = (ends[0].take(), ends[1].take());
        if is_contract || nonce == 0 {
            return Ok((first.map(|r| r.time), last.map(|r| r.time)));
        }
        let first_seen = match &first {
            Some(r) if self.nonce_at(address, r.block.saturating_sub(1)).await? == 0 => {
                Some(r.time)
            }
            _ => None,
        };
        let last_seen = match &last {
            Some(r) if self.nonce_at(address, r.block).await? == nonce => Some(r.time),
            _ => None,
        };
        Ok((first_seen, last_seen))
    }

    /// Current balances of the address's ERC-20 tokens (`alchemy_getTokenBalances`), in its
    /// order, zero balances and tokens without decimals left out.
    pub(super) async fn read_token_balances(&self, address: &Address) -> Result<Vec<TokenBalance>> {
        self.need_key()?;
        let mut held: Vec<(Address, u128)> = Vec::new();
        let mut page_key: Option<String> = None;
        loop {
            let mut opts = json!({});
            if let Some(k) = &page_key {
                opts["pageKey"] = json!(k);
            }
            let mut v = self
                .call(
                    "alchemy_getTokenBalances",
                    json!([address.as_str(), "erc20", opts]),
                )
                .await?;
            let list = v["tokenBalances"]
                .as_array()
                .ok_or_else(|| self.bad(format!("alchemy_getTokenBalances: {v}")))?;
            for b in list {
                let Some(contract) = self.parse_address(&b["contractAddress"], "token")? else {
                    continue;
                };
                // A balance beyond 128 bits is spam; zero is nothing held.
                match b["tokenBalance"].as_str().and_then(evm::hex_str_u128) {
                    Some(0) | None => {}
                    Some(amount) => held.push((contract, amount)),
                }
            }
            if held.len() > MAX_BALANCE_TOKENS {
                return Err(self.unavailable(format!(
                    "{address} holds more than {MAX_BALANCE_TOKENS} different tokens: its token balances are not listed"
                )));
            }
            match v["pageKey"].take().as_str() {
                Some(k) if !k.is_empty() => page_key = Some(k.to_string()),
                _ => break,
            }
        }
        let mut out = Vec::with_capacity(held.len());
        for (contract, amount) in held {
            if let Some(asset) = self.asset_of(&contract).await? {
                out.push(TokenBalance { asset, amount });
            }
        }
        Ok(out)
    }

    /// One page of the address's movements of every asset, newest first: transfers from and
    /// to it read newest first from the cursor's block, merged up to the least advanced. Not
    /// fees, and not positions in the block (display only: `tx_index` 0).
    pub(super) async fn read_recent(
        &self,
        address: &Address,
        cursor: Option<&str>,
    ) -> Result<HistoryPage> {
        self.need_key()?;
        let dir = Dir::Desc;
        let from = window::decode_cursor(&self.name, CURSOR_TAG, dir, cursor)?;
        let tip = self.tip().await?;
        let filter = json!({"category": self.categories(&["external", "internal", "erc20"]),
                            "excludeZeroValue": true});
        let (rows, h) = self
            .both_ways(
                address,
                [filter.clone(), filter],
                dir,
                from,
                tip,
                RECENT_ROWS,
            )
            .await?;
        let on: Vec<Row> = rows
            .iter()
            .filter(|r| window::on_page(dir, r.block, h))
            .cloned()
            .collect();
        let on = self.settle(on, address, &mut HashMap::new()).await?;
        let on: Vec<&Row> = on.iter().collect();
        let tokens: Vec<&Row> = on.iter().copied().filter(|r| r.cat == Cat::Erc20).collect();
        let mut transfers = self.token_transfers(&tokens, &HashMap::new()).await?;
        let eth = Asset::native(self.chain_id());
        let mut internals: BTreeMap<&str, Vec<&Row>> = BTreeMap::new();
        for r in on.iter().filter(|r| r.cat == Cat::Internal) {
            internals.entry(r.hash.as_str()).or_default().push(r);
        }
        for list in internals.values_mut() {
            list.sort_by(|a, b| a.path.cmp(&b.path));
        }
        for r in on.iter().filter(|r| r.cat != Cat::Erc20) {
            let Some(to) = r.to.clone() else {
                // A contract creation: the created contract is not in the row.
                continue;
            };
            let (kind, index) = match r.cat {
                Cat::External => (TransferKind::Native, 0),
                _ => (
                    TransferKind::Internal,
                    internals[r.hash.as_str()]
                        .iter()
                        .position(|x| x.uid == r.uid)
                        .map_or(0, |p| u32::try_from(p + 1).unwrap_or(u32::MAX)),
                ),
            };
            transfers.push(Transfer {
                tx_hash: r.hash.clone(),
                index,
                block_height: r.block,
                tx_index: 0,
                time: r.time,
                from: r.from.clone(),
                to,
                asset: eth.clone(),
                amount: Amount::new(r.raw.unwrap_or(0), eth.decimals),
                kind,
            });
        }
        sort(&mut transfers);
        transfers.reverse();
        let blocks: Vec<u64> = rows.iter().map(|r| r.block).collect();
        Ok(HistoryPage {
            unaddressed: Vec::new(),
            transfers,
            fees: Vec::new(),
            next: super::next_of_blocks(dir, from, &blocks, h),
            unlisted: Vec::new(),
        })
    }
}

/// A count as the busy-wallet bands report it: exact below 1,000, else the band's floor.
/// A count put in its band, and whether it is a lower bound ("at least").
fn band(n: u64) -> (u64, bool) {
    if n >= COUNT_HIGH {
        (COUNT_HIGH, true)
    } else if n >= COUNT_MEDIUM {
        (COUNT_MEDIUM, true)
    } else {
        (n, false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_in_bands() {
        assert_eq!(band(0), (0, false));
        assert_eq!(band(999), (999, false));
        assert_eq!(band(1_000), (1_000, true));
        assert_eq!(band(9_999), (1_000, true));
        assert_eq!(band(25_000), (10_000, true));
    }
}
