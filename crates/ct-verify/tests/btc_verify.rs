//! The verifier on a real recorded trace (the Colonial Pipeline golden case) against real
//! responses saved from mempool.space and blockstream.info: it proves the untouched record,
//! and catches every kind of wrong fact planted in it, and sources that misbehave.
//!
//! Record missing responses once (live, one test at a time so the file is written in turn):
//! `CT_RECORD_FIXTURES=1 cargo test -p ct-verify --test btc_verify -- --test-threads=1`

use std::path::PathBuf;
use std::sync::Arc;

use ct_core::{Address, AddressSummary, Chain};
use ct_providers::Transport;
use ct_trace::testing::Recording;
use ct_verify::btc::{EsploraProofs, ProofSource, verify_recording};
use ct_verify::{Severity, Verification};

mod common;
use common::{Altered, Fixtures};

fn colonial() -> Recording {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../ct-trace/tests/golden/colonial-pipeline-2021.json");
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

const SEED: &str = "fc78327d4e46dac01dc313067b1ac7f274cdb3a07ea9f28f6f71473145f1b264";
const SEIZURE: &str = "8fe2131dd4b4be77034c3af4928415c2daffed950572d270d5e9dd1aa6b71088";
const HOP_1: &str = "0677781a5079eae8e5cbd5e6d9dcc5c02da45351a3638b85c88e5e3ecdc105a7";

fn sources(t: Arc<dyn Transport>, u: Arc<dyn Transport>) -> (EsploraProofs, EsploraProofs) {
    (
        EsploraProofs::new("mempool.space", "https://mempool.space/api", t),
        EsploraProofs::new("blockstream.info", "https://blockstream.info/api", u),
    )
}

async fn verify_with(
    rec: &Recording,
    tip: Option<u64>,
    a: &EsploraProofs,
    b: &EsploraProofs,
) -> Verification {
    let s: [&dyn ProofSource; 2] = [a, b];
    verify_recording(rec, tip, &s, 0, &mut |_| {}).await
}

async fn verify(rec: &Recording, tip: Option<u64>) -> Verification {
    let f = Fixtures::open("colonial");
    let (a, b) = sources(f.clone(), f);
    verify_with(rec, tip, &a, &b).await
}

fn mismatch_on<'a>(v: &'a Verification, subject: &str) -> Vec<&'a str> {
    v.findings
        .iter()
        .filter(|f| f.severity == Severity::Mismatch && f.subject.starts_with(subject))
        .map(|f| f.detail.as_str())
        .collect()
}

#[tokio::test]
async fn the_recorded_trace_is_proved() {
    let v = verify(&colonial(), None).await;
    assert!(v.passed(), "{:#?}", v.findings);
    assert_eq!(v.transactions.checked, 6);
    assert_eq!(v.transactions.proved, 6);
    assert_eq!(v.spends.checked, 9);
    assert_eq!(v.spends.mismatched, 0);
    assert!(v.spends.proved >= 5, "{:?}", v.spends);
}

#[tokio::test]
async fn changed_amounts_addresses_and_fees_are_caught() {
    let mut rec = colonial();
    let t = rec.txs.get_mut(HOP_1).unwrap();
    t.outputs[0].value += 1;
    t.inputs[1].value -= 1;
    t.fee += 7;
    let elsewhere = rec.txs[SEED].outputs[1].address.clone();
    let t = rec.txs.get_mut(HOP_1).unwrap();
    t.outputs[1].address = elsewhere;
    let v = verify(&rec, None).await;
    assert!(!v.passed());
    let wrong = mismatch_on(&v, HOP_1).join(" | ");
    assert!(wrong.contains("output 0:"), "{wrong}");
    assert!(wrong.contains("input 1:"), "{wrong}");
    assert!(wrong.contains("fee"), "{wrong}");
    assert!(wrong.contains("output 1: address"), "{wrong}");
    assert_eq!(v.transactions.mismatched, 1);
}

#[tokio::test]
async fn a_changed_block_is_caught() {
    let mut rec = colonial();
    rec.txs.get_mut(SEED).unwrap().block.as_mut().unwrap().time += 600;
    let b = rec.txs.get_mut(SEIZURE).unwrap().block.as_mut().unwrap();
    b.height += 1;
    let v = verify(&rec, None).await;
    assert!(
        mismatch_on(&v, SEED)[0].contains("block"),
        "{:#?}",
        v.findings
    );
    assert!(!mismatch_on(&v, SEIZURE).is_empty(), "{:#?}", v.findings);
}

#[tokio::test]
async fn wrong_spends_are_caught() {
    let mut rec = colonial();
    // Spent in block 682,787: called unspent by a trace whose data reaches block 705,969.
    let s = &mut rec.outspends.get_mut(HOP_1).unwrap()[0];
    s.spent = false;
    s.spending_txid = None;
    s.spending_vin = None;
    s.block = None;
    // And another output said to be spent by a different transaction.
    rec.outspends.get_mut(HOP_1).unwrap()[1].spending_txid = Some(SEED.to_string());
    let v = verify(&rec, None).await;
    assert!(
        mismatch_on(&v, &format!("{HOP_1}:0"))[0].contains("before"),
        "{:#?}",
        v.findings
    );
    assert!(
        mismatch_on(&v, &format!("{HOP_1}:1"))[0].contains("spent by"),
        "{:#?}",
        v.findings
    );
    // With the tip recorded after the spend instead, it is a note: spent since.
    let mut rec = colonial();
    let s = &mut rec.outspends.get_mut(HOP_1).unwrap()[0];
    s.spent = false;
    s.spending_txid = None;
    s.spending_vin = None;
    s.block = None;
    let v = verify(&rec, Some(682_700)).await;
    assert!(v.passed(), "{:#?}", v.findings);
    assert_eq!(v.count(Severity::Note), 1);
}

#[tokio::test]
async fn inflated_activity_counts_are_caught() {
    let mut rec = colonial();
    let addr: Address = rec.txs[SEIZURE].outputs[0].address.clone().unwrap();
    let mut s = AddressSummary {
        address: addr.clone(),
        tx_count: 1,
        received_outputs: 1,
        received: 0,
        spent_outputs: 0,
        spent: 0,
        unconfirmed_tx_count: 0,
        unconfirmed_delta: 0,
    };
    rec.summaries.insert(addr.as_str().to_string(), s.clone());
    let v = verify(&rec, None).await;
    assert_eq!(v.addresses.agreed, 1, "{:#?}", v.findings);
    s.tx_count = 1_000_000;
    rec.summaries.insert(addr.as_str().to_string(), s);
    let v = verify(&rec, None).await;
    assert_eq!(v.addresses.mismatched, 1, "{:#?}", v.findings);
    assert_eq!(addr.chain(), Chain::Bitcoin);
}

#[tokio::test]
async fn a_source_serving_altered_bytes_is_not_trusted() {
    let f = Fixtures::open("colonial");
    // mempool.space serves a changed byte in the seed transaction: its hash no longer
    // matches, so blockstream.info's bytes are used and the trace is still proved.
    let flip = |url: &str, body: String| {
        if url.ends_with(&format!("/tx/{SEED}/hex")) {
            let mut b = body.into_bytes();
            b[100] = if b[100] == b'0' { b'1' } else { b'0' };
            String::from_utf8(b).unwrap()
        } else {
            body
        }
    };
    let bad: Arc<dyn Transport> = Arc::new(Altered {
        inner: f.clone(),
        change: Box::new(flip),
    });
    let (a, b) = sources(bad.clone(), f.clone());
    let v = verify_with(&colonial(), None, &a, &b).await;
    assert!(v.passed(), "{:#?}", v.findings);
    // Both sources altered: nothing proves the seed transaction, so it is not verified, nor
    // the next transaction, whose input it funds. Neither is called wrong: the data is not.
    let (a, b) = sources(bad.clone(), bad);
    let v = verify_with(&colonial(), None, &a, &b).await;
    assert!(!v.passed());
    let unverified: Vec<&str> = v
        .findings
        .iter()
        .filter(|f| f.severity == Severity::Unverified)
        .map(|f| f.subject.as_str())
        .collect();
    assert_eq!(unverified, [HOP_1, SEED], "{:#?}", v.findings);
    assert_eq!(v.count(Severity::Mismatch), 0);
}

#[tokio::test]
async fn sources_naming_different_blocks_leave_it_unverified() {
    let f = Fixtures::open("colonial");
    let other = |url: &str, body: String| {
        if url.ends_with("/block-height/682603") {
            "0000000000000000000000000000000000000000000000000000000000000001".into()
        } else {
            body
        }
    };
    let lagging: Arc<dyn Transport> = Arc::new(Altered {
        inner: f.clone(),
        change: Box::new(other),
    });
    let (a, b) = sources(f, lagging);
    let v = verify_with(&colonial(), None, &a, &b).await;
    assert_eq!(v.transactions.unverified, 1, "{:#?}", v.findings);
    assert_eq!(v.count(Severity::Mismatch), 0, "{:#?}", v.findings);
}

/// Two real transactions spending P2WSH outputs (a Lightning mutual close and a
/// segwit/taproot spend), as the provider parsed Esplora's JSON: their witness scripts are
/// checked against the script on chain.
fn witness_recording() -> Recording {
    let mut rec = Recording::default();
    for f in [
        "../ct-providers/tests/fixtures/esplora/tx_segwit_taproot.json",
        "../ct-heuristics/tests/fixtures/btc/lightning_mutual_close.json",
    ] {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(f);
        let t =
            ct_providers::esplora::parse_tx_json(&std::fs::read_to_string(path).unwrap()).unwrap();
        rec.txs.insert(t.txid.clone(), t);
    }
    rec
}

#[tokio::test]
async fn witness_scripts_are_checked_against_the_chain() {
    let f = Fixtures::open("witness");
    let (a, b) = sources(f.clone(), f);
    let rec = witness_recording();
    assert_eq!(
        rec.txs
            .values()
            .flat_map(|t| &t.inputs)
            .filter(|i| i.witness_script.is_some())
            .count(),
        2
    );
    let v = verify_with(&rec, None, &a, &b).await;
    assert!(v.passed(), "{:#?}", v.findings);
    assert_eq!(v.transactions.proved, 2);

    let mut rec = witness_recording();
    let close = "4f5e53ecd90bf9ee30a6b97f0b4a52ab6df71e1e28db348914c4bf26ec6e1a9d";
    let w = rec.txs.get_mut(close).unwrap().inputs[0]
        .witness_script
        .as_mut()
        .unwrap();
    *w = w.replace(
        "OP_PUSHNUM_2 OP_CHECKMULTISIG",
        "OP_PUSHNUM_3 OP_CHECKMULTISIG",
    );
    let v = verify_with(&rec, None, &a, &b).await;
    assert!(
        mismatch_on(&v, close)[0].contains("witness script"),
        "{:#?}",
        v.findings
    );
}
