//! Etherscan as the full-history Ethereum source, on its real answers saved for a recent
//! transaction and for the 2019 Exchange 3 golden case (`fixtures/etherscan_*.json`, filed
//! under the URL with the key replaced by `<key>`: no key is ever saved), and its real
//! refusal of an unknown key (`fixtures/etherscan_bad_key.json`).
//!
//! Record missing answers once with a real key (one test at a time):
//! `CT_ETHERSCAN_KEY=… CT_RECORD_FIXTURES=1 cargo test -p ct-verify --test etherscan_verify -- --test-threads=1`
//! Live check: `CT_ETHERSCAN_KEY=… cargo test -p ct-verify --test etherscan_verify -- --ignored`.

use std::sync::Arc;

use async_trait::async_trait;
use ct_providers::{AccountProvider, Blockscout, ProviderError, Transport};
use ct_trace::account::testing::AccountRecording;
use ct_verify::account::eth::EthRpc;
use ct_verify::account::{FactSource, verify_account_recording};
use ct_verify::{Severity, Verification};

mod common;
use common::{Fixtures, Redacted};

const RECENT: &str = "0x0e079ea1b34168f377025ffefd47361e21a2f8af50eb66665057612fec0103d9";
const BASE: &str = "https://api.etherscan.io/v2/api";
/// Not a real key: the right shape, so a leak would be visible.
const KEY: &str = "TESTKEYTESTKEYTESTKEYTESTKEYTESTKE";

/// Etherscan on saved real answers (a real key only to record missing ones).
fn etherscan(set: &str) -> EthRpc {
    let key = std::env::var("CT_ETHERSCAN_KEY").unwrap_or_else(|_| KEY.to_string());
    let t = Redacted {
        inner: Fixtures::open(set),
        secret: key.clone(),
    };
    EthRpc::etherscan_with(BASE, key, Arc::new(t))
}

async fn recent() -> AccountRecording {
    let f: Arc<dyn Transport> = Fixtures::open("eth_recent");
    let blockscout =
        Blockscout::with_transport("eth.blockscout.com", "https://eth.blockscout.com", f);
    let t = blockscout.tx(RECENT).await.unwrap();
    let mut rec = AccountRecording {
        chain: Some(ct_core::Chain::Ethereum),
        ..Default::default()
    };
    rec.txs.insert(t.hash.clone(), t);
    rec
}

async fn verify(rec: &AccountRecording, transport: Arc<dyn Transport>) -> Verification {
    let es = EthRpc::etherscan_with(BASE, KEY, transport);
    let s: [&dyn FactSource; 1] = [&es];
    verify_account_recording(rec, &s, 0, &mut |_| {}).await
}

#[tokio::test]
async fn etherscan_sees_internal_transfers_too() {
    // The public node left the internal transfers not verified; Etherscan confirms them, and
    // every other fact.
    let es = etherscan("etherscan_recent");
    let s: [&dyn FactSource; 1] = [&es];
    let v = verify_account_recording(&recent().await, &s, 0, &mut |_| {}).await;
    assert_eq!(v.count(Severity::Mismatch), 0, "{:#?}", v.findings);
    assert_eq!(v.count(Severity::Unverified), 0, "{:#?}", v.findings);
    assert_eq!(v.transactions.agreed, 1);
}

#[tokio::test]
async fn a_wrong_internal_transfer_is_caught() {
    let mut rec = recent().await;
    let t = rec.txs.get_mut(RECENT).unwrap();
    let k = t
        .transfers
        .iter()
        .position(|x| x.kind == ct_core::TransferKind::Internal)
        .unwrap();
    t.transfers[k].amount.raw -= 1;
    let es = etherscan("etherscan_recent");
    let s: [&dyn FactSource; 1] = [&es];
    let v = verify_account_recording(&rec, &s, 0, &mut |_| {}).await;
    assert_eq!(v.count(Severity::Mismatch), 1, "{:#?}", v.findings);
    assert!(
        v.findings[0].detail.contains("has no internal"),
        "{:#?}",
        v.findings
    );
}

#[tokio::test]
async fn old_data_is_checked_in_full() {
    // 2019: beyond any free public node's history, within Etherscan's.
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../ct-trace/tests/golden/account/exchange3-2019-eth-yee.json"
    );
    let mut rec: AccountRecording =
        serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let es = etherscan("etherscan_2019");
    let s: [&dyn FactSource; 1] = [&es];
    let v = verify_account_recording(&rec, &s, 0, &mut |_| {}).await;
    assert_eq!(v.count(Severity::Mismatch), 0, "{:#?}", v.findings);
    assert_eq!(v.count(Severity::Unverified), 0, "{:#?}", v.findings);
    assert_eq!(v.transactions.agreed, v.transactions.checked);
    // A changed amount in the trace's data is caught on old data too.
    let page = rec.history.values_mut().next().unwrap();
    page.transfers[0].amount.raw += 1;
    let v = verify_account_recording(&rec, &s, 0, &mut |_| {}).await;
    assert!(v.count(Severity::Mismatch) >= 1, "{:#?}", v.findings);
}

#[tokio::test]
async fn a_bad_key_is_reported_and_never_shown() {
    // Etherscan's real answer to a key it does not know.
    let f = Fixtures::open("etherscan_bad_key");
    let v = verify(&recent().await, f).await;
    assert_eq!(v.count(Severity::Mismatch), 0);
    assert_eq!(v.transactions.unverified, 1, "{:#?}", v.findings);
    let text = serde_json::to_string(&v).unwrap();
    assert!(text.contains("Invalid API Key"), "{text}");
    assert!(!text.contains(KEY), "the key leaked: {text}");

    // A transport error naming the URL does not leak it either.
    struct Failing;
    #[async_trait]
    impl Transport for Failing {
        async fn get_text(&self, _: &str, url: &str) -> ct_providers::Result<String> {
            Err(ProviderError::NotFound(url.to_string()))
        }
    }
    let v = verify(&recent().await, Arc::new(Failing)).await;
    let text = serde_json::to_string(&v).unwrap();
    assert!(text.contains("<key>"), "{text}");
    assert!(!text.contains(KEY), "the key leaked: {text}");
}

#[tokio::test]
#[ignore = "live: needs CT_ETHERSCAN_KEY"]
async fn live_with_a_real_key() {
    let key = std::env::var("CT_ETHERSCAN_KEY").expect("set CT_ETHERSCAN_KEY");
    let http = ct_providers::default_http_client().unwrap();
    let es = EthRpc::etherscan(key, http);
    // A 2019 transfer (the Exchange 3 golden case): beyond any free node's history.
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../ct-trace/tests/golden/account/exchange3-2019-eth-yee.json"
    );
    let rec: AccountRecording =
        serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let s: [&dyn FactSource; 1] = [&es];
    let v = verify_account_recording(&rec, &s, 0, &mut |_| {}).await;
    assert_eq!(v.count(Severity::Mismatch), 0, "{:#?}", v.findings);
    assert_eq!(v.count(Severity::Unverified), 0, "{:#?}", v.findings);
}
