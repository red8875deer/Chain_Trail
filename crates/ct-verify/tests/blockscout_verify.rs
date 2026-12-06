//! eth.blockscout.com as the second index for Ethereum traces read from Etherscan (ADR-0018):
//! transactions read by the trace's Etherscan reader, checked against Blockscout's REST API.
//! Real answers saved (Etherscan's under the URL with the key replaced by `<key>`).
//!
//! Record missing answers once with a real key (one test at a time):
//! `CT_RECORD_FIXTURES=1 CT_ETHERSCAN_KEY=… cargo test -p ct-verify --test blockscout_verify -- --test-threads=1`

use std::sync::Arc;

use ct_core::{Chain, TransferKind};
use ct_providers::{AccountProvider, Etherscan, ProviderError};
use ct_trace::account::testing::AccountRecording;
use ct_verify::account::blockscout::{BLOCKSCOUT_API, Blockscout};
use ct_verify::account::eth::{BLOCKSCOUT_LISTS, ETHERSCAN_API};
use ct_verify::account::{Activity, FactSource, verify_account_recording};
use ct_verify::{Severity, Verification};

mod common;
use common::{Fixtures, Redacted};

/// Not a real key: the right shape, so a leak would be visible.
const KEY: &str = "TESTKEYTESTKEYTESTKEYTESTKEYTESTKE";
/// A 1inch swap of 2024: tokens in, ether back through internal transfers, a WETH unwrap.
const SWAP: &str = "0x887547b537acbd6406323ee35d9ce953e9c3d8825713d5f8f491a82d85414bbf";
/// A 2020 transaction whose logs Blockscout lacks (block 10,081,906; Exchange 10 case).
const LACKING_LOGS: &str = "0x06dede7eac60a0a12fd90b958dc9d810821e3cfe8ebe9019f59994188eb31793";
const EOA: &str = "0x5e903981f9c8fce6c2c48214e3c8056de91c291b";
const BUSY: &str = "0x689c56aef474df92d44a1b70850f808488f9769c";
const ROUTER: &str = "0x7a250d5630b4cf539739df2c5dacb4c659f2488d";

/// The trace's reader: Etherscan on saved real answers.
fn etherscan(set: &str) -> Etherscan {
    let key = std::env::var("CT_ETHERSCAN_KEY").unwrap_or_else(|_| KEY.to_string());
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

fn blockscout(set: &str) -> Blockscout {
    Blockscout::with(BLOCKSCOUT_API, BLOCKSCOUT_LISTS, Fixtures::open(set))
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

async fn verify(rec: &AccountRecording, s: &Blockscout) -> Verification {
    let sources: [&dyn FactSource; 1] = [s];
    verify_account_recording(rec, &sources, 0, &mut |_| {}).await
}

#[tokio::test]
async fn a_swap_read_from_etherscan_agrees_with_blockscout() {
    let rec = traced("bs_es_swap", &[SWAP]).await;
    let bs = blockscout("bs_swap");
    let f = bs.tx(SWAP, None).await.unwrap().unwrap();
    assert_eq!((f.block_height, f.tx_index), (20_794_024, Some(215)));
    assert_eq!(f.time, Some(1_726_862_123));
    assert!(f.sees.internal);
    // The WETH unwrap Blockscout lists as a burn is optional: no `Transfer` event.
    let burn = f
        .moves
        .iter()
        .find(|m| m.to == "0x0000000000000000000000000000000000000000")
        .unwrap();
    assert!(burn.optional && burn.kind == TransferKind::Token);

    let v = verify(&rec, &bs).await;
    assert_eq!(v.transactions.agreed, 1, "{:#?}", v.findings);
    assert!(v.passed(), "{:#?} {:?}", v.findings, v.gaps);
}

/// Blockscout lacks this transaction's USDT transfer: not verified (it is known to miss
/// logs), never "wrong".
#[tokio::test]
async fn a_transfer_blockscout_lacks_is_not_verified_never_wrong() {
    let rec = traced("bs_es_lacking", &[LACKING_LOGS]).await;
    let t = rec.txs.values().next().unwrap();
    assert!(t.transfers.iter().any(|x| x.amount.raw == 182_649_539));
    let v = verify(&rec, &blockscout("bs_lacking")).await;
    assert_eq!(v.transactions.mismatched, 0, "{:#?}", v.findings);
    assert_eq!(v.transactions.unverified, 1);
    assert!(
        v.findings
            .iter()
            .any(|f| f.severity == Severity::Unverified && f.detail.contains("known to be wrong")),
        "{:#?}",
        v.findings
    );
}

#[tokio::test]
async fn contract_flags_and_activity() {
    let bs = blockscout("bs_accounts");
    assert!(bs.is_contract(ROUTER).await.unwrap());
    assert!(!bs.is_contract(EOA).await.unwrap());
    // 34 transactions: exact (tab counter at most 50).
    assert!(
        !bs.activity_at_least(EOA, Activity::Transactions, 1_000, 24_000_000)
            .await
            .unwrap()
    );
    // Millions, but Blockscout's counters say 262: counted row by row from the tip's block
    // (to 60 here, to keep the saved answers small; the check counts to 1,000).
    assert!(
        bs.activity_at_least(ROUTER, Activity::Transactions, 60, 26_560_000)
            .await
            .unwrap()
    );
}

/// A busy wallet of the Exchange 10 case: its counters cannot tell 10,000, its
/// Etherscan-compatible list answers row 10,000 alone.
#[tokio::test]
async fn busy_wallet_band_from_one_list_row() {
    let bs = blockscout("bs_band");
    assert!(
        bs.activity_at_least(BUSY, Activity::Transactions, 10_000, 26_567_000)
            .await
            .unwrap()
    );
}

#[tokio::test]
async fn transactions_it_does_not_index_are_unavailable_not_absent() {
    let bs = blockscout("bs_unknown");
    let e = bs
        .tx(&format!("0x{}", "12".repeat(32)), Some(20_000_000))
        .await
        .unwrap_err();
    assert!(matches!(e, ProviderError::Unavailable { .. }), "{e}");
}
