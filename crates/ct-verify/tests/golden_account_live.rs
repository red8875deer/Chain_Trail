//! Accuracy gate (ADR-0015) for the Ethereum and Tron golden recordings, checked live.
//! Needs the network: `cargo test -p ct-verify --test golden_account_live -- --ignored`.
//!
//! Tron: nothing wrong and nothing left unverified. Ethereum recordings read from Etherscan
//! (ADR-0018) are checked against Blockscout and the public node (and Etherscan's lists with
//! `CT_ETHERSCAN_KEY`, for histories it did not give): nothing wrong and nothing unverified but
//! documented second-source defects. Older recordings without `CT_ETHERSCAN_KEY` only for
//! nothing wrong (the free public node keeps receipts for about a week).
//!
//! A case's `[[known_second_source_defect]]` names transactions whose transfers a second
//! source known to be wrong lacks (Blockscout's missing logs): each must come out "not
//! verified" for exactly that reason, so a defect that disappears fails the gate too.
//!
//! A case's `[[known_source_defect]]` names transfers the trace's own source is known to lack
//! (each documented in the case file): the history finding for that subject must name exactly
//! those transactions, so a new wrong fact or a defect that disappears still fails the gate.

use std::path::PathBuf;

use ct_trace::account::testing::AccountRecording;
use ct_verify::account::blockscout::Blockscout;
use ct_verify::account::eth::EthRpc;
use ct_verify::account::tron::{TronNode, Tronscan};
use ct_verify::account::{FactSource, verify_account_recording};
use ct_verify::{Finding, Severity};

#[derive(serde::Deserialize, Default)]
struct CaseFile {
    #[serde(default)]
    known_source_defect: Vec<KnownDefect>,
    #[serde(default)]
    known_second_source_defect: Vec<SecondSourceDefect>,
}

#[derive(serde::Deserialize)]
struct SecondSourceDefect {
    source: String,
    txs: Vec<String>,
}

/// The finding is a documented second-source defect: a transaction it lists, left
/// unverified only because that source lacks part of it.
fn is_second_source_known(f: &Finding, defects: &[SecondSourceDefect]) -> bool {
    defects.iter().any(|d| {
        f.severity == Severity::Unverified
            && d.txs.contains(&f.subject)
            && f.detail.starts_with(
                "only a source known to be wrong on some facts disagrees, and none confirms it",
            )
            && f.detail.contains(&format!("{}: has no ", d.source))
    })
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
    let eth = EthRpc::publicnode(http.clone());
    let blockscout = Blockscout::mainnet(http);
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
        let sources: Vec<&dyn FactSource> = match (&etherscan, tron) {
            (_, true) => vec![&node, &scan],
            (Some(es), false) => vec![es, &eth, &blockscout],
            (None, false) => vec![&eth, &blockscout],
        };
        let strict = tron || etherscan.is_some() || rec.tx_source.is_some();
        let case: CaseFile = std::fs::read_to_string(path.with_extension("toml"))
            .map(|t| toml::from_str(&t).unwrap())
            .unwrap_or_default();
        let v = verify_account_recording(&rec, &sources, 0, &mut |_| {}).await;
        let known = v
            .findings
            .iter()
            .filter(|f| is_known(f, &case.known_source_defect))
            .count();
        let second: usize = case
            .known_second_source_defect
            .iter()
            .map(|d| d.txs.len())
            .sum();
        let second_found = v
            .findings
            .iter()
            .filter(|f| is_second_source_known(f, &case.known_second_source_defect))
            .count();
        if second_found != second {
            failures.push(format!(
                "{}: {second} documented second-source defect(s), {second_found} found as documented",
                path.display()
            ));
        }
        if known != case.known_source_defect.len() {
            failures.push(format!(
                "{}: {} documented source defect(s), {known} found as documented",
                path.display(),
                case.known_source_defect.len()
            ));
        }
        let bad = v.count(Severity::Mismatch) - known
            + if strict {
                v.count(Severity::Unverified) - second_found
            } else {
                0
            };
        if bad > 0 {
            let shown: Vec<_> = v
                .findings
                .iter()
                .filter(|f| {
                    f.severity != Severity::Note
                        && !is_known(f, &case.known_source_defect)
                        && !is_second_source_known(f, &case.known_second_source_defect)
                })
                .take(20)
                .collect();
            failures.push(format!("{}: {shown:#?}", path.display()));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
