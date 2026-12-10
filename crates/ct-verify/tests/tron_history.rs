//! Whole histories (Tronscan's lists) and activity counts (TronGrid's lists) on the 2025
//! Hamas donations golden case, against real responses: the recorded histories are whole,
//! a transfer a history lacks is caught, and the counts match what both indexes list.
//!
//! Record missing responses once (live, one test at a time):
//! `CT_RECORD_FIXTURES=1 cargo test -p ct-verify --test tron_history -- --test-threads=1`
//!
//! Answers the transaction checks need are read from `tron_hamas` (account_verify's set);
//! the lists and counts are saved in `tron_hist_*`.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use async_trait::async_trait;
use ct_core::{AccountSummary, Address, Chain, TransferKind};
use ct_providers::Transport;
use ct_trace::account::testing::AccountRecording;
use ct_verify::account::tron::{TronNode, Tronscan};
use ct_verify::account::{Activity, FactSource, ListedFee, Move, Span, verify_account_recording};
use ct_verify::{Severity, Verification};

mod common;
use common::Fixtures;

const TO_DEPOSIT: &str = "df052f6057d42ee4bae5a8ef1020e5e492da1a9f8efed22bf1c13e235fbd1582";
const SENDER: &str = "TL192dbA29m2pyaug7m7gHCurzGbzFnLEx";
const USDT: &str = "TR7NHqjeKQxGTCi8q8ZY4pL8otSzgjLj6t";
/// The highest block the recording holds (it has no tip): the checks stop there.
const TOP: u64 = 71_413_650;
/// Busy wallets of the recording (an exchange's hot wallet and a contract): their counts
/// take 10,000 rows of each list (about 100 requests, tens of megabytes), too much to save;
/// `ct-cli tron verify` checks them live.
const BUSY: [&str; 2] = [
    "TDqSquXBgUCLYvYC4XZgrprLK589dkhSCf",
    "TPwezUWpEGmFBENNWJHwXHRG1D2NCEEt5s",
];

fn hamas() -> AccountRecording {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/recording_hamas_trongrid.json");
    let mut rec: AccountRecording =
        serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    for b in BUSY {
        assert!(rec.accounts.remove(b).is_some());
    }
    rec
}

/// Saved answers of another set first (read only), then this one's.
struct Layered {
    first: BTreeMap<String, String>,
    then: Arc<Fixtures>,
}

impl Layered {
    fn open(first: &str, then: &str) -> Arc<Self> {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures")
            .join(format!("{first}.json"));
        Arc::new(Layered {
            first: serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap(),
            then: Fixtures::open(then),
        })
    }
}

#[async_trait]
impl Transport for Layered {
    async fn get_text(&self, source_name: &str, url: &str) -> ct_providers::Result<String> {
        match self.first.get(url) {
            Some(b) if b != "NOT FOUND" => Ok(b.clone()),
            _ => self.then.get_text(source_name, url).await,
        }
    }
}

fn node(t: Arc<dyn Transport>) -> TronNode {
    TronNode::new("api.trongrid.io (node API)", "https://api.trongrid.io", t).with_lists()
}

fn scan(t: Arc<dyn Transport>) -> Tronscan {
    Tronscan::new(
        "apilist.tronscanapi.com",
        "https://apilist.tronscanapi.com",
        t,
    )
    .with_lists("https://api.trongrid.io")
}

async fn verify(rec: &AccountRecording) -> Verification {
    let t = Layered::open("tron_hamas", "tron_hist_hamas");
    let (a, b) = (node(t.clone()), scan(t));
    let s: [&dyn FactSource; 2] = [&a, &b];
    verify_account_recording(rec, &s, 0, &mut |_| {}).await
}

#[tokio::test]
async fn the_recorded_histories_are_whole_and_the_counts_agree() {
    let rec = hamas();
    let v = verify(&rec).await;
    assert_eq!(v.count(Severity::Mismatch), 0, "{:#?}", v.findings);
    assert_eq!(v.count(Severity::Unverified), 0, "{:#?}", v.findings);
    // Three USDT histories and two TRX ones, each listed whole by Tronscan.
    assert_eq!(v.histories.checked, 5);
    assert_eq!(v.histories.agreed, 5);
    assert_eq!(v.addresses.checked, 3);
    assert_eq!(v.addresses.agreed, 3);
    assert_eq!(v.transactions.agreed, 16);
    // Only the missing tip is left.
    assert_eq!(v.gaps.len(), 1, "{:?}", v.gaps);
    assert!(v.gaps[0].contains("no chain tip"), "{:?}", v.gaps);
}

#[tokio::test]
async fn a_transfer_a_history_lacks_is_wrong() {
    // The sender's USDT history loses its payment to the deposit address; the deposit
    // address's history still holds it, so the transaction is still checked.
    let mut rec = hamas();
    let page = rec.history.get_mut(&format!("{SENDER}|{USDT}|")).unwrap();
    let before = page.transfers.len();
    page.transfers.retain(|t| t.tx_hash != TO_DEPOSIT);
    assert_eq!(page.transfers.len(), before - 1);
    let v = verify(&rec).await;
    assert_eq!(v.histories.mismatched, 1, "{:#?}", v.findings);
    // (The transaction's own check also finds that history short of it.)
    let f: Vec<_> = v
        .findings
        .iter()
        .filter(|f| f.severity == Severity::Mismatch && f.subject == SENDER)
        .collect();
    assert_eq!(f.len(), 1, "{:#?}", v.findings);
    assert!(
        f[0].detail.contains("lacks") && f[0].detail.contains(TO_DEPOSIT),
        "{}",
        f[0].detail
    );
}

#[tokio::test]
async fn counts_match_both_indexes_at_the_boundary() {
    // Up to block 71,413,650 the sender took part in 17 transactions (14 in TronGrid's
    // transaction list, 3 more where it only received USDT) and 6 TRC-20 transfers: the
    // same numbers Tronscan's transaction and transfer lists give for that time. Small
    // pages, so the lists are read over several.
    let n = node(Fixtures::open("tron_hist_counts")).with_page_size(5);
    let at_least = |kind, k| n.activity_at_least(SENDER, kind, k, TOP);
    assert!(at_least(Activity::Transactions, 17).await.unwrap());
    assert!(!at_least(Activity::Transactions, 18).await.unwrap());
    assert!(at_least(Activity::TokenTransfers, 6).await.unwrap());
    assert!(!at_least(Activity::TokenTransfers, 7).await.unwrap());
}

fn one_account(tx_count: u64, token_transfer_count: u64) -> AccountRecording {
    let mut rec = AccountRecording {
        chain: Some(Chain::Tron),
        tip_height: Some(TOP),
        ..Default::default()
    };
    rec.accounts.insert(
        SENDER.into(),
        AccountSummary {
            address: Address::parse(Chain::Tron, SENDER).unwrap(),
            is_contract: false,
            contract_name: None,
            contract_name_source: None,
            code_hash: None,
            tx_count,
            token_transfer_count,
            tx_count_at_least: false,
            token_transfer_count_at_least: false,
            balance: 0,
            first_seen: None,
            last_seen: None,
        },
    );
    rec
}

#[tokio::test]
async fn a_busy_wallet_band_the_counts_do_not_support_is_not_verified() {
    let t = Fixtures::open("tron_hist_counts");
    let a = node(t);
    let s: [&dyn FactSource; 1] = [&a];
    // As recorded (Tronscan's counts, taken later): not busy, as TronGrid counts too.
    let v = verify_account_recording(&one_account(24, 8), &s, 0, &mut |_| {}).await;
    assert_eq!(v.addresses.agreed, 1, "{:#?}", v.findings);
    // Recorded as busy: TronGrid lists far fewer.
    let v = verify_account_recording(&one_account(1_500, 8), &s, 0, &mut |_| {}).await;
    assert_eq!(v.addresses.unverified, 1, "{:#?}", v.findings);
    assert!(
        v.findings[0].detail.contains("busy wallet, Medium"),
        "{:#?}",
        v.findings
    );
}

#[tokio::test]
async fn older_rows_take_their_fee_from_the_node() {
    // Tronscan's rows of 2021 and before carry a fee's parts but not its total: the fee is
    // the node's (here energy burned for a USDT payment; the node leaves zero fees out).
    const PAYER: &str = "TXLJetYFzdaeVs9pEUnVysUxtHpq9HVz45";
    const PAYMENT: &str = "21f7ea0a5d9f149d6ba510e3429a4cb684db71faca98ae5e5bf972e6228c6316";
    let s = scan(Fixtures::open("tron_hist_old_fees"));
    let span = Span {
        from_block: 29_525_131,
        to_block: 29_525_131,
        from_time: None,
        to_time: None,
    };
    let h = s.history(PAYER, None, span).await.unwrap();
    assert_eq!(
        h.fees,
        vec![ListedFee {
            tx_hash: PAYMENT.into(),
            block: 29_525_131,
            amount: 2_048_340,
        }]
    );
}

#[tokio::test]
async fn transfers_from_before_contract_results_executed() {
    // June 2018: the node's result holds only the fee, no contract result. A TRX transfer in
    // a block executed (Tronscan, which records the result, says so too).
    const EARLY: &str = "00b43c3a766b35c2e72fd5c695b46fb8de3f6b271b090cb61ba6ca5b585cb9ec";
    let n = node(Fixtures::open("tron_early"));
    let t = n.tx(EARLY, None).await.unwrap().unwrap();
    assert!(t.success);
    assert_eq!(t.block_height, 40_529);
    assert_eq!(
        t.moves,
        vec![Move {
            kind: TransferKind::Native,
            from: "TBA6CypYJizwA9XdC7Ubgc5F1bxrQ7SqPt".into(),
            to: "TJZA9568grrnpu3JRb2FCtcboHCYhDHkhq".into(),
            token: None,
            amount: 23_648_900_000,
        }]
    );
}

#[tokio::test]
async fn transfers_in_blocks_without_results_executed() {
    // June 2019: two block producers wrote no results. Tronscan's list says DEFAULT (its
    // transaction page SUCCESS); the node gives `ret: [{}]`. The 93 TRX are the account's first
    // movement, and it sent 92.9 TRX on: both are in its history, as both sources read them.
    const JUNE: &str = "c8191d350a6a4e2795803042bc9439dce759c84db87f0be1159241ab06e168f8";
    const TO: &str = "THveZzpunqVpyp6JRzXozV1oHV28yxY28b";
    let t = Fixtures::open("tron_june2019");
    let n = node(t.clone());
    let tx = n.tx(JUNE, None).await.unwrap().unwrap();
    assert!(tx.success);
    assert_eq!(tx.moves.len(), 1);
    assert_eq!(tx.moves[0].amount, 93_000_000);
    let span = Span {
        from_block: 10_420_080,
        to_block: 10_420_106,
        from_time: None,
        to_time: None,
    };
    let h = scan(t).history(TO, None, span).await.unwrap();
    let amounts: Vec<u128> = h.moves.iter().map(|m| m.m.amount).collect();
    assert!(amounts.contains(&93_000_000), "{amounts:?}");
    assert!(amounts.contains(&92_900_000), "{amounts:?}");
}
