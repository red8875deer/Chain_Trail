//! Accuracy gate (ADR-0015) for the Ethereum and Tron golden recordings, checked live.
//! Needs the network: `cargo test -p ct-verify --test golden_account_live -- --ignored`.
//!
//! Tron: nothing wrong and nothing left unverified. Ethereum: checked against Alchemy
//! (`CT_ALCHEMY_KEY`, ADR-0019), Etherscan (`CT_ETHERSCAN_KEY`, for recordings it did not
//! give) and the public node: nothing wrong and nothing left unverified. Without
//! `CT_ALCHEMY_KEY` the Ethereum cases fail: nothing else checks their old facts.
//!
//! A case's `[[known_source_defect]]` names transfers the trace's own source is known to lack
//! (each documented in the case file): the history finding for that subject must name exactly
//! those transactions, so a new wrong fact or a defect that disappears still fails the gate.

use std::path::PathBuf;

use ct_trace::account::testing::AccountRecording;
use ct_verify::account::eth::EthRpc;
use ct_verify::account::tron::{TronNode, Tronscan};
use ct_verify::account::{FactSource, verify_account_recording};
use ct_verify::{Finding, Severity};

#[derive(serde::Deserialize, Default)]
struct CaseFile {
    #[serde(default)]
    known_source_defect: Vec<KnownDefect>,
}

#[derive(serde::Deserialize)]
struct KnownDefect {
    subject: String,
    txs: Vec<String>,
}

/// The finding is the documented defect: same subject, every listed transaction named, and
/// no other transaction named.
fn is_known(f: &Finding, defects: &[KnownDefect]) -> bool {
    defects.iter().any(|d| {
        let named = f.detail.matches(" in 0x").count();
        f.severity == Severity::Mismatch
            && f.subject == d.subject
            && named == d.txs.len()
            && d.txs
                .iter()
                .all(|t| f.detail.contains(&format!(" in {t} ")))
    })
}

#[tokio::test]
#[ignore = "live: checks the Ethereum and Tron golden recordings against second sources"]
async fn account_golden_recordings_have_no_wrong_facts() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../ct-trace/tests/golden/account");
    let http = ct_providers::default_http_client().unwrap();
    let node = TronNode::trongrid(http.clone());
    let scan = Tronscan::mainnet(http.clone());
    let key = std::env::var("CT_ETHERSCAN_KEY")
        .ok()
        .filter(|k| !k.is_empty());
    let etherscan = key.map(|k| EthRpc::etherscan(k, http.clone()));
    let alchemy = std::env::var("CT_ALCHEMY_KEY")
        .ok()
        .filter(|k| !k.is_empty())
        .map(|k| EthRpc::alchemy(k, http.clone()));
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
        let sources: Vec<&dyn FactSource> = if tron {
            vec![&node, &scan]
        } else {
            let Some(al) = &alchemy else {
                failures.push(format!(
                    "{}: set CT_ALCHEMY_KEY: Ethereum facts are checked against Alchemy",
                    path.display()
                ));
                continue;
            };
            let mut v: Vec<&dyn FactSource> = vec![al];
            if let Some(es) = &etherscan {
                v.push(es);
            }
            v.push(&eth);
            v
        };
        let case: CaseFile = std::fs::read_to_string(path.with_extension("toml"))
            .map(|t| toml::from_str(&t).unwrap())
            .unwrap_or_default();
        let v = verify_account_recording(&rec, &sources, 0, &mut |_| {}).await;
        let known = v
            .findings
            .iter()
            .filter(|f| is_known(f, &case.known_source_defect))
            .count();
        if known != case.known_source_defect.len() {
            failures.push(format!(
                "{}: {} documented source defect(s), {known} found as documented",
                path.display(),
                case.known_source_defect.len()
            ));
        }
        let bad = v.count(Severity::Mismatch) - known + v.count(Severity::Unverified);
        if bad > 0 {
            let shown: Vec<_> = v
                .findings
                .iter()
                .filter(|f| f.severity != Severity::Note && !is_known(f, &case.known_source_defect))
                .take(20)
                .collect();
            failures.push(format!("{}: {shown:#?}", path.display()));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
