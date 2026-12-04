//! The account-chain verifier on a real recorded Tron trace (the 2025 Hamas donations golden
//! case) against real responses saved from the TronGrid node API and Tronscan: the untouched
//! record agrees, and wrong amounts, receivers, blocks, contract flags and incomplete
//! histories are caught, as are sources that disagree.
//!
//! Record missing responses once (live, one test at a time):
//! `CT_RECORD_FIXTURES=1 cargo test -p ct-verify --test account_verify -- --test-threads=1`

use std::path::PathBuf;
use std::sync::Arc;

use ct_providers::Transport;
use ct_trace::account::testing::AccountRecording;
use ct_verify::account::tron::{TronNode, Tronscan};
use ct_verify::account::{FactSource, verify_account_recording};
use ct_verify::{Severity, Verification};

mod common;
use common::{Altered, Fixtures};

const SEED: &str = "06c0bbde913f3e24d5ccdf4698c5ed04d6c2949c62badf0eae45523e7c820e23";
const TO_DEPOSIT: &str = "df052f6057d42ee4bae5a8ef1020e5e492da1a9f8efed22bf1c13e235fbd1582";
const DUST_TRX: &str = "f85492a78af5";
const DEPOSIT: &str = "TBqMnLpeUFNMtHvxRXfWnmejTUHGVjtQia";
const USDT: &str = "TR7NHqjeKQxGTCi8q8ZY4pL8otSzgjLj6t";

fn hamas() -> AccountRecording {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../ct-trace/tests/golden/account/hamas-2025-tron-binance.json");
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn sources(node: Arc<dyn Transport>, scan: Arc<dyn Transport>) -> (TronNode, Tronscan) {
    (
        TronNode::new(
            "api.trongrid.io (node API)",
            "https://api.trongrid.io",
            node,
        ),
        Tronscan::new(
            "apilist.tronscanapi.com",
            "https://apilist.tronscanapi.com",
            scan,
        ),
    )
}

async fn verify_with(rec: &AccountRecording, a: &TronNode, b: &Tronscan) -> Verification {
    let s: [&dyn FactSource; 2] = [a, b];
    verify_account_recording(rec, &s, 0, &mut |_| {}).await
}

async fn verify(rec: &AccountRecording) -> Verification {
    let f = Fixtures::open("tron_hamas");
    let (a, b) = sources(f.clone(), f);
    verify_with(rec, &a, &b).await
}

fn mismatch_on<'a>(v: &'a Verification, subject: &str) -> Vec<&'a str> {
    v.findings
        .iter()
        .filter(|f| f.severity == Severity::Mismatch && f.subject.starts_with(subject))
        .map(|f| f.detail.as_str())
        .collect()
}

fn page<'a>(
    rec: &'a mut AccountRecording,
    address: &str,
    token: &str,
) -> &'a mut ct_core::HistoryPage {
    rec.history.get_mut(&format!("{address}|{token}|")).unwrap()
}

#[tokio::test]
async fn the_recorded_trace_agrees_with_both_sources() {
    let v = verify(&hamas()).await;
    assert_eq!(v.count(Severity::Mismatch), 0, "{:#?}", v.findings);
    assert_eq!(v.count(Severity::Unverified), 0, "{:#?}", v.findings);
    assert_eq!(v.transactions.checked, 16);
    assert_eq!(v.transactions.agreed, 16);
    assert_eq!(v.addresses.agreed, 5);
    // Not every kind of fact is checked yet, so it does not pass.
    assert!(!v.gaps.is_empty() && !v.passed());
}

#[tokio::test]
async fn wrong_amounts_receivers_and_blocks_are_caught() {
    let mut rec = hamas();
    // The seed's amount, as the receiving address's history has it.
    let p = page(&mut rec, "TL192dbA29m2pyaug7m7gHCurzGbzFnLEx", USDT);
    p.transfers
        .iter_mut()
        .find(|t| t.tx_hash == SEED)
        .unwrap()
        .amount
        .raw += 1;
    // A dust payment of 1 sun credited to another address.
    let other = rec
        .history
        .keys()
        .find(|k| k.starts_with("TKmy"))
        .unwrap()
        .clone();
    let other_addr = other.split('|').next().unwrap().to_string();
    let p = page(&mut rec, DEPOSIT, "");
    let t = p
        .transfers
        .iter_mut()
        .find(|t| t.tx_hash.starts_with(DUST_TRX))
        .unwrap();
    t.to = ct_core::Address::parse(ct_core::Chain::Tron, &other_addr).unwrap();
    let dust = t.tx_hash.clone();
    // And a transfer placed in the wrong block, in both histories that hold it.
    for k in [DEPOSIT, "TL192dbA29m2pyaug7m7gHCurzGbzFnLEx"] {
        for t in page(&mut rec, k, USDT)
            .transfers
            .iter_mut()
            .filter(|t| t.tx_hash == TO_DEPOSIT)
        {
            t.block_height += 1;
        }
    }
    let v = verify(&rec).await;
    assert!(
        mismatch_on(&v, SEED)[0].contains("has no token"),
        "{:#?}",
        v.findings
    );
    assert!(!mismatch_on(&v, &dust).is_empty(), "{:#?}", v.findings);
    assert!(
        mismatch_on(&v, TO_DEPOSIT)[0].contains("block"),
        "{:#?}",
        v.findings
    );
}

#[tokio::test]
async fn a_history_missing_a_transfer_is_caught() {
    // The deposit address's own history loses the payment it received (the sender's history
    // still has it): replaying the deposit address would start without those funds.
    let mut rec = hamas();
    page(&mut rec, DEPOSIT, USDT)
        .transfers
        .retain(|t| t.tx_hash != TO_DEPOSIT);
    let v = verify(&rec).await;
    let wrong = mismatch_on(&v, TO_DEPOSIT).join(" | ");
    assert!(
        wrong.contains(&format!("the history of {DEPOSIT} read by the trace lacks")),
        "{wrong}"
    );
}

#[tokio::test]
async fn a_wrong_contract_flag_is_caught() {
    let mut rec = hamas();
    let a = rec.accounts.values_mut().find(|a| a.is_contract).unwrap();
    a.is_contract = false;
    let addr = a.address.to_string();
    let v = verify(&rec).await;
    assert_eq!(mismatch_on(&v, &addr).len(), 1, "{:#?}", v.findings);
}

#[tokio::test]
async fn sources_that_disagree_leave_it_unverified() {
    let f = Fixtures::open("tron_hamas");
    // Tronscan reports another amount for the seed transfer.
    let changed: Arc<dyn Transport> = Arc::new(Altered {
        inner: f.clone(),
        change: Box::new(|url: &str, body: String| {
            if url.contains(&format!("transaction-info?hash={SEED}")) {
                body.replace("\"43700504154\"", "\"43700504155\"")
            } else {
                body
            }
        }),
    });
    let (a, b) = sources(f.clone(), changed);
    let v = verify_with(&hamas(), &a, &b).await;
    let seed: Vec<_> = v.findings.iter().filter(|x| x.subject == SEED).collect();
    assert_eq!(seed.len(), 1, "{:#?}", v.findings);
    assert_eq!(seed[0].severity, Severity::Unverified);
    assert!(seed[0].detail.contains("disagree"), "{:#?}", seed);

    // The node serves a raw transaction that does not hash to its id: not trusted, and
    // Tronscan alone still confirms the seed.
    let bad_raw: Arc<dyn Transport> = Arc::new(Altered {
        inner: f.clone(),
        change: Box::new(|url: &str, body: String| {
            if url.contains(&format!("gettransactionbyid?value={SEED}")) {
                body.replacen("\"raw_data_hex\":\"0a", "\"raw_data_hex\":\"0b", 1)
            } else {
                body
            }
        }),
    });
    let (a, b) = sources(bad_raw, f);
    let v = verify_with(&hamas(), &a, &b).await;
    assert_eq!(v.count(Severity::Mismatch), 0, "{:#?}", v.findings);
    assert_eq!(v.transactions.agreed, 16, "{:#?}", v.findings);
}
