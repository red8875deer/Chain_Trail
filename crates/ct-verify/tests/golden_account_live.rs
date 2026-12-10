//! Accuracy gate (ADR-0015) for the Ethereum and Tron golden recordings, checked live, one
//! test per chain (the gate runs the chains in parallel jobs, ADR-0035).
//! Needs the network: `cargo test -p ct-verify --test golden_account_live -- --ignored`.
//!
//! Tron: nothing wrong and nothing left unverified. Ethereum: checked against Infura
//! (`CT_INFURA_KEY`, for recordings read from Alchemy, ADR-0023), Alchemy (`CT_ALCHEMY_KEY`,
//! for recordings read before) and the public node: nothing wrong and nothing left
//! unverified. Without the key a case needs, it fails: nothing else checks its old facts.
//!
//! A case's `[[known_source_defect]]` names transfers the trace's own source is known to lack
//! (each documented in the case file): the history finding for that subject must name exactly
//! those transactions, so a new wrong fact or a defect that disappears still fails the gate.
//!
//! Each case prints what was confirmed (tallies), its notes and its stated gaps (run with
//! `--nocapture` to see them): a gap does not fail the gate, but it must stay visible.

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
#[ignore = "live: checks the Ethereum golden recordings against second sources"]
async fn ethereum_golden_recordings_have_no_wrong_facts() {
    check_goldens(false).await;
}

#[tokio::test]
#[ignore = "live: checks the Tron golden recordings against second sources"]
async fn tron_golden_recordings_have_no_wrong_facts() {
    check_goldens(true).await;
}

/// The HTTP client with the optional Tron keys from the environment (ADR-0020): the gate
/// sets them, and they make the Tron checks faster.
fn http_client() -> ct_providers::HttpClient {
    let env = |name: &str| {
        std::env::var(name)
            .ok()
            .map(|k| k.trim().to_string())
            .filter(|k| !k.is_empty())
    };
    let keys = ct_providers::HostKeys::default();
    ct_providers::set_tron_keys(&keys, env("CT_TRONGRID_KEY"), env("CT_TRONSCAN_KEY"));
    ct_providers::http_client_with_keys(keys).unwrap()
}

async fn check_goldens(tron_only: bool) {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../ct-trace/tests/golden/account");
    let http = http_client();
    let node = TronNode::trongrid(http.clone());
    let scan = Tronscan::mainnet(http.clone());
    let infura = std::env::var("CT_INFURA_KEY")
        .ok()
        .filter(|k| !k.is_empty())
        .map(|k| EthRpc::infura(k, http.clone()).with_names(std::sync::Arc::new(http.clone())));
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
    let mut cases = 0;
    for path in paths {
        let rec: AccountRecording =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let tron = rec.chain == Some(ct_core::Chain::Tron);
        if tron != tron_only {
            continue;
        }
        cases += 1;
        let sources: Vec<&dyn FactSource> = if tron {
            vec![&node, &scan]
        } else {
            // Read from Alchemy: Infura checks it; read before: Alchemy does.
            let from_alchemy = rec.tx_source.as_deref() == Some(ct_providers::ALCHEMY_HOST);
            let (needed, var) = if from_alchemy {
                (infura.as_ref(), "CT_INFURA_KEY")
            } else {
                (alchemy.as_ref(), "CT_ALCHEMY_KEY")
            };
            let Some(second) = needed else {
                failures.push(format!(
                    "{}: set {var}: nothing else checks these Ethereum facts",
                    path.display()
                ));
                continue;
            };
            vec![second as &dyn FactSource, &eth]
        };
        let case: CaseFile = std::fs::read_to_string(path.with_extension("toml"))
            .map(|t| toml::from_str(&t).unwrap())
            .unwrap_or_default();
        let v = verify_account_recording(&rec, &sources, 0, &mut |_| {}).await;
        print_summary(&path, &v);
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
    assert!(cases >= 2, "{cases} cases");
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// What one case's verification confirmed, noted and left as stated gaps.
fn print_summary(path: &std::path::Path, v: &ct_verify::Verification) {
    let name = path.file_stem().unwrap_or_default().to_string_lossy();
    let tally = |t: &ct_verify::Tally| {
        format!(
            "{} checked, {} proved, {} agreed, {} wrong, {} unverified",
            t.checked, t.proved, t.agreed, t.mismatched, t.unverified
        )
    };
    println!("== {name} (sources: {})", v.sources.join(", "));
    println!("   transactions: {}", tally(&v.transactions));
    println!("   addresses:    {}", tally(&v.addresses));
    println!("   histories:    {}", tally(&v.histories));
    for f in &v.findings {
        println!("   {:?} {}: {}", f.severity, f.subject, f.detail);
    }
    for g in &v.gaps {
        println!("   gap: {g}");
    }
}
