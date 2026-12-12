//! Accuracy gate (ADR-0015): every fact in every Bitcoin golden-case recording, checked live
//! against the chain. Needs the network: `cargo test -p ct-verify -- --ignored`.
//!
//! The rule is the short traces' (ADR-0035 A.9), with one difference: a wrong fact in any
//! attempt fails; a recording with unverified facts is checked once more at the end, after a
//! pause, and fails if any fact is still unverified, and every fact that cleared only then is
//! printed by name; but a stated gap fails here, as it always has (the short traces only list
//! theirs). The hosts are asked as the short traces ask them (`gate::bitcoin_http`).

mod gate;

use std::path::PathBuf;

use ct_trace::testing::Recording;
use ct_verify::btc::{EsploraProofs, ProofSource, verify_recording};
use ct_verify::{Severity, Verification};

#[tokio::test]
#[ignore = "live: checks the golden recordings against the chain"]
async fn bitcoin_golden_recordings_match_the_chain() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../ct-trace/tests/golden");
    let http = gate::bitcoin_http();
    let a = EsploraProofs::mempool_space(http.clone());
    let b = EsploraProofs::blockstream(http.clone());
    let sources: [&dyn ProofSource; 2] = [&a, &b];
    let mut failures = Vec::new();
    let mut again = Vec::new();
    let mut paths: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .collect();
    paths.sort();
    assert!(paths.len() >= 5);
    for path in paths {
        let rec: Recording =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let v = verify_recording(&rec, rec.tip_height, &sources, 0, &mut |_| {}).await;
        print_recording(&name(&path), &v);
        if v.count(Severity::Mismatch) > 0 || !v.gaps.is_empty() {
            failures.push(format!(
                "{}: {:#?} gaps: {:#?}",
                path.display(),
                v.findings,
                v.gaps
            ));
        } else if v.count(Severity::Unverified) > 0 {
            again.push((path, rec, v));
        }
    }
    if !again.is_empty() && failures.is_empty() {
        let pause = gate::pause(&http).await;
        println!(
            "== bitcoin golden recordings: {} with unverified facts, checked again after {} s",
            again.len(),
            pause.as_secs()
        );
        tokio::time::sleep(pause).await;
        for (path, rec, first) in again {
            let v = verify_recording(&rec, rec.tip_height, &sources, 0, &mut |_| {}).await;
            print_recording(&format!("{} (second attempt)", name(&path)), &v);
            if !v.passed() {
                failures.push(format!(
                    "{} (second attempt): {:#?} gaps: {:#?}",
                    path.display(),
                    v.findings,
                    v.gaps
                ));
            } else {
                for f in first
                    .findings
                    .iter()
                    .filter(|f| f.severity == Severity::Unverified)
                {
                    println!(
                        "   cleared on the second attempt: {}: {}",
                        f.subject, f.detail
                    );
                }
            }
        }
    }
    if failures.is_empty() {
        println!("== bitcoin golden recordings: no fact wrong or left unverified");
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

fn name(path: &std::path::Path) -> String {
    path.file_name().unwrap().to_string_lossy().into_owned()
}

/// One line per recording, then its findings (notes too) and gaps (the gate's summary shows
/// these lines).
fn print_recording(name: &str, v: &Verification) {
    println!(
        "   {name}: transactions {}/{}, spends {}/{}, addresses {}/{} confirmed",
        v.transactions.proved + v.transactions.agreed,
        v.transactions.checked,
        v.spends.proved + v.spends.agreed,
        v.spends.checked,
        v.addresses.proved + v.addresses.agreed,
        v.addresses.checked,
    );
    for f in &v.findings {
        println!("   {name}: {:?} {}: {}", f.severity, f.subject, f.detail);
    }
    for g in &v.gaps {
        println!("   {name}: gap: {g}");
    }
}
