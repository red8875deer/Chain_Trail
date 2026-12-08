//! mainnet.infura.io as the second source for Ethereum traces read from Alchemy (ADR-0023):
//! an archive node without traces. Transactions read by the app's Alchemy reader, checked
//! against Infura's own transaction, receipt and block; internal transfers by balance;
//! native histories by balance and nonce at the window's ends; token histories by
//! `eth_getLogs` within the window, or by token balance when the window is too wide. Real
//! answers saved; Infura's key (in its URL) replaced by `<key>`, Alchemy's (in a header)
//! never saved.
//!
//! Record missing answers once with real keys (one test at a time):
//! `CT_RECORD_FIXTURES=1 CT_ALCHEMY_KEY=… CT_INFURA_KEY=… cargo test -p ct-verify --test infura_verify -- --test-threads=1`

use ct_core::{Address, Chain, TransferKind};
use ct_trace::account::testing::AccountRecording;
use ct_verify::account::eth::{EthRpc, INFURA_API};
use ct_verify::account::{FactSource, Span, verify_account_recording};
use ct_verify::{Severity, Verification};

mod common;
use common::{Fixtures, INFURA_TEST_KEY, Redacted, env_or, read_by_alchemy};

/// A 1inch swap of 2024: tokens in, ether back through internal transfers, a WETH unwrap.
const SWAP: &str = "0x887547b537acbd6406323ee35d9ce953e9c3d8825713d5f8f491a82d85414bbf";
const SWAP_BLOCK: u64 = 20_794_024;
/// A 2020 transaction whose logs Blockscout lacked (block 10,081,906; Exchange 10 case).
const LACKING_LOGS: &str = "0x06dede7eac60a0a12fd90b958dc9d810821e3cfe8ebe9019f59994188eb31793";
/// The swap's sender: 34 transactions, a small history.
const EOA: &str = "0x5e903981f9c8fce6c2c48214e3c8056de91c291b";
/// The 1inch executor the swap went through.
const EXECUTOR: &str = "0xe37e799d5077682fa0a244d46e5649f71457bd09";
const CCV2: &str = "0x612e1726435fe38dd49a0b35b4065b56f49c8f11";
const WETH: &str = "0xc02aaa39b223fe8d0a0e5c4f27ead9083c756cc2";

fn infura(set: &str) -> EthRpc {
    let key = env_or("CT_INFURA_KEY", INFURA_TEST_KEY);
    let t = Redacted {
        inner: Fixtures::open(set),
        secret: key.clone(),
    };
    EthRpc::infura_with(INFURA_API, key, std::sync::Arc::new(t))
}

async fn verify(rec: &AccountRecording, s: &EthRpc) -> Verification {
    let sources: [&dyn FactSource; 1] = [s];
    verify_account_recording(rec, &sources, 0, &mut |_| {}).await
}

#[tokio::test]
async fn a_swap_read_from_alchemy_agrees_with_infura() {
    // With the sender's native history: it knows everything the sender did in the block
    // (here a second transaction, a token approval), so its balance can be explained.
    let rec = read_by_alchemy("al_read_swap", &[SWAP], &[(EOA, None)]).await;
    let inf = infura("inf_swap");
    let f = inf.tx(SWAP, None).await.unwrap().unwrap();
    assert_eq!((f.block_height, f.tx_index), (SWAP_BLOCK, Some(215)));
    // No traces: internal transfers are not seen in the transaction...
    assert!(!f.sees.internal);
    assert!(
        rec.txs[SWAP]
            .transfers
            .iter()
            .any(|t| t.kind == TransferKind::Internal)
    );
    // ...but each is confirmed by its receiver's or sender's balance in the block.
    let v = verify(&rec, &inf).await;
    assert_eq!(v.transactions.unverified, 0, "{:#?}", v.findings);
    assert!(v.passed(), "{:#?} {:?}", v.findings, v.gaps);
}

#[tokio::test]
async fn other_activity_in_the_block_leaves_internal_transfers_a_stated_gap() {
    // The swap alone: its sender also sent a token approval in that block, which the trace
    // never read, so no balance confirms the ether it got back.
    let rec = read_by_alchemy("al_read_swap", &[SWAP], &[]).await;
    let v = verify(&rec, &infura("inf_swap")).await;
    assert!(!v.passed());
    assert_eq!(v.count(Severity::Mismatch), 0, "{:#?}", v.findings);
    assert!(
        v.findings
            .iter()
            .any(|f| f.detail.contains("balance check") && f.detail.contains("the trace knows")),
        "{:#?}",
        v.findings
    );
}

#[tokio::test]
async fn an_internal_transfer_the_balance_does_not_show_is_a_gap_not_wrong() {
    let mut rec = read_by_alchemy("al_read_swap", &[SWAP], &[(EOA, None)]).await;
    let inf = infura("inf_swap");
    let t = rec.txs.get_mut(SWAP).unwrap();
    for x in t
        .transfers
        .iter_mut()
        .filter(|x| x.kind == TransferKind::Internal)
    {
        x.amount.raw += 1;
    }
    let v = verify(&rec, &inf).await;
    assert!(!v.passed());
    assert_eq!(v.count(Severity::Mismatch), 0, "{:#?}", v.findings);
    assert_eq!(v.transactions.unverified, 1);
    assert!(
        v.findings
            .iter()
            .any(|f| f.detail.contains("balance check")),
        "{:#?}",
        v.findings
    );
}

#[tokio::test]
async fn a_token_moved_elsewhere_is_wrong() {
    let mut rec = read_by_alchemy("al_read_swap", &[SWAP], &[]).await;
    let inf = infura("inf_swap");
    let t = rec.txs.get_mut(SWAP).unwrap();
    let k = t
        .transfers
        .iter()
        .position(|x| x.kind == TransferKind::Token)
        .unwrap();
    t.transfers[k].to = Address::parse(Chain::Ethereum, EOA).unwrap();
    let v = verify(&rec, &inf).await;
    assert_eq!(v.count(Severity::Mismatch), 1, "{:#?}", v.findings);
}

#[tokio::test]
async fn a_transfer_blockscout_lacked_is_confirmed() {
    let rec = read_by_alchemy("al_read_lacking", &[LACKING_LOGS], &[]).await;
    let v = verify(&rec, &infura("inf_lacking")).await;
    assert_eq!(v.transactions.agreed, 1, "{:#?}", v.findings);
    assert!(v.findings.is_empty(), "{:#?}", v.findings);
}

#[tokio::test]
async fn a_native_history_agrees_by_balance_and_nonce() {
    let rec = read_by_alchemy("al_read_history", &[], &[(EOA, None)]).await;
    let inf = infura("inf_history");
    let v = verify(&rec, &inf).await;
    assert_eq!(v.histories.agreed, 1, "{:#?} {:?}", v.findings, v.gaps);
    assert_eq!(v.histories.unverified + v.histories.mismatched, 0);

    // A whole transaction left out (its transfer and its fee): nothing names it, but the sum
    // and the count no longer match: a stated gap, never "wrong".
    let mut short = rec.clone();
    let gone = short
        .history
        .values()
        .flat_map(|p| p.fees.iter())
        .find(|f| f.tx_hash != SWAP)
        .unwrap()
        .tx_hash
        .clone();
    for p in short.history.values_mut() {
        p.fees.retain(|f| f.tx_hash != gone);
        p.transfers.retain(|t| t.tx_hash != gone);
    }
    let v = verify(&short, &inf).await;
    assert_eq!(v.histories.unverified, 1, "{:#?}", v.findings);
    assert_eq!(v.count(Severity::Mismatch), 0, "{:#?}", v.findings);
    assert!(
        v.findings
            .iter()
            .any(|f| f.detail.contains("not confirmed by mainnet.infura.io")),
        "{:#?}",
        v.findings
    );
}

#[tokio::test]
async fn a_wide_token_history_is_checked_by_its_balance_and_says_so() {
    let rec = read_by_alchemy("al_read_token", &[], &[(EOA, Some(CCV2))]).await;
    let v = verify(&rec, &infura("inf_token")).await;
    assert_eq!(v.histories.agreed, 1, "{:#?} {:?}", v.findings, v.gaps);
    assert!(
        v.findings.iter().any(
            |f| f.severity == Severity::Note && f.detail.contains("token balance at both ends")
        ),
        "{:#?}",
        v.findings
    );
}

#[tokio::test]
async fn token_logs_within_a_window() {
    let inf = infura("inf_logs");
    let span = Span {
        from_block: SWAP_BLOCK - 4_000,
        to_block: SWAP_BLOCK + 4_000,
        from_time: None,
        to_time: None,
    };
    let h = inf.history(EOA, Some(CCV2), span).await.unwrap();
    assert!(h.sees.token && !h.sees.native && !h.sees_fees);
    assert_eq!(h.moves.len(), 1, "{h:#?}");
    let m = &h.moves[0];
    assert_eq!((m.tx_hash.as_str(), m.block), (SWAP, SWAP_BLOCK));
    assert_eq!((m.m.from.as_str(), m.m.to.as_str()), (EOA, EXECUTOR));
    assert_eq!(m.m.amount, 28_748_615_610_000_000_000);
    // WETH: its Deposit and Withdrawal events are moves from and to the contract.
    let span = Span {
        from_block: SWAP_BLOCK,
        to_block: SWAP_BLOCK,
        from_time: None,
        to_time: None,
    };
    let w = inf.history(EXECUTOR, Some(WETH), span).await.unwrap();
    assert!(
        w.moves
            .iter()
            .any(|l| l.tx_hash == SWAP && l.m.from == EXECUTOR && l.m.to == WETH),
        "{w:#?}"
    );
}

/// Refuses every request, echoing the URL (which holds the key) in its error.
struct Refusing;

#[async_trait::async_trait]
impl ct_providers::Transport for Refusing {
    async fn get_text(&self, source_name: &str, url: &str) -> ct_providers::Result<String> {
        self.post_json_text(source_name, url, "").await
    }

    async fn post_json_text(
        &self,
        source_name: &str,
        url: &str,
        _body: &str,
    ) -> ct_providers::Result<String> {
        Err(ct_providers::ProviderError::Rejected {
            source_name: source_name.into(),
            status: 401,
            body: format!("invalid project id in {url}"),
        })
    }
}

#[tokio::test]
async fn the_key_never_shows_in_an_error() {
    let inf = EthRpc::infura_with(INFURA_API, INFURA_TEST_KEY, std::sync::Arc::new(Refusing));
    let e = inf.check().await.unwrap_err().to_string();
    assert!(e.contains("<key>"), "{e}");
    assert!(!e.contains(INFURA_TEST_KEY), "{e}");
}
