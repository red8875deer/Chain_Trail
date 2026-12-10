//! Accuracy gate (ADR-0015): every fact in every Bitcoin golden-case recording, checked live
//! against the chain. Needs the network: `cargo test -p ct-verify -- --ignored`.

use std::path::PathBuf;

use ct_trace::testing::Recording;
use ct_verify::btc::{EsploraProofs, ProofSource, verify_recording};

#[tokio::test]
#[ignore = "live: checks the golden recordings against the chain"]
async fn bitcoin_golden_recordings_match_the_chain() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../ct-trace/tests/golden");
    let http = ct_providers::default_http_client().unwrap();
    let a = EsploraProofs::mempool_space(http.clone());
    let b = EsploraProofs::blockstream(http);
    let sources: [&dyn ProofSource; 2] = [&a, &b];
    let mut failures = Vec::new();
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
        if !v.passed() {
            failures.push(format!("{}: {:#?}", path.display(), v.findings));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
