//! The account-chain verifier on Ethereum: a recent transaction as the trace's source
//! (Blockscout) reads it, checked against a public node; and 2019 data, which free public
//! nodes no longer hold, reported as not verified rather than wrong. Real responses saved.
//!
//! Record missing responses once (live, one test at a time):
//! `CT_RECORD_FIXTURES=1 cargo test -p ct-verify --test eth_verify -- --test-threads=1`

use std::path::PathBuf;
use std::sync::Arc;

use ct_providers::{AccountProvider, Blockscout, Transport};
use ct_trace::account::testing::AccountRecording;
use ct_verify::account::eth::EthRpc;
use ct_verify::account::{FactSource, verify_account_recording};
use ct_verify::{Severity, Verification};

mod common;
use common::Fixtures;

/// A DEX aggregator transaction of 2026-11-30 moving USDT between contracts.
const RECENT: &str = "0x0e079ea1b34168f377025ffefd47361e21a2f8af50eb66665057612fec0103d9";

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

async fn verify(rec: &AccountRecording, set: &str) -> Verification {
    let node = EthRpc::new(
        "ethereum-rpc.publicnode.com",
        "https://ethereum-rpc.publicnode.com",
        Fixtures::open(set),
    );
    let s: [&dyn FactSource; 1] = [&node];
    verify_account_recording(rec, &s, 0, &mut |_| {}).await
}

fn findings(v: &Verification, severity: Severity) -> Vec<&str> {
    v.findings
        .iter()
        .filter(|f| f.severity == severity)
        .map(|f| f.detail.as_str())
        .collect()
}

#[tokio::test]
async fn a_recent_transaction_agrees_with_the_node() {
    let rec = recent().await;
    let t = &rec.txs[RECENT];
    assert!(t.transfers.len() >= 3, "{:#?}", t.transfers);
    let v = verify(&rec, "eth_recent").await;
    // Its block, fee, sender and every token transfer agree; an internal transfer (ether
    // unwrapped from WETH) is something a node without traces cannot see, so the
    // transaction stays not verified instead of passing on what was seen.
    assert_eq!(v.count(Severity::Mismatch), 0, "{:#?}", v.findings);
    let unverified = findings(&v, Severity::Unverified);
    assert_eq!(unverified.len(), 1, "{:#?}", v.findings);
    assert!(unverified[0].contains("internal"), "{unverified:?}");
    // Without its internal transfers, the rest is agreed.
    let mut rec = rec;
    rec.txs
        .get_mut(RECENT)
        .unwrap()
        .transfers
        .retain(|x| x.kind != ct_core::TransferKind::Internal);
    let v = verify(&rec, "eth_recent").await;
    assert_eq!(v.transactions.agreed, 1, "{:#?}", v.findings);
}

#[tokio::test]
async fn wrong_token_amount_fee_and_block_are_caught() {
    let mut rec = recent().await;
    let t = rec.txs.get_mut(RECENT).unwrap();
    let k = t
        .transfers
        .iter()
        .position(|x| x.kind == ct_core::TransferKind::Token)
        .unwrap();
    t.transfers[k].amount.raw += 1;
    t.fee += 1;
    t.block.as_mut().unwrap().height += 1;
    let v = verify(&rec, "eth_recent").await;
    let wrong = findings(&v, Severity::Mismatch).join(" | ");
    assert!(wrong.contains("has no token"), "{wrong}");
    assert!(wrong.contains("fee"), "{wrong}");
    assert!(wrong.contains("block"), "{wrong}");
}

#[tokio::test]
async fn old_data_beyond_the_nodes_history_is_not_verified_not_wrong() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../ct-trace/tests/golden/account/exchange3-2019-eth-yee.json");
    let rec: AccountRecording =
        serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let v = verify(&rec, "eth_2019").await;
    assert_eq!(v.count(Severity::Mismatch), 0, "{:#?}", v.findings);
    assert_eq!(
        v.transactions.unverified, v.transactions.checked,
        "{:#?}",
        v.findings
    );
    assert!(
        findings(&v, Severity::Unverified)[0].contains("pruned"),
        "{:#?}",
        v.findings
    );
}
