//! Etherscan as the second source for whole address histories and busy-wallet counts: on its
//! real answers for the 2019 golden cases (`fixtures/etherscan_hist_*.json`, filed under the
//! URL with the key replaced by `<key>`: no key is ever saved), against the trace's index
//! (Blockscout) for native histories, and on a scripted Etherscan that cuts its answers the
//! way the real one does (no network).
//!
//! Record missing answers once with a real key (one test at a time):
//! `CT_ETHERSCAN_KEY=… CT_RECORD_FIXTURES=1 cargo test -p ct-verify --test etherscan_history -- --test-threads=1`

use std::collections::BTreeMap;
use std::sync::Arc;

use async_trait::async_trait;
use ct_core::{Address, Chain, TransferKind};
use ct_providers::{AccountProvider, Blockscout, ProviderError, Transport};
use ct_trace::account::testing::AccountRecording;
use ct_verify::account::eth::EthRpc;
use ct_verify::account::{Activity, FactSource, HistoryFacts, Span, verify_account_recording};
use ct_verify::{Severity, Verification};
use serde_json::json;

mod common;
use common::{Fixtures, Redacted};

const BASE: &str = "https://api.etherscan.io/v2/api";
/// Not a real key: the right shape, so a leak would be visible.
const KEY: &str = "TESTKEYTESTKEYTESTKEYTESTKEYTESTKE";
/// Exchange 10's busy wallet: 100,728 transactions and 184,290 token transfers recorded.
const BUSY: &str = "0xf71afe21cd32959113fc47ae2ef886b43a9413d5";
/// The highest block the Exchange 10 recording holds.
const EXCHANGE10_TOP: u64 = 10_872_593;
/// In Exchange 10, 0x8bb6… paid 0x742b… 10 USDT in this transaction; both their histories
/// hold it.
const PAYER: &str = "0x8bb65fb263585d04a139d4213cc6a96637fd1fc5";
const PAYEE: &str = "0x742b115424ccda93d9228ca9aa56ec2442b94ca9";
const USDT: &str = "0xdac17f958d2ee523a2206206994597c13d831ec7";
const PAID: &str = "0xfc7a01daca52748cf496e3e5b7b7245ab02058ce25c2f1015f233109d6f1af95";
/// Exchange 10's largest history (108 USDT transfers), left out of the small case.
const BIG_HISTORY: &str = "0xdc58acf135dd118449e638412c7618253debf324";
/// A small 2024 account with a failed transaction (it paid the fee, moved nothing).
const FAILED_ONCE: &str = "0x0d6cf6f65da4f914c63b7b1477a829ce9261cf54";
/// A small 2024 account that received ether from WETH (an internal transfer).
const WITH_INTERNAL: &str = "0x517867e54222ab8295ac99fd352fb27dc9b98de6";
/// An account first active in 2026, and the block before its 1,050th transaction.
const LONG: &str = "0x6fa0bfc6e1df913d744c61aef25f300d7de41111";
const LONG_TO: u64 = 26_259_101;

/// Etherscan on saved real answers (a real key only to record missing ones).
fn etherscan(set: &str) -> EthRpc {
    let key = std::env::var("CT_ETHERSCAN_KEY").unwrap_or_else(|_| KEY.to_string());
    let t = Redacted {
        inner: Fixtures::open(set),
        secret: key.clone(),
    };
    EthRpc::etherscan_with(BASE, key, Arc::new(t))
}

/// The first recordings of the 2019 golden cases (2026-11-30), whose histories came from
/// eth.blockscout.com: Etherscan checks them as the second source. (The golden cases are now
/// recorded with histories from Etherscan, ADR-0017.)
fn golden(case: &str) -> AccountRecording {
    let name = match case {
        "exchange3-2019-eth-yee" => "recording_exchange3_blockscout",
        "exchange10-2019-eth-usdt" => "recording_exchange10_blockscout",
        other => panic!("no saved recording for {other}"),
    };
    let path = format!("{}/tests/fixtures/{name}.json", env!("CARGO_MANIFEST_DIR"));
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

async fn verify(rec: &AccountRecording, es: &EthRpc) -> Verification {
    let s: [&dyn FactSource; 1] = [es];
    verify_account_recording(rec, &s, 0, &mut |_| {}).await
}

#[tokio::test]
async fn exchange3_history_and_counts_agree() {
    let es = etherscan("etherscan_hist_exchange3");
    let v = verify(&golden("exchange3-2019-eth-yee"), &es).await;
    assert_eq!(v.count(Severity::Mismatch), 0, "{:#?}", v.findings);
    assert_eq!(v.count(Severity::Unverified), 0, "{:#?}", v.findings);
    assert_eq!((v.histories.checked, v.histories.agreed), (1, 1));
    // The deposit address (8 transactions) and the exchange's busy wallet (59,708: High).
    assert_eq!((v.addresses.checked, v.addresses.agreed), (2, 2));
    // Only the chain tip is missing: this recording was made before it was kept.
    assert_eq!(v.gaps.len(), 1, "{:?}", v.gaps);
    assert!(v.gaps[0].contains("no chain tip"), "{:?}", v.gaps);
}

/// Exchange 10's USDT histories of three small addresses, each read from its first movement
/// to its end, without the rest of the case.
fn exchange10_small() -> AccountRecording {
    let mut rec = golden("exchange10-2019-eth-usdt");
    rec.txs.clear();
    rec.accounts.clear();
    rec.history.retain(|k, _| !k.starts_with(BIG_HISTORY));
    assert_eq!(rec.history.len(), 3);
    rec
}

fn drop_transfer(rec: &mut AccountRecording, holder: &str, hash: &str) {
    let page = rec
        .history
        .iter_mut()
        .find(|(k, _)| k.starts_with(holder))
        .unwrap()
        .1;
    let at = page
        .transfers
        .iter()
        .position(|t| t.tx_hash == hash)
        .unwrap();
    page.transfers.remove(at);
}

#[tokio::test]
async fn a_transfer_missing_from_a_history_is_wrong() {
    let es = etherscan("etherscan_hist_exchange10");
    let rec = exchange10_small();
    let v = verify(&rec, &es).await;
    assert_eq!(v.count(Severity::Mismatch), 0, "{:#?}", v.findings);
    assert_eq!(v.count(Severity::Unverified), 0, "{:#?}", v.findings);
    assert_eq!((v.histories.checked, v.histories.agreed), (3, 3));

    // Gone from the payee's history only: the payer's still holds it.
    let mut one = rec.clone();
    drop_transfer(&mut one, PAYEE, PAID);
    let v = verify(&one, &es).await;
    assert_eq!(v.histories.mismatched, 1, "{:#?}", v.findings);
    assert!(
        v.findings.iter().any(|f| f.severity == Severity::Mismatch
            && f.subject == PAYEE
            && f.detail.contains("lacks")
            && f.detail.contains(PAID)),
        "{:#?}",
        v.findings
    );

    // Gone from both: the trace never saw that transaction at all, so only the whole
    // histories show it is missing, and the transaction itself confirms it.
    let mut both = rec;
    drop_transfer(&mut both, PAYEE, PAID);
    drop_transfer(&mut both, PAYER, PAID);
    let v = verify(&both, &es).await;
    assert_eq!(v.transactions.mismatched, 0, "{:#?}", v.findings);
    assert_eq!(v.histories.mismatched, 2, "{:#?}", v.findings);
    for who in [PAYER, PAYEE] {
        let f = v.findings.iter().find(|f| f.subject == who).unwrap();
        assert_eq!(f.severity, Severity::Mismatch);
        assert!(
            f.detail.contains(PAID)
                && f.detail
                    .contains("confirmed in the transaction by api.etherscan.io"),
            "{}",
            f.detail
        );
    }
}

#[tokio::test]
async fn the_busy_wallet_is_high_by_both_counts() {
    let es = etherscan("etherscan_hist_busy");
    let full = golden("exchange10-2019-eth-usdt");
    let mut rec = AccountRecording {
        chain: Some(Chain::Ethereum),
        tip_height: Some(EXCHANGE10_TOP),
        ..Default::default()
    };
    rec.accounts
        .insert(BUSY.into(), full.accounts[BUSY].clone());
    let v = verify(&rec, &es).await;
    assert!(v.passed(), "{:#?} {:?}", v.findings, v.gaps);
    assert_eq!((v.addresses.checked, v.addresses.agreed), (1, 1));

    // Recorded as a quiet address: Etherscan's counts up to the tip do not support that.
    let a = rec.accounts.get_mut(BUSY).unwrap();
    (a.tx_count, a.token_transfer_count) = (500, 500);
    let v = verify(&rec, &es).await;
    assert_eq!(v.addresses.unverified, 1, "{:#?}", v.findings);
    assert!(
        v.findings[0].detail.contains("busy wallet, High"),
        "{:#?}",
        v.findings
    );

    // Exactly at the edge: its 10,000th transaction is in block 10,739,702.
    let at = |n, to| es.activity_at_least(BUSY, Activity::Transactions, n, to);
    assert!(at(10_000, 10_739_702).await.unwrap());
    assert!(!at(10_000, 10_739_701).await.unwrap());
    assert!(matches!(
        at(10_001, EXCHANGE10_TOP).await,
        Err(ProviderError::InvalidInput(_))
    ));
}

/// One movement, as both sources can say it.
type Key = (String, &'static str, String, String, u128);

fn kind(k: &TransferKind) -> &'static str {
    match k {
        TransferKind::Native => "native",
        TransferKind::Internal => "internal",
        _ => "other",
    }
}

/// An address's native history up to `to_block` as Blockscout (the trace's index) records it
/// and as Etherscan lists it: the same ether movements (top-level and internal) and the same
/// fees, both ways. Returns Etherscan's list.
async fn same_native_history(bs: &Blockscout, es: &EthRpc, a: &str, to_block: u64) -> HistoryFacts {
    let address = Address::parse(Chain::Ethereum, a).unwrap();
    let mut held: BTreeMap<Key, usize> = BTreeMap::new();
    let mut fees: BTreeMap<String, u128> = BTreeMap::new();
    let mut cursor: Option<String> = None;
    loop {
        let p = bs.history(&address, None, cursor.as_deref()).await.unwrap();
        for t in p.transfers.iter().filter(|t| t.block_height <= to_block) {
            let k = (
                t.tx_hash.clone(),
                kind(&t.kind),
                t.from.to_string(),
                t.to.to_string(),
                t.amount.raw,
            );
            *held.entry(k).or_default() += 1;
        }
        fees.extend(
            p.fees
                .iter()
                .filter(|f| f.block_height <= to_block)
                .map(|f| (f.tx_hash.clone(), f.amount)),
        );
        // Oldest first: a page reaching past the end holds everything up to it.
        let past = p
            .transfers
            .iter()
            .map(|t| t.block_height)
            .chain(p.fees.iter().map(|f| f.block_height))
            .any(|b| b > to_block);
        match p.next {
            Some(n) if !past => cursor = Some(n),
            _ => break,
        }
    }
    let span = Span {
        from_block: 0,
        to_block,
        from_time: Some(0),
        to_time: None,
    };
    let listed = es.history(a, None, span).await.unwrap();
    assert!(listed.sees.native && listed.sees.internal && listed.sees_fees);
    let mut moves: BTreeMap<Key, usize> = BTreeMap::new();
    for l in listed.moves.iter().filter(|l| l.m.amount > 0) {
        let k = (
            l.tx_hash.clone(),
            kind(&l.m.kind),
            l.m.from.clone(),
            l.m.to.clone(),
            l.m.amount,
        );
        *moves.entry(k).or_default() += 1;
    }
    let listed_fees: BTreeMap<String, u128> = listed
        .fees
        .iter()
        .map(|f| (f.tx_hash.clone(), f.amount))
        .collect();
    assert!(!moves.is_empty() && !listed_fees.is_empty(), "{a}");
    assert_eq!(moves, held, "{a}: movements");
    assert_eq!(listed_fees, fees, "{a}: fees");
    listed
}

#[tokio::test]
async fn native_histories_are_the_ones_the_trace_index_holds() {
    let bs = Blockscout::with_transport(
        "eth.blockscout.com",
        "https://eth.blockscout.com",
        Fixtures::open("etherscan_hist_native_blockscout"),
    );
    let es = etherscan("etherscan_hist_native");
    same_native_history(&bs, &es, FAILED_ONCE, 99_999_999).await;
    let listed = same_native_history(&bs, &es, WITH_INTERNAL, 99_999_999).await;
    let internal = listed
        .moves
        .iter()
        .filter(|l| l.m.kind == TransferKind::Internal);
    assert_eq!(internal.count(), 1);
}

#[tokio::test]
#[ignore = "live: needs CT_ETHERSCAN_KEY and network (a few minutes)"]
async fn a_native_history_longer_than_one_answer_live() {
    // More than 1,000 transactions: Etherscan answers at most 1,000 rows a call, so this is
    // read in windows. (Exchange 10's busy wallet would do, but Blockscout cannot give its
    // native history: it reports 0 gas used for a 2019 transaction of it, 0xb559c95b….)
    let key = std::env::var("CT_ETHERSCAN_KEY").expect("set CT_ETHERSCAN_KEY");
    let http = ct_providers::default_http_client().unwrap();
    let es = EthRpc::etherscan(key, http.clone());
    let bs = Blockscout::eth(http);
    let listed = same_native_history(&bs, &es, LONG, LONG_TO).await;
    let txs: std::collections::BTreeSet<&str> = listed
        .moves
        .iter()
        .map(|l| l.tx_hash.as_str())
        .chain(listed.fees.iter().map(|f| f.tx_hash.as_str()))
        .collect();
    assert!(txs.len() > 1_000, "{}", txs.len());
}

/// An Etherscan that lists these token transfers (block, hash) to one address, at most
/// `cap` rows an answer, cutting the rest without saying so, as the real one does past 1,000.
struct Scripted {
    rows: Vec<(u64, String)>,
    cap: usize,
}

const A: &str = "0x00000000000000000000000000000000000000a1";
const B: &str = "0x00000000000000000000000000000000000000b2";
const TOKEN: &str = "0x00000000000000000000000000000000000000ee";

#[async_trait]
impl Transport for Scripted {
    async fn get_text(&self, _: &str, url: &str) -> ct_providers::Result<String> {
        let q: BTreeMap<&str, &str> = url
            .split_once('?')
            .unwrap()
            .1
            .split('&')
            .filter_map(|p| p.split_once('='))
            .collect();
        let n = |k: &str| q[k].parse::<u64>().unwrap();
        let (start, end, page, offset) = (n("startblock"), n("endblock"), n("page"), n("offset"));
        assert!(page * offset <= 10_000, "{url}");
        let rows: Vec<_> = if ["tokentx", "txlist"].contains(&q["action"]) {
            self.rows
                .iter()
                .filter(|(b, _)| (start..=end).contains(b))
                .skip(((page - 1) * offset) as usize)
                .take((offset as usize).min(self.cap))
                .map(|(b, h)| {
                    json!({"blockNumber": b.to_string(), "hash": h, "from": B, "to": A,
                        "contractAddress": TOKEN, "value": "1", "isError": "0"})
                })
                .collect()
        } else {
            Vec::new()
        };
        Ok(if rows.is_empty() {
            json!({"status": "0", "message": "No transactions found", "result": []})
        } else {
            json!({"status": "1", "message": "OK", "result": rows})
        }
        .to_string())
    }
}

fn scripted(rows: Vec<(u64, String)>, cap: usize) -> EthRpc {
    EthRpc::etherscan_with(BASE, KEY, Arc::new(Scripted { rows, cap }))
}

fn span(to_block: u64) -> Span {
    Span {
        from_block: 0,
        to_block,
        from_time: None,
        to_time: None,
    }
}

#[tokio::test]
async fn long_lists_are_read_whole_and_a_cut_list_is_an_error() {
    // 2,500 transfers, three to a block: windows of 1,000 rows end in the middle of a block.
    let rows: Vec<(u64, String)> = (0..2_500u64)
        .map(|i| (100 + i / 3, format!("0x{i:064x}")))
        .collect();
    let es = scripted(rows.clone(), 1_000);
    let h = es.history(A, Some(TOKEN), span(10_000)).await.unwrap();
    let got: Vec<(u64, String)> = h
        .moves
        .iter()
        .map(|l| (l.block, l.tx_hash.clone()))
        .collect();
    assert_eq!(got, rows);
    // Up to a block: only what is in it.
    let h = es.history(A, Some(TOKEN), span(110)).await.unwrap();
    assert_eq!(h.moves.len(), 33);
    // Counts are row n asked for alone.
    let at = |n| es.activity_at_least(A, Activity::Transactions, n, 10_000);
    assert!(at(2_500).await.unwrap());
    assert!(!at(2_501).await.unwrap());
    let tok = |n| es.activity_at_least(A, Activity::TokenTransfers, n, 10_000);
    assert!(tok(1_000).await.unwrap());
    assert!(!tok(2_501).await.unwrap());

    // A source that cuts its answers shorter than expected: an error, never a shorter list.
    let es = scripted(rows, 400);
    assert!(matches!(
        es.history(A, Some(TOKEN), span(10_000)).await,
        Err(ProviderError::BadResponse { .. })
    ));

    // More rows in one block than one answer holds: cannot be listed, said so.
    let crowded: Vec<(u64, String)> = (0..1_200u64)
        .map(|i| (500, format!("0x{i:064x}")))
        .collect();
    let es = scripted(crowded, 1_000);
    assert!(matches!(
        es.history(A, Some(TOKEN), span(10_000)).await,
        Err(ProviderError::Unavailable { .. })
    ));
}

#[tokio::test]
async fn a_plain_node_neither_lists_nor_counts() {
    struct Never;
    #[async_trait]
    impl Transport for Never {
        async fn get_text(&self, _: &str, url: &str) -> ct_providers::Result<String> {
            panic!("no request expected: {url}")
        }
    }
    let node = EthRpc::new("node", "https://node.invalid", Arc::new(Never));
    assert!(matches!(
        node.history(A, None, span(10)).await,
        Err(ProviderError::Unsupported(_))
    ));
    assert!(matches!(
        node.activity_at_least(A, Activity::Transactions, 1, 10)
            .await,
        Err(ProviderError::Unsupported(_))
    ));
}

/// eth.blockscout.com's Etherscan-compatible lists (no key), on saved real answers: the
/// second index for histories the trace read from Etherscan. Transfers only.
#[tokio::test]
async fn blockscout_lists_give_transfers_only_and_lack_what_its_index_lacks() {
    let bs = EthRpc::blockscout_lists_with(
        "https://eth.blockscout.com/api",
        Fixtures::open("blockscout_lists"),
    );
    let span = Span {
        from_block: 0,
        to_block: EXCHANGE10_TOP,
        from_time: Some(0),
        to_time: None,
    };
    // 0x742b…'s USDT history: the 10 USDT test payment is there.
    let h: HistoryFacts = bs.history(PAYEE, Some(USDT), span).await.unwrap();
    assert!(h.moves.iter().any(|l| l.tx_hash == PAID), "{:?}", h.moves);
    assert!(h.moves.iter().all(|l| l.m.kind == TransferKind::Token));
    assert!(!h.sees_fees && h.fees.is_empty());
    // Native: fees never compared (Blockscout's gas used is wrong for some transactions);
    // internal transfers listed from the address's first transaction (after the 2015-2017
    // blocks Blockscout has not processed).
    let n = bs.history(PAYEE, None, span).await.unwrap();
    assert!(!n.sees_fees && n.fees.is_empty());
    assert!(n.sees.internal);
    // 0xdc58…: Blockscout's index lacks the logs of four transactions, so its list does too
    // (the reason the trace reads Etherscan when it can).
    let big = bs.history(BIG_HISTORY, Some(USDT), span).await.unwrap();
    let lacks = "0x06dede7eac60a0a12fd90b958dc9d810821e3cfe8ebe9019f59994188eb31793";
    assert!(!big.moves.iter().any(|l| l.tx_hash == lacks));
    assert_eq!(big.moves.len(), 108);
    // Histories only.
    assert!(matches!(
        bs.tx(PAID, None).await,
        Err(ProviderError::Unsupported(_))
    ));
    assert!(matches!(
        bs.activity_at_least(PAYEE, Activity::Transactions, 1, EXCHANGE10_TOP)
            .await,
        Err(ProviderError::Unsupported(_))
    ));
}

/// Blockscout's lists with unprocessed internal transfers, as it answers (December 2026):
/// blocks before 4,000,000 and the single block 23,397,594. A range reaching one is
/// refused with status "2"; `first` is the address's only transaction.
struct Unprocessed {
    first: u64,
}

#[async_trait]
impl Transport for Unprocessed {
    async fn get_text(&self, _: &str, url: &str) -> ct_providers::Result<String> {
        let q: BTreeMap<&str, &str> = url
            .split_once('?')
            .unwrap()
            .1
            .split('&')
            .filter_map(|p| p.split_once('='))
            .collect();
        let n = |k: &str| q[k].parse::<u64>().unwrap();
        let (start, end) = (n("startblock"), n("endblock"));
        // One row at most: only the first page holds it.
        let first_page = n("page") == 1;
        let none = json!({"status": "0", "message": "No transactions found", "result": []});
        Ok(match q["action"] {
            "txlist" if first_page && (start..=end).contains(&self.first) => json!({"status": "1",
                "message": "OK", "result": [{"blockNumber": self.first.to_string(),
                "hash": format!("0x{:064x}", 1), "from": B, "to": A, "value": "1",
                "isError": "0", "gasUsed": "21000", "gasPrice": "1"}]}),
            "txlistinternal" if start < 4_000_000 || (start..=end).contains(&23_397_594) => {
                json!({"status": "2", "message":
                    "Some internal transactions within this block range have not yet been processed",
                    "result": []})
            }
            _ => none,
        }
        .to_string())
    }
}

#[tokio::test]
async fn a_native_history_over_unprocessed_blocks_is_not_checked() {
    let bs = |first| {
        EthRpc::blockscout_lists_with(
            "https://eth.blockscout.com/api",
            Arc::new(Unprocessed { first }),
        )
    };
    // Active only after block 4,000,000 and before the unprocessed block: listed.
    let h = bs(5_000_000)
        .history(A, None, span(20_000_000))
        .await
        .unwrap();
    assert_eq!(h.moves.len(), 1);
    // Active in 2015-2017, or over a later unprocessed block: cannot be listed whole (a gap
    // in the result, never an error or a partial list).
    for (first, to) in [(2_000_000, 20_000_000), (5_000_000, 26_000_000)] {
        assert!(
            matches!(
                bs(first).history(A, None, span(to)).await,
                Err(ProviderError::Unsupported(_))
            ),
            "{first}-{to}"
        );
    }
    // Token histories have no internal transfers: unaffected.
    assert!(
        bs(5_000_000)
            .history(A, Some(TOKEN), span(26_000_000))
            .await
            .is_ok()
    );
}
