//! WETH histories without event-log searches (ADR-0021 as changed by ADR-0023: the free plan
//! limits `eth_getLogs` to 10 blocks a request).
//!
//! Wrapping is the address's ether sent to the WETH contract (WETH9's `deposit` credits the
//! sender: `Deposit(dst = sender)`), unwrapping is ether the contract pays it back
//! (`withdraw` pays the caller: `Withdrawal(src = caller)`). So an address's wraps and unwraps
//! are found from its ether moves to and from the contract (value above zero), and each is
//! confirmed from its transaction's receipt: every such move must have its `Deposit` or
//! `Withdrawal` log for the address with the same amount, and the log gives the move its
//! number (log index), as the transaction reader numbers it. WETH `Transfer`s come from the
//! `erc20` rows. Log indexes run through the whole block, so moves are in chain order by
//! (block, log index); positions in the block are not given (`tx_index` 0).

use std::collections::{BTreeMap, BTreeSet, HashMap};

use ct_core::{Address, Amount, HistoryPage, Transfer, TransferKind};
use serde_json::json;

use super::{Alchemy, Cat, Row, next_of_blocks, sort};
use crate::error::Result;
use crate::evm::{self, hex_u64};
use crate::window::{self, Dir, Reach};

impl Alchemy {
    /// Oldest-first page of an address's WETH history from block `from`.
    pub(super) async fn weth_page(
        &self,
        address: &Address,
        weth: &Address,
        from: Option<u64>,
    ) -> Result<HistoryPage> {
        let dir = Dir::Asc;
        let tip = self.tip().await?;
        let a = address.as_str();
        let w = weth.as_str();
        let token = json!({"category": ["erc20"], "contractAddresses": [w],
                           "excludeZeroValue": true});
        let mut lists = vec![
            {
                let mut f = token.clone();
                f["fromAddress"] = json!(a);
                f
            },
            {
                let mut f = token;
                f["toAddress"] = json!(a);
                f
            },
            json!({"category": ["external", "internal"], "excludeZeroValue": true,
                   "fromAddress": a, "toAddress": w}),
            json!({"category": ["internal"], "excludeZeroValue": true,
                   "fromAddress": w, "toAddress": a}),
        ]
        .into_iter();
        let first = lists.next().expect("four lists");
        let (mut rows, r1) = self
            .list(&first, dir, from, None, tip, self.page_rows)
            .await?;
        let hi = match r1 {
            Reach::End => None,
            Reach::Through(Some(x)) => Some(x),
            Reach::Through(None) => {
                return Err(self.bad(format!("WETH transfers of {address}: nothing complete")));
            }
        };
        let mut reaches = vec![r1];
        for f in lists {
            let (r, reach) = self.list(&f, dir, from, hi, tip, self.page_rows).await?;
            rows.extend(r);
            reaches.push(reach);
        }
        let h = window::horizon(dir, reaches);
        let mut seen = BTreeSet::new();
        let rows: Vec<Row> = rows
            .into_iter()
            .filter(|r| seen.insert(r.uid.clone()))
            .collect();
        let on: Vec<Row> = rows
            .iter()
            .filter(|r| window::on_page(dir, r.block, h))
            .cloned()
            .collect();
        let on = self.settle(on, address, &mut HashMap::new()).await?;
        let on: Vec<&Row> = on.iter().collect();
        let tokens: Vec<&Row> = on.iter().copied().filter(|r| r.cat == Cat::Erc20).collect();
        let mut transfers = self.token_transfers(&tokens, &HashMap::new()).await?;
        transfers.extend(self.wraps(address, weth, &on).await?);
        sort(&mut transfers);
        let blocks: Vec<u64> = rows.iter().map(|r| r.block).collect();
        Ok(HistoryPage {
            unaddressed: Vec::new(),
            transfers,
            fees: Vec::new(),
            next: next_of_blocks(dir, from, &blocks, h),
            unlisted: Vec::new(),
        })
    }

    /// The wraps and unwraps behind the address's ether moves to and from the WETH contract
    /// in `rows`, each confirmed by its receipt's `Deposit` or `Withdrawal` log.
    async fn wraps(
        &self,
        address: &Address,
        weth: &Address,
        rows: &[&Row],
    ) -> Result<Vec<Transfer>> {
        let weth = weth.clone();
        // Per transaction: ether amounts sent to the contract, and paid back by it.
        let mut by_tx: BTreeMap<&str, EtherMoves> = BTreeMap::new();
        for r in rows.iter().filter(|r| r.cat != Cat::Erc20) {
            let raw = r.raw.unwrap_or(0);
            let e = by_tx
                .entry(r.hash.as_str())
                .or_insert_with(|| (Vec::new(), Vec::new(), r.block, r.time));
            if &r.from == address && r.to.as_ref() == Some(&weth) {
                e.0.push(raw);
            } else if r.from == weth && r.to.as_ref() == Some(address) {
                e.1.push(raw);
            } else {
                return Err(self.bad(format!(
                    "{}: listed as ether between {address} and WETH, but it is not",
                    r.uid
                )));
            }
        }
        let hashes: BTreeSet<String> = by_tx.keys().map(|h| h.to_string()).collect();
        let receipts = self.receipts(&hashes).await?;
        let mut out = Vec::new();
        for (hash, (mut sent, mut paid, block, time)) in by_tx {
            let r = &receipts[hash];
            if hex_u64(&r["blockNumber"]) != Some(block) {
                return Err(self.bad(format!(
                    "{hash}: listed in block {block}, its receipt says {}",
                    r["blockNumber"]
                )));
            }
            let logs = r["logs"]
                .as_array()
                .ok_or_else(|| self.bad(format!("{hash}: receipt without logs")))?;
            let mut deposits = Vec::new();
            let mut withdrawals = Vec::new();
            for l in logs {
                let Some((f, t, raw)) = evm::wrap_move(self.chain_id(), l) else {
                    continue;
                };
                if raw == 0 || (&f != address && &t != address) {
                    continue;
                }
                let index = hex_u64(&l["logIndex"])
                    .and_then(|i| u32::try_from(i).ok())
                    .ok_or_else(|| self.bad(format!("{hash}: log index {}", l["logIndex"])))?;
                let m = Transfer {
                    tx_hash: hash.to_string(),
                    index,
                    block_height: block,
                    tx_index: 0,
                    time,
                    from: f.clone(),
                    to: t,
                    amount: Amount::new(raw, 18),
                    asset: evm::weth_asset(&weth),
                    kind: TransferKind::Token,
                };
                if f == weth {
                    deposits.push(m);
                } else {
                    withdrawals.push(m);
                }
            }
            let amounts = |ms: &[Transfer]| {
                let mut v: Vec<u128> = ms.iter().map(|m| m.amount.raw).collect();
                v.sort_unstable();
                v
            };
            sent.sort_unstable();
            paid.sort_unstable();
            if amounts(&deposits) != sent || amounts(&withdrawals) != paid {
                return Err(self.bad(format!(
                    "{hash}: {address} sent WETH {sent:?} wei and got {paid:?} wei back, but the receipt's Deposit and Withdrawal logs for it say {:?} and {:?}",
                    amounts(&deposits),
                    amounts(&withdrawals)
                )));
            }
            out.extend(deposits);
            out.extend(withdrawals);
        }
        Ok(out)
    }
}

/// One transaction's ether sent to WETH, ether paid back by it, its block and time.
type EtherMoves = (Vec<u128>, Vec<u128>, u64, u64);
