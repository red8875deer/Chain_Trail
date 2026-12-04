//! Accuracy gate (ADR-0015) for the Ethereum and Tron golden recordings, checked live.
//! Needs the network: `cargo test -p ct-verify --test golden_account_live -- --ignored`.
//!
//! Tron: nothing wrong and nothing left unverified. Ethereum: nothing wrong; its facts stay
//! "not verified" until a full-history second source is configured (the free public node
//! keeps receipts for about a week), so the gate cannot pass for Ethereum yet.

use std::path::PathBuf;

use ct_trace::account::testing::AccountRecording;
use ct_verify::Severity;
use ct_verify::account::eth::EthRpc;
use ct_verify::account::tron::{TronNode, Tronscan};
use ct_verify::account::{FactSource, verify_account_recording};

#[tokio::test]
#[ignore = "live: checks the Ethereum and Tron golden recordings against second sources"]
async fn account_golden_recordings_have_no_wrong_facts() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../ct-trace/tests/golden/account");
    let http = ct_providers::default_http_client().unwrap();
    let node = TronNode::trongrid(http.clone());
    let scan = Tronscan::mainnet(http.clone());
    let eth = EthRpc::publicnode(http);
    let mut failures = Vec::new();
    let mut paths: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .collect();
    paths.sort();
    assert!(paths.len() >= 4);
    for path in paths {
        let rec: AccountRecording =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let tron = rec.chain == Some(ct_core::Chain::Tron);
        let sources: Vec<&dyn FactSource> = if tron { vec![&node, &scan] } else { vec![&eth] };
        let v = verify_account_recording(&rec, &sources, 0, &mut |_| {}).await;
        let bad = v.count(Severity::Mismatch)
            + if tron {
                v.count(Severity::Unverified)
            } else {
                0
            };
        if bad > 0 {
            let shown: Vec<_> = v
                .findings
                .iter()
                .filter(|f| f.severity != Severity::Note)
                .take(20)
                .collect();
            failures.push(format!("{}: {shown:#?}", path.display()));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
