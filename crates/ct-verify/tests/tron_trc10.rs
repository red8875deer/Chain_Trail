//! TRX paid for a TRC-10 token at its sale (a transfer to the issuer) and TRX through a
//! Bancor exchange (stated, its other side not an address), ADR-0039: the pages the reader
//! made of them (copied from `ct-providers`' TronGrid tests, `participate` and `exchange`)
//! checked against TronGrid's node and Tronscan's lists, on real responses. A stated movement
//! the chain does not hold, or one the history lacks, is wrong.
//!
//! Record missing responses once (live, one test at a time):
//! `CT_RECORD_FIXTURES=1 cargo test -p ct-verify --test tron_trc10 -- --test-threads=1`

use std::sync::Arc;

use ct_core::HistoryPage;
use ct_providers::Transport;
use ct_trace::account::testing::AccountRecording;
use ct_verify::account::FactSource;
use ct_verify::account::tron::{TronNode, Tronscan};
use ct_verify::account::verify_account_recording;
use ct_verify::{Severity, Verification};

mod common;
use common::Fixtures;

const EXCHANGER: &str = "TYMmLJeReBpsGT1nA51LkjJf3ipP9JD2ej";
const BUYER: &str = "TDJwXv5WrJ2aNFXtQGWJNZ2Dw6BPdatSgr";
const BUY_TRX_TX: &str = "1c071048ecac8168232a6dcac2786a9cb1ad9aaf480d361cc0863c8685839dd2";
const PARTICIPATE_TX: &str = "d3a71f4c31b2401371fd1d3204136374e4bc0d1471fde1502764ddfe49a6aa19";

/// Receives 0.000112 TRX for a token (the amount from the transaction info, the pair from the
/// exchange), then sells 0.000119 TRX (the amount the contract names). One page of one history:
/// pages of one history are checked as one window, from the first to the last block they hold.
const BUY_THEN_SELL: &str = r#"{"transfers":[],"fees":[],"next":"tg1:a:1542030799","unaddressed":[{"tx_hash":"1c071048ecac8168232a6dcac2786a9cb1ad9aaf480d361cc0863c8685839dd2","block_height":4025758,"time":1542029637,"inflow":true,"amount":"112","via":"Bancor exchange 1"},{"tx_hash":"b45441b925d3b2cb7eb9115dc333a3a01f6b72980db67448134d8abec906ea7b","block_height":4026145,"time":1542030798,"inflow":false,"amount":"119","via":"Bancor exchange 1"}]}"#;
/// Pays 1 TRX for SEED to its issuer, later receives 9 TRX.
const PARTICIPATES: &str = r#"{"transfers":[{"tx_hash":"d3a71f4c31b2401371fd1d3204136374e4bc0d1471fde1502764ddfe49a6aa19","index":0,"block_height":43525,"tx_index":0,"time":1530022149,"from":{"chain":"tron","value":"TDJwXv5WrJ2aNFXtQGWJNZ2Dw6BPdatSgr"},"to":{"chain":"tron","value":"TGzz8gjYiYRqpfmDwnLxfgPuLVNmpCswVp"},"asset":{"chain":"tron","symbol":"TRX","decimals":6,"contract":null},"amount":{"raw":1000000,"decimals":6},"kind":"native"},{"tx_hash":"b7afaeff13273796b536bd1bc7bddd1a093e4aa1e525714f968adc261914e9fc","index":0,"block_height":454317,"tx_index":0,"time":1531254951,"from":{"chain":"tron","value":"TAUN6FwrnwwmaEqYcckffC7wYmbaS6cBiX"},"to":{"chain":"tron","value":"TDJwXv5WrJ2aNFXtQGWJNZ2Dw6BPdatSgr"},"asset":{"chain":"tron","symbol":"TRX","decimals":6,"contract":null},"amount":{"raw":9000000,"decimals":6},"kind":"native"}],"fees":[],"next":"tg1:a:1531254952"}"#;

fn page(json: &str) -> HistoryPage {
    serde_json::from_str(json).unwrap()
}

fn recording() -> AccountRecording {
    let mut rec = AccountRecording {
        chain: Some(ct_core::Chain::Tron),
        tip_height: Some(80_000_000),
        history_source: Some("api.trongrid.io".into()),
        tx_source: Some("api.trongrid.io".into()),
        ..Default::default()
    };
    rec.history.insert(
        format!("{EXCHANGER}||tg1:a:1542029637"),
        page(BUY_THEN_SELL),
    );
    rec.history
        .insert(format!("{BUYER}||tg1:a:1530022149"), page(PARTICIPATES));
    rec
}

async fn verify(rec: &AccountRecording) -> Verification {
    let t: Arc<dyn Transport> = Fixtures::open("tron_trc10");
    let node = TronNode::new(
        "api.trongrid.io (node API)",
        "https://api.trongrid.io",
        t.clone(),
    );
    let scan = Tronscan::new(
        "apilist.tronscanapi.com",
        "https://apilist.tronscanapi.com",
        t,
    )
    .with_lists("https://api.trongrid.io");
    let s: [&dyn FactSource; 2] = [&node, &scan];
    verify_account_recording(rec, &s, 0, &mut |_| {}).await
}

#[tokio::test]
async fn sales_and_exchanges_read_from_the_chain_are_confirmed() {
    let v = verify(&recording()).await;
    assert_eq!(v.count(Severity::Mismatch), 0, "{:#?}", v.findings);
    assert_eq!(v.count(Severity::Unverified), 0, "{:#?}", v.findings);
    // Two exchange transactions, the sale and the 9 TRX: each confirmed.
    assert_eq!(v.transactions.checked, 4, "{:#?}", v.findings);
    assert_eq!(v.transactions.agreed, 4, "{:#?}", v.findings);
    // Each window listed whole by Tronscan, every exchange in it stated.
    assert_eq!(v.histories.checked, 2, "{:#?}", v.findings);
    assert_eq!(v.histories.agreed, 2, "{:#?}", v.findings);
}

#[tokio::test]
async fn a_wrong_amount_through_an_exchange_is_caught() {
    let mut rec = recording();
    let p = rec
        .history
        .get_mut(&format!("{EXCHANGER}||tg1:a:1542029637"))
        .unwrap();
    p.unaddressed[0].amount = 113;
    let v = verify(&rec).await;
    let f = v
        .findings
        .iter()
        .find(|f| f.subject == BUY_TRX_TX && f.severity == Severity::Mismatch)
        .unwrap_or_else(|| panic!("{:#?}", v.findings));
    assert!(
        f.detail.contains("states 113 of the native coin"),
        "{}",
        f.detail
    );
    assert!(
        f.detail.contains("lacks 112 of the native coin"),
        "{}",
        f.detail
    );
}

#[tokio::test]
async fn an_exchange_the_history_lacks_is_caught() {
    // Read to the tip at its second exchange: Tronscan lists it, the history does not.
    let mut rec = recording();
    rec.tip_height = Some(4_026_145);
    let p = rec
        .history
        .get_mut(&format!("{EXCHANGER}||tg1:a:1542029637"))
        .unwrap();
    p.unaddressed.truncate(1);
    p.next = None;
    let v = verify(&rec).await;
    assert!(
        v.findings.iter().any(|f| f.severity == Severity::Mismatch
            && f.detail.contains("lacks: 119 of the native coin from")
            && f.detail.contains("confirmed in the transaction")),
        "{:#?}",
        v.findings
    );
}

#[tokio::test]
async fn a_sale_paid_to_someone_else_is_caught() {
    let mut rec = recording();
    let p = rec
        .history
        .get_mut(&format!("{BUYER}||tg1:a:1530022149"))
        .unwrap();
    p.transfers[0].to = ct_core::Address::parse(ct_core::Chain::Tron, EXCHANGER).unwrap();
    let v = verify(&rec).await;
    assert!(
        v.findings
            .iter()
            .any(|f| f.subject == PARTICIPATE_TX && f.severity == Severity::Mismatch),
        "{:#?}",
        v.findings
    );
}
