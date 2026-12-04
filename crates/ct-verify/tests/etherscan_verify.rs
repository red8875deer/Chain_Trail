//! Etherscan as the full-history Ethereum source. Its proxy module returns the node's own
//! JSON-RPC answers, so these tests serve the real node answers saved for a recent
//! transaction (`fixtures/eth_recent.json`) under Etherscan's URLs; its internal-transfer list
//! follows Etherscan's documented format. Etherscan's refusal of a bad key is a real saved
//! answer (`fixtures/etherscan_bad_key.json`). A live check needs a real key:
//! `CT_ETHERSCAN_KEY=… cargo test -p ct-verify --test etherscan_verify -- --ignored`.

use std::collections::BTreeMap;
use std::sync::Arc;

use async_trait::async_trait;
use ct_providers::{AccountProvider, Blockscout, ProviderError, Transport};
use ct_trace::account::testing::AccountRecording;
use ct_verify::account::eth::EthRpc;
use ct_verify::account::{FactSource, verify_account_recording};
use ct_verify::{Severity, Verification};

mod common;
use common::Fixtures;

const RECENT: &str = "0x0e079ea1b34168f377025ffefd47361e21a2f8af50eb66665057612fec0103d9";
const BASE: &str = "https://api.etherscan.io/v2/api";
/// Not a real key: the right shape, so a leak would be visible.
const KEY: &str = "TESTKEYTESTKEYTESTKEYTESTKEYTESTKE";

/// Etherscan's URLs answered with the node's saved JSON-RPC answers, and the documented
/// internal-transfer list for the recent transaction.
struct EtherscanLike {
    answers: BTreeMap<String, String>,
    internal: String,
}

impl EtherscanLike {
    fn new() -> Self {
        let saved: BTreeMap<String, String> = serde_json::from_str(
            &std::fs::read_to_string(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/tests/fixtures/eth_recent.json"
            ))
            .unwrap(),
        )
        .unwrap();
        let mut answers = BTreeMap::new();
        for (k, body) in saved {
            let Some(req) = k.strip_prefix("POST https://ethereum-rpc.publicnode.com ") else {
                continue;
            };
            let r: serde_json::Value = serde_json::from_str(req).unwrap();
            let p = |i: usize| r["params"][i].as_str().unwrap_or_default().to_string();
            let m = r["method"].as_str().unwrap();
            let q = match m {
                "eth_getBlockByNumber" => {
                    format!("module=proxy&action={m}&tag={}&boolean=false", p(0))
                }
                "eth_getCode" => format!("module=proxy&action={m}&address={}&tag={}", p(0), p(1)),
                _ => format!("module=proxy&action={m}&txhash={}", p(0)),
            };
            answers.insert(q, body);
        }
        // The three internal transfers Blockscout lists in it (ether unwrapped from WETH, then
        // paid on), in Etherscan's documented `txlistinternal` format. This checks the format
        // and the comparison; that Etherscan says the same is the live test's job.
        let row = |from: &str, to: &str, value: &str| {
            serde_json::json!({
                "blockNumber": "26528563", "timeStamp": "1796036000", "from": from, "to": to,
                "value": value, "contractAddress": "", "input": "", "type": "call",
                "gas": "0", "gasUsed": "0", "isError": "0", "errCode": ""
            })
        };
        // A failed internal call moves nothing and is not compared.
        let mut failed = row(
            "0xe41698520e4817b55c1841859a36847d50f0c82f",
            "0x4838b106fce9647bdf1e7877bf73ce8b0bad5f97",
            "5",
        );
        failed["isError"] = "1".into();
        let internal = serde_json::json!({
            "status": "1",
            "message": "OK",
            "result": [
                row("0xc02aaa39b223fe8d0a0e5c4f27ead9083c756cc2", "0xe41698520e4817b55c1841859a36847d50f0c82f", "423343702815440256"),
                row("0xe41698520e4817b55c1841859a36847d50f0c82f", "0x000000000004444c5dc75cb358380d2e3de08a90", "423343702815440256"),
                row("0xe41698520e4817b55c1841859a36847d50f0c82f", "0x4838b106fce9647bdf1e7877bf73ce8b0bad5f97", "2103654842155318"),
                failed,
            ]
        })
        .to_string();
        EtherscanLike { answers, internal }
    }
}

#[async_trait]
impl Transport for EtherscanLike {
    async fn get_text(&self, _: &str, url: &str) -> ct_providers::Result<String> {
        let q = url
            .strip_prefix(&format!("{BASE}?chainid=1&"))
            .and_then(|q| q.strip_suffix(&format!("&apikey={KEY}")))
            .unwrap_or_else(|| panic!("unexpected url {url}"));
        if q.starts_with("module=account&action=txlistinternal") {
            return Ok(self.internal.clone());
        }
        self.answers
            .get(q)
            .cloned()
            .ok_or_else(|| ProviderError::NotFound(url.to_string()))
    }
}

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

async fn verify(rec: &AccountRecording, transport: Arc<dyn Transport>) -> Verification {
    let es = EthRpc::etherscan_with(BASE, KEY, transport);
    let s: [&dyn FactSource; 1] = [&es];
    verify_account_recording(rec, &s, 0, &mut |_| {}).await
}

#[tokio::test]
async fn etherscan_sees_internal_transfers_too() {
    let v = verify(&recent().await, Arc::new(EtherscanLike::new())).await;
    // The public node left the internal transfer not verified; Etherscan confirms it.
    assert_eq!(v.count(Severity::Mismatch), 0, "{:#?}", v.findings);
    assert_eq!(v.count(Severity::Unverified), 0, "{:#?}", v.findings);
    assert_eq!(v.transactions.agreed, 1);
}

#[tokio::test]
async fn a_wrong_internal_transfer_is_caught() {
    let mut rec = recent().await;
    let t = rec.txs.get_mut(RECENT).unwrap();
    let k = t
        .transfers
        .iter()
        .position(|x| x.kind == ct_core::TransferKind::Internal)
        .unwrap();
    t.transfers[k].amount.raw -= 1;
    let v = verify(&rec, Arc::new(EtherscanLike::new())).await;
    assert_eq!(v.count(Severity::Mismatch), 1, "{:#?}", v.findings);
    assert!(
        v.findings[0].detail.contains("has no internal"),
        "{:#?}",
        v.findings
    );
}

#[tokio::test]
async fn a_bad_key_is_reported_and_never_shown() {
    // Etherscan's real answer to a key it does not know.
    let f = Fixtures::open("etherscan_bad_key");
    let v = verify(&recent().await, f).await;
    assert_eq!(v.count(Severity::Mismatch), 0);
    assert_eq!(v.transactions.unverified, 1, "{:#?}", v.findings);
    let text = serde_json::to_string(&v).unwrap();
    assert!(text.contains("Invalid API Key"), "{text}");
    assert!(!text.contains(KEY), "the key leaked: {text}");

    // A transport error naming the URL does not leak it either.
    struct Failing;
    #[async_trait]
    impl Transport for Failing {
        async fn get_text(&self, _: &str, url: &str) -> ct_providers::Result<String> {
            Err(ProviderError::NotFound(url.to_string()))
        }
    }
    let v = verify(&recent().await, Arc::new(Failing)).await;
    let text = serde_json::to_string(&v).unwrap();
    assert!(text.contains("<key>"), "{text}");
    assert!(!text.contains(KEY), "the key leaked: {text}");
}

#[tokio::test]
#[ignore = "live: needs CT_ETHERSCAN_KEY"]
async fn live_with_a_real_key() {
    let key = std::env::var("CT_ETHERSCAN_KEY").expect("set CT_ETHERSCAN_KEY");
    let http = ct_providers::default_http_client().unwrap();
    let es = EthRpc::etherscan(key, http);
    // A 2019 transfer (the Exchange 3 golden case): beyond any free node's history.
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../ct-trace/tests/golden/account/exchange3-2019-eth-yee.json"
    );
    let rec: AccountRecording =
        serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let s: [&dyn FactSource; 1] = [&es];
    let v = verify_account_recording(&rec, &s, 0, &mut |_| {}).await;
    assert_eq!(v.count(Severity::Mismatch), 0, "{:#?}", v.findings);
    assert_eq!(v.count(Severity::Unverified), 0, "{:#?}", v.findings);
}
