//! eth-mainnet.g.alchemy.com as the second source for Ethereum traces read from Etherscan
//! (ADR-0019): an archive node's receipts plus Alchemy's Transfers API. Transactions read
//! by the trace's Etherscan reader, checked against it. Real answers saved, each key replaced
//! by `<key>`.
//!
//! Record missing answers once with real keys (one test at a time):
//! `CT_RECORD_FIXTURES=1 CT_ETHERSCAN_KEY=… CT_ALCHEMY_KEY=… cargo test -p ct-verify --test alchemy_verify -- --test-threads=1`

use std::collections::BTreeMap;
use std::sync::Arc;

use ct_core::{Address, Chain, TransferKind};
use ct_providers::{AccountProvider, Etherscan, ProviderError};
use ct_trace::account::testing::AccountRecording;
use ct_verify::account::eth::{ALCHEMY_API, ETHERSCAN_API, EthRpc};
use ct_verify::account::{Activity, FactSource, Span, verify_account_recording};
use ct_verify::{Severity, Verification};

mod common;
use common::{Fixtures, Redacted};

/// Not real keys: the right shapes, so a leak would be visible.
const ES_KEY: &str = "TESTKEYTESTKEYTESTKEYTESTKEYTESTKE";
const AL_KEY: &str = "alch_TESTKEYTESTKEYTESTK";
/// A 1inch swap of 2024: tokens in, ether back through internal transfers, a WETH unwrap.
const SWAP: &str = "0x887547b537acbd6406323ee35d9ce953e9c3d8825713d5f8f491a82d85414bbf";
/// A 2020 transaction whose logs Blockscout lacks (block 10,081,906; Exchange 10 case).
const LACKING_LOGS: &str = "0x06dede7eac60a0a12fd90b958dc9d810821e3cfe8ebe9019f59994188eb31793";
/// Block 46,147 (2015): its receipt has no status.
const FRONTIER: &str = "0x5c504ed432cb51138bcf09aa5e8a410dd4a1e204ef84bfed1be16dfba1b22060";
const EOA: &str = "0x5e903981f9c8fce6c2c48214e3c8056de91c291b";
const ROUTER: &str = "0x7a250d5630b4cf539739df2c5dacb4c659f2488d";
/// A busy wallet of the Exchange 10 case.
const BUSY: &str = "0x689c56aef474df92d44a1b70850f808488f9769c";
const USDT: &str = "0xdac17f958d2ee523a2206206994597c13d831ec7";
const TIP: u64 = 26_567_000;

fn env_or(var: &str, fallback: &str) -> String {
    std::env::var(var)
        .ok()
        .filter(|k| !k.is_empty())
        .unwrap_or_else(|| fallback.to_string())
}

/// The trace's reader: Etherscan on saved real answers.
fn etherscan(set: &str) -> Etherscan {
    let key = env_or("CT_ETHERSCAN_KEY", ES_KEY);
    let t = Redacted {
        inner: Fixtures::open(set),
        secret: key.clone(),
    };
    Etherscan::with_transport(
        "api.etherscan.io",
        ETHERSCAN_API,
        Arc::new(move || Some(key.clone())),
        Arc::new(t),
    )
}

fn etherscan_lists(set: &str) -> EthRpc {
    let key = env_or("CT_ETHERSCAN_KEY", ES_KEY);
    let t = Redacted {
        inner: Fixtures::open(set),
        secret: key.clone(),
    };
    EthRpc::etherscan_with(ETHERSCAN_API, key, Arc::new(t))
}

fn alchemy(set: &str) -> EthRpc {
    let key = env_or("CT_ALCHEMY_KEY", AL_KEY);
    let t = Redacted {
        inner: Fixtures::open(set),
        secret: key.clone(),
    };
    EthRpc::alchemy_with(ALCHEMY_API, key, Arc::new(t))
}

/// A recording of these transactions as the trace reads them now (from Etherscan).
async fn traced(set: &str, hashes: &[&str]) -> AccountRecording {
    let es = etherscan(set);
    let mut rec = AccountRecording {
        chain: Some(Chain::Ethereum),
        tx_source: Some(es.name().to_string()),
        history_source: Some(es.history_source()),
        tip_height: Some(24_000_000),
        ..Default::default()
    };
    for h in hashes {
        let t = es.tx(h).await.unwrap();
        rec.txs.insert(t.hash.clone(), t);
    }
    rec
}

async fn verify(rec: &AccountRecording, s: &EthRpc) -> Verification {
    let sources: [&dyn FactSource; 1] = [s];
    verify_account_recording(rec, &sources, 0, &mut |_| {}).await
}

#[tokio::test]
async fn a_swap_read_from_etherscan_agrees_with_alchemy() {
    let rec = traced("es_swap", &[SWAP]).await;
    let al = alchemy("al_swap");
    let f = al.tx(SWAP, None).await.unwrap().unwrap();
    assert_eq!((f.block_height, f.tx_index), (20_794_024, Some(215)));
    assert!(f.sees.internal);
    assert!(f.moves.iter().any(|m| m.kind == TransferKind::Internal));
    let v = verify(&rec, &al).await;
    assert_eq!(v.transactions.agreed, 1, "{:#?}", v.findings);
    assert!(v.passed(), "{:#?} {:?}", v.findings, v.gaps);

    // The WETH unwrap (a `Withdrawal` event, no `Transfer`) is read by both as WETH from the
    // router to the WETH contract, and checked like any transfer.
    let weth = "0xc02aaa39b223fe8d0a0e5c4f27ead9083c756cc2";
    let unwrap = |rec: &AccountRecording| {
        rec.txs[SWAP]
            .transfers
            .iter()
            .position(|t| t.to.as_str() == weth && t.kind == TransferKind::Token)
            .unwrap()
    };
    let k = unwrap(&rec);
    assert!(
        f.moves
            .iter()
            .any(|m| m.to == weth && m.token.as_deref() == Some(weth))
    );
    // Listed as a burn (to the zero address, as Blockscout listed it before ADR-0018) it
    // still agrees; sent anywhere else it is wrong.
    let mut burned = rec.clone();
    burned.txs.get_mut(SWAP).unwrap().transfers[k].to = Address::parse(
        Chain::Ethereum,
        "0x0000000000000000000000000000000000000000",
    )
    .unwrap();
    assert!(verify(&burned, &al).await.passed());
    let mut elsewhere = rec.clone();
    elsewhere.txs.get_mut(SWAP).unwrap().transfers[k].to =
        Address::parse(Chain::Ethereum, EOA).unwrap();
    let v = verify(&elsewhere, &al).await;
    assert_eq!(v.count(Severity::Mismatch), 1, "{:#?}", v.findings);
}

/// Blockscout lacks this transaction's USDT transfer; Alchemy's archive receipt has it.
#[tokio::test]
async fn a_transfer_blockscout_lacked_is_confirmed() {
    let rec = traced("es_lacking", &[LACKING_LOGS]).await;
    let v = verify(&rec, &alchemy("al_lacking")).await;
    assert_eq!(v.transactions.agreed, 1, "{:#?}", v.findings);
    assert!(v.findings.is_empty(), "{:#?}", v.findings);
}

#[tokio::test]
async fn receipts_before_byzantium_are_unavailable_not_guessed() {
    let e = alchemy("al_frontier").tx(FRONTIER, None).await.unwrap_err();
    assert!(
        matches!(&e, ProviderError::Unavailable { detail, .. } if detail.contains("Byzantium")),
        "{e}"
    );
}

#[tokio::test]
async fn unknown_transaction_is_absent_from_an_available_block() {
    let al = alchemy("al_unknown");
    let made_up = format!("0x{}", "12".repeat(32));
    assert_eq!(al.tx(&made_up, Some(20_000_000)).await.unwrap(), None);
}

#[tokio::test]
async fn contract_flags_and_activity() {
    let al = alchemy("al_accounts");
    assert!(al.is_contract(ROUTER).await.unwrap());
    assert!(!al.is_contract(EOA).await.unwrap());
    // 34 transactions (Etherscan's count, ADR-0018 fixtures).
    assert!(
        al.activity_at_least(EOA, Activity::Transactions, 34, TIP)
            .await
            .unwrap()
    );
    assert!(
        !al.activity_at_least(EOA, Activity::Transactions, 35, TIP)
            .await
            .unwrap()
    );
    assert!(
        al.activity_at_least(BUSY, Activity::Transactions, 10_000, TIP)
            .await
            .unwrap()
    );
    assert!(
        al.activity_at_least(BUSY, Activity::TokenTransfers, 1_000, TIP)
            .await
            .unwrap()
    );
}

type Key = (String, String, String, String, Option<String>, u128);

fn keyed(f: &ct_verify::account::HistoryFacts) -> BTreeMap<Key, usize> {
    let mut m = BTreeMap::new();
    for l in f.moves.iter().filter(|l| l.m.amount > 0) {
        let k = (
            l.tx_hash.clone(),
            format!("{:?}", l.m.kind),
            l.m.from.clone(),
            l.m.to.clone(),
            l.m.token.clone(),
            l.m.amount,
        );
        *m.entry(k).or_insert(0) += 1;
    }
    m
}

/// Whole histories: Alchemy lists what Etherscan lists (fees aside, which Alchemy does not).
#[tokio::test]
async fn histories_agree_with_etherscan() {
    let al = alchemy("al_history");
    let es = etherscan_lists("es_history");
    let span = Span {
        from_block: 0,
        to_block: TIP,
        from_time: Some(0),
        to_time: None,
    };
    let a = al.history(EOA, None, span).await.unwrap();
    let e = es.history(EOA, None, span).await.unwrap();
    assert!(!a.sees_fees);
    assert!(!keyed(&a).is_empty());
    assert_eq!(keyed(&a), keyed(&e));
    let span = Span {
        from_block: 10_081_000,
        to_block: 10_082_000,
        from_time: None,
        to_time: None,
    };
    let a = al.history(BUSY, Some(USDT), span).await.unwrap();
    let e = es.history(BUSY, Some(USDT), span).await.unwrap();
    assert!(!keyed(&a).is_empty());
    assert_eq!(keyed(&a), keyed(&e));
}
